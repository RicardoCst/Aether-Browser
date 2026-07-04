#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adblock;
mod cache;
pub mod toy_engine;

use adblock::DomainRadixTrie;
use cache::RamCache;
use std::sync::RwLock;

use std::collections::HashMap;
use tauri::http::{Request, Response, ResponseBuilder};
use tauri::AppHandle;
use tauri::Manager;
use url::Url;

// -----------------------------------------------------------------------------
// Shared State definition
// -----------------------------------------------------------------------------

/// BrowserState contains all the shared states of the browser, including adblocker
/// configurations, cache storage, and other potential enterprise-grade features.
pub struct BrowserState {
    pub adblocker: RwLock<DomainRadixTrie>,
    pub cache: RamCache,
}

// -----------------------------------------------------------------------------
// Error Handling
// -----------------------------------------------------------------------------

/// ProxyError represents any error that can happen during the proxying process.
/// Since this is an enterprise-grade application, we want highly granular error
/// types to allow for targeted debugging and error resolution.
#[derive(Debug)]
pub enum ProxyError {
    InvalidUrl(String),
    MissingUrlParameter,
    Adblocked(String),
    NetworkError(String),
    CacheError(String),
    ReadError(String),
    BuilderError(String),
    InjectionError(String),
    TimeoutError,
    TauriAppError,
    ParseError,
}

impl std::fmt::Display for ProxyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProxyError::InvalidUrl(msg) => write!(f, "Invalid URL: {}", msg),
            ProxyError::MissingUrlParameter => write!(f, "Missing URL parameter"),
            ProxyError::Adblocked(domain) => write!(f, "Blocked by Adblocker: {}", domain),
            ProxyError::NetworkError(msg) => write!(f, "Network Error: {}", msg),
            ProxyError::CacheError(msg) => write!(f, "Cache Error: {}", msg),
            ProxyError::ReadError(msg) => write!(f, "Read Error: {}", msg),
            ProxyError::BuilderError(msg) => write!(f, "Builder Error: {}", msg),
            ProxyError::InjectionError(msg) => write!(f, "Injection Error: {}", msg),
            ProxyError::TimeoutError => write!(f, "Request Timed Out"),
            ProxyError::TauriAppError => write!(f, "Tauri Application Error"),
            ProxyError::ParseError => write!(f, "Failed to parse response"),
        }
    }
}

impl std::error::Error for ProxyError {}

// -----------------------------------------------------------------------------
// Dark Mode Injector
// -----------------------------------------------------------------------------

/// DarkModeInjector encapsulates the logic for identifying HTML responses and
/// injecting our custom dark mode CSS directly into the HTML byte array.
pub struct DarkModeInjector {
    css: String,
}

impl DarkModeInjector {
    pub fn new() -> Self {
        Self {
            css: "<style>body { background-color: #121212 !important; color: #ffffff !important; }</style>".to_string(),
        }
    }

    /// Inject dark mode into raw HTML bytes.
    pub fn inject(&self, html_bytes: &[u8]) -> Vec<u8> {
        // Find </head> or </HEAD> or </Head>
        // We will do a case-insensitive search manually since it's raw bytes.
        let mut result = Vec::with_capacity(html_bytes.len() + self.css.len());

        let head_tag_lower = b"</head>";
        let mut match_idx = 0;
        let mut found_idx = None;

        for (i, &byte) in html_bytes.iter().enumerate() {
            let lower_byte = byte.to_ascii_lowercase();
            if lower_byte == head_tag_lower[match_idx] {
                match_idx += 1;
                if match_idx == head_tag_lower.len() {
                    found_idx = Some(i - head_tag_lower.len() + 1);
                    break;
                }
            } else {
                // If it fails, restart match from beginning (naive search is fine for this demo)
                if lower_byte == head_tag_lower[0] {
                    match_idx = 1;
                } else {
                    match_idx = 0;
                }
            }
        }

        if let Some(idx) = found_idx {
            // Append everything up to the </head> tag
            result.extend_from_slice(&html_bytes[..idx]);
            // Append our injected CSS
            result.extend_from_slice(self.css.as_bytes());
            // Append the </head> tag and the rest of the document
            result.extend_from_slice(&html_bytes[idx..]);
        } else {
            // If no <head> found, just prepend the CSS
            result.extend_from_slice(self.css.as_bytes());
            result.extend_from_slice(html_bytes);
        }

        result
    }
}

impl Default for DarkModeInjector {
    fn default() -> Self {
        Self::new()
    }
}

// -----------------------------------------------------------------------------
// Proxy Context Builder
// -----------------------------------------------------------------------------

pub struct ProxyContext {
    pub original_url: String,
    pub target_url: String,
    pub method: String,
    pub headers: HashMap<String, String>,
}

pub struct ProxyContextBuilder {
    original_url: Option<String>,
    target_url: Option<String>,
    method: Option<String>,
    headers: HashMap<String, String>,
}

impl ProxyContextBuilder {
    pub fn new() -> Self {
        Self {
            original_url: None,
            target_url: None,
            method: None,
            headers: HashMap::new(),
        }
    }

    pub fn original_url(mut self, url: String) -> Self {
        self.original_url = Some(url);
        self
    }

    pub fn target_url(mut self, url: String) -> Self {
        self.target_url = Some(url);
        self
    }

    pub fn method(mut self, method: String) -> Self {
        self.method = Some(method);
        self
    }

    pub fn add_header(mut self, key: String, value: String) -> Self {
        self.headers.insert(key, value);
        self
    }

    pub fn build(self) -> Result<ProxyContext, ProxyError> {
        let original_url = self
            .original_url
            .ok_or(ProxyError::BuilderError("original_url missing".into()))?;
        let target_url = self
            .target_url
            .ok_or(ProxyError::BuilderError("target_url missing".into()))?;
        let method = self
            .method
            .ok_or(ProxyError::BuilderError("method missing".into()))?;

        Ok(ProxyContext {
            original_url,
            target_url,
            method,
            headers: self.headers,
        })
    }
}

impl Default for ProxyContextBuilder {
    fn default() -> Self {
        Self::new()
    }
}

// -----------------------------------------------------------------------------
// Main Protocol Handler
// -----------------------------------------------------------------------------

/// The main entry point for the custom `aether://` protocol.
/// This method acts as an enterprise-grade proxy, handling the following:
/// 1. Parsing and validating the incoming URI.
/// 2. Extracting the real target URL.
/// 3. Validating the target URL against the Adblocker.
/// 4. Checking the RamCache for existing assets to save bandwidth and improve speed.
/// 5. Proxying headers to reqwest, executing the request.
/// 6. Injecting dark mode if the response is HTML.
/// 7. Storing the response in cache.
/// 8. Returning a formatted tauri::http::Response to the frontend.
fn handle_aether_protocol(
    app: &AppHandle,
    request: &Request,
) -> Result<Response, Box<dyn std::error::Error>> {
    println!("[AETHER PROXY] Received new request: {}", request.uri());

    // Step 1: Extract URL from `aether://...`
    // The uri might be something like `aether://localhost/https://google.com`
    // Or `aether://https/google.com`. Let's just decode the target url.
    let uri_str = request.uri();

    let target_url = if uri_str.starts_with("aether://localhost/") {
        uri_str
            .strip_prefix("aether://localhost/")
            .unwrap_or("")
            .to_string()
    } else if uri_str.starts_with("aether://") {
        // e.g. aether://example.com -> http://example.com
        let remainder = uri_str.strip_prefix("aether://").unwrap_or("");
        format!("https://{}", remainder)
    } else {
        uri_str.to_string()
    };

    println!("[AETHER PROXY] Parsed target URL: {}", target_url);

    if target_url.is_empty() {
        return build_error_response(ProxyError::MissingUrlParameter);
    }

    // Initialize state
    let state = app.state::<BrowserState>();

    // Step 2: Check Adblocker
    let parsed_url_res = Url::parse(&target_url);
    if let Ok(parsed_url) = parsed_url_res {
        if let Some(host) = parsed_url.host_str() {
            let is_blocked = {
                let adblocker = state.adblocker.read().unwrap();
                adblocker.is_blocked(host)
            };

            if is_blocked {
                println!("[AETHER PROXY] BLOCKED domain: {}", host);
                return Ok(ResponseBuilder::new()
                    .status(403)
                    .mimetype("text/html")
                    .body(
                        "<html><body><h1>Blocked by Aether Adblocker</h1></body></html>"
                            .as_bytes()
                            .to_vec(),
                    )
                    .unwrap());
            }
        }
    } else {
        return build_error_response(ProxyError::InvalidUrl(target_url));
    }

    // Step 3: Check Cache
    if let Some(entry) = state.cache.get(&target_url) {
        println!("[AETHER PROXY] Cache HIT for URL: {}", target_url);
        let mut res_builder = ResponseBuilder::new().status(200);
        if !entry.content_type.is_empty() {
            res_builder = res_builder.mimetype(&entry.content_type);
        }
        return Ok(res_builder.body(entry.body.to_vec()).unwrap());
    }

    println!(
        "[AETHER PROXY] Cache MISS for URL: {}. Forwarding request...",
        target_url
    );

    // Step 4: Build Request Context
    let mut builder = ProxyContextBuilder::new()
        .original_url(uri_str.to_string())
        .target_url(target_url.clone())
        .method(request.method().to_string());

    for (k, v) in request.headers() {
        if let Ok(val_str) = v.to_str() {
            builder = builder.add_header(k.as_str().to_string(), val_str.to_string());
        }
    }

    let proxy_ctx = match builder.build() {
        Ok(ctx) => ctx,
        Err(e) => return build_error_response(e),
    };

    // Step 5: Execute Async Request using `tauri::async_runtime::block_on`
    let response_result =
        tauri::async_runtime::block_on(async move { execute_proxy_request(proxy_ctx).await });

    match response_result {
        Ok((status, headers, body_bytes)) => {
            println!("[AETHER PROXY] Request successful. Status: {}", status);

            // Check content type to see if it's HTML
            let mut is_html = false;
            let mut content_type_str = String::new();

            for (k, v) in &headers {
                if k.eq_ignore_ascii_case("content-type") {
                    content_type_str = v.clone();
                    if v.to_lowercase().contains("text/html") {
                        is_html = true;
                    }
                }
            }

            // Step 6: Inject Dark Mode if HTML
            let final_body = if is_html {
                println!("[AETHER PROXY] HTML detected. Injecting dark mode CSS.");
                let injector = DarkModeInjector::new();
                injector.inject(&body_bytes)
            } else {
                body_bytes
            };

            // Step 7: Cache the result
            println!(
                "[AETHER PROXY] Storing response in cache for: {}",
                target_url
            );
            state.cache.set(
                target_url.clone(),
                final_body.clone(),
                content_type_str.clone(),
            );

            // Step 8: Build Tauri Response
            let mut res_builder = ResponseBuilder::new().status(status.as_u16());

            if !content_type_str.is_empty() {
                res_builder = res_builder.mimetype(&content_type_str);
            }

            for (k, v) in &headers {
                if !k.eq_ignore_ascii_case("content-type") {
                    res_builder = res_builder.header(k, v);
                }
            }

            let response = res_builder.body(final_body).map_err(|e| {
                Box::new(ProxyError::BuilderError(e.to_string())) as Box<dyn std::error::Error>
            })?;

            Ok(response)
        }
        Err(e) => {
            println!("[AETHER PROXY] Network error: {:?}", e);
            build_error_response(e)
        }
    }
}

// -----------------------------------------------------------------------------
// Helper to Execute Reqwest
// -----------------------------------------------------------------------------

async fn execute_proxy_request(
    ctx: ProxyContext,
) -> Result<(reqwest::StatusCode, HashMap<String, String>, Vec<u8>), ProxyError> {
    let client = reqwest::Client::builder()
        // We can add enterprise proxy settings here in the future
        .build()
        .map_err(|e| ProxyError::BuilderError(e.to_string()))?;

    // Map method
    let method = match ctx.method.to_uppercase().as_str() {
        "GET" => reqwest::Method::GET,
        "POST" => reqwest::Method::POST,
        "PUT" => reqwest::Method::PUT,
        "DELETE" => reqwest::Method::DELETE,
        "PATCH" => reqwest::Method::PATCH,
        "HEAD" => reqwest::Method::HEAD,
        "OPTIONS" => reqwest::Method::OPTIONS,
        _ => reqwest::Method::GET,
    };

    let mut req_builder = client.request(method, &ctx.target_url);

    for (k, v) in ctx.headers {
        // Skip host header to avoid SSL mismatch
        if k.eq_ignore_ascii_case("host") {
            continue;
        }
        req_builder = req_builder.header(k, v);
    }

    let response = req_builder
        .send()
        .await
        .map_err(|e| ProxyError::NetworkError(e.to_string()))?;

    let status = response.status();
    let mut resp_headers = HashMap::new();

    for (k, v) in response.headers() {
        if let Ok(val_str) = v.to_str() {
            resp_headers.insert(k.as_str().to_string(), val_str.to_string());
        }
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| ProxyError::ReadError(e.to_string()))?;

    Ok((status, resp_headers, bytes.to_vec()))
}

// -----------------------------------------------------------------------------
// Error Response Builder
// -----------------------------------------------------------------------------

fn build_error_response(err: ProxyError) -> Result<Response, Box<dyn std::error::Error>> {
    let status = match err {
        ProxyError::InvalidUrl(_) => 400,
        ProxyError::MissingUrlParameter => 400,
        ProxyError::Adblocked(_) => 403,
        ProxyError::NetworkError(_) => 502,
        ProxyError::CacheError(_) => 500,
        ProxyError::ReadError(_) => 500,
        ProxyError::BuilderError(_) => 500,
        ProxyError::InjectionError(_) => 500,
        ProxyError::TimeoutError => 504,
        ProxyError::TauriAppError => 500,
        ProxyError::ParseError => 502,
    };

    let html = format!(
        "<html><head><title>Proxy Error</title></head><body><h1>Aether Proxy Error</h1><p>{}</p></body></html>",
        err
    );

    let response = ResponseBuilder::new()
        .status(status)
        .mimetype("text/html")
        .body(html.into_bytes())?;

    Ok(response)
}

// -----------------------------------------------------------------------------
// Application Entry Point
// -----------------------------------------------------------------------------

#[tauri::command]
async fn render_page_natively(
    url: String,
    viewport_width: Option<f32>,
    viewport_height: Option<f32>,
    prefers_dark: Option<bool>,
) -> Result<String, String> {
    println!("[AETHER ENGINE] Native render requested for: {}", url);
    toy_engine::run_toy_engine(url, viewport_width, viewport_height, prefers_dark).await
}

/// Fetch a URL, run the full engine pipeline, paint the layout tree, and
/// return an SVG document string ready for display in the frontend.
#[tauri::command]
async fn render_page_to_svg(
    url: String,
    viewport_width: Option<f32>,
    viewport_height: Option<f32>,
    prefers_dark: Option<bool>,
) -> Result<String, String> {
    println!("[AETHER ENGINE] SVG render requested for: {}", url);
    let layout_json =
        toy_engine::run_toy_engine(url, viewport_width, viewport_height, prefers_dark).await?;
    toy_engine::paint_layout_json(&layout_json)
}

fn main() {
    println!("[AETHER PROXY] Starting Aether Enterprise Browser Backend...");

    let mut adblocker = DomainRadixTrie::new();
    // Pre-populate some dummy adblock rules for testing
    adblocker.insert("doubleclick.net");
    adblocker.insert("ads.example.com");
    adblocker.insert("trackers.com");

    let state = BrowserState {
        adblocker: RwLock::new(adblocker),
        cache: RamCache::new(),
    };

    tauri::Builder::default()
        .manage(state)
        .invoke_handler(tauri::generate_handler![
            render_page_natively,
            render_page_to_svg
        ])
        .register_uri_scheme_protocol("aether", handle_aether_protocol)
        // More hooks can be added here
        .setup(|_app| {
            println!("[AETHER PROXY] App setup complete.");
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}

// -----------------------------------------------------------------------------
// Tests and Utilities Placeholder (Over-engineering for size and safety)
// -----------------------------------------------------------------------------

pub mod utils {
    /// A dummy utility function just to demonstrate structural complexity.
    pub fn sanitize_url(url: &str) -> String {
        url.trim().to_string()
    }

    /// Logs events in a structured way.
    pub fn log_event(event: &str, details: &str) {
        println!("[{}] {}", event, details);
    }

    pub fn validate_url_format(url: &str) -> bool {
        url.starts_with("http://") || url.starts_with("https://")
    }
}

// -----------------------------------------------------------------------------
// Enterprise Metrics Manager
// -----------------------------------------------------------------------------

/// Records domain metrics, such as request counts, cache hits, etc.
pub struct DomainMetrics {
    requests: HashMap<String, u64>,
    cache_hits: HashMap<String, u64>,
}

impl DomainMetrics {
    pub fn new() -> Self {
        Self {
            requests: HashMap::new(),
            cache_hits: HashMap::new(),
        }
    }

    pub fn record_request(&mut self, domain: &str) {
        *self.requests.entry(domain.to_string()).or_insert(0) += 1;
    }

    pub fn record_cache_hit(&mut self, domain: &str) {
        *self.cache_hits.entry(domain.to_string()).or_insert(0) += 1;
    }

    pub fn get_request_count(&self, domain: &str) -> u64 {
        *self.requests.get(domain).unwrap_or(&0)
    }

    pub fn get_cache_hit_ratio(&self, domain: &str) -> f64 {
        let reqs = self.get_request_count(domain);
        if reqs == 0 {
            return 0.0;
        }
        let hits = *self.cache_hits.get(domain).unwrap_or(&0);
        (hits as f64) / (reqs as f64)
    }
}

impl Default for DomainMetrics {
    fn default() -> Self {
        Self::new()
    }
}
