//! Resource loader — bounded HTTP(S) fetching of HTML, CSS, and images, plus
//! `@import` expansion and DOM URL collection/rewriting for images.

use crate::toy_engine::html::{Node, NodeType};
use crate::toy_engine::limits::{MAX_CSS_BYTES, MAX_IMPORT_DEPTH};
use crate::toy_engine::url_resolver::rebase_css_urls;
use std::collections::{HashMap, HashSet};

/// Build a reqwest client pre-loaded with browser-like navigation headers so
/// servers return the same server-rendered HTML a real browser would receive.
pub(crate) fn browser_client_builder() -> reqwest::ClientBuilder {
    use reqwest::header::{HeaderMap, HeaderValue, ACCEPT_LANGUAGE, CACHE_CONTROL, PRAGMA};

    let mut headers = HeaderMap::new();
    headers.insert(ACCEPT_LANGUAGE, HeaderValue::from_static("en-US,en;q=0.9"));
    headers.insert(CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    headers.insert(PRAGMA, HeaderValue::from_static("no-cache"));
    headers.insert("upgrade-insecure-requests", HeaderValue::from_static("1"));
    headers.insert(
        "sec-ch-ua",
        HeaderValue::from_static("\"Chromium\";v=\"131\", \"Not_A Brand\";v=\"24\""),
    );
    headers.insert("sec-ch-ua-mobile", HeaderValue::from_static("?0"));
    headers.insert(
        "sec-ch-ua-platform",
        HeaderValue::from_static("\"Windows\""),
    );
    headers.insert("sec-fetch-dest", HeaderValue::from_static("document"));
    headers.insert("sec-fetch-mode", HeaderValue::from_static("navigate"));
    headers.insert("sec-fetch-site", HeaderValue::from_static("none"));
    headers.insert("sec-fetch-user", HeaderValue::from_static("?1"));
    reqwest::Client::builder()
        .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
        .default_headers(headers)
}

/// Fetch text (HTML or CSS) with a byte cap, content-type check, and a single
/// honest-identity retry when a bot filter rejects the Chrome identity with 403.
pub(crate) async fn fetch_bounded_text(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
    accepted_types: &[&str],
) -> Result<String, String> {
    let accept = if accepted_types.iter().any(|kind| kind.contains("html")) {
        "text/html,application/xhtml+xml,application/xml;q=0.9,image/avif,image/webp,*/*;q=0.8"
    } else {
        "text/css,*/*;q=0.1"
    };
    let mut response = client
        .get(url)
        .header(reqwest::header::ACCEPT, accept)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if response.status() == reqwest::StatusCode::FORBIDDEN {
        // Some bot filters reject a Chrome identity when the transport is not
        // Chromium. Retry honestly as Aether before treating the document as
        // unavailable; this remains the native HTTP path and is still bounded.
        let compatibility_client = reqwest::Client::builder()
            .user_agent("Aether-Browser/0.1")
            .timeout(std::time::Duration::from_secs(15))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        response = compatibility_client
            .get(url)
            .header(reqwest::header::ACCEPT, accept)
            .send()
            .await
            .map_err(|e| e.to_string())?;
    }
    if !response.status().is_success() {
        return Err(format!("HTTP {} for {}", response.status(), url));
    }
    if let Some(length) = response.content_length() {
        if length > max_bytes as u64 {
            return Err(format!("Response from {} exceeds {} bytes", url, max_bytes));
        }
    }
    if let Some(content_type) = response.headers().get(reqwest::header::CONTENT_TYPE) {
        let content_type = content_type
            .to_str()
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !accepted_types
            .iter()
            .any(|kind| content_type.contains(kind))
        {
            return Err(format!(
                "Unsupported content type '{}' for {}",
                content_type, url
            ));
        }
    }

    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > max_bytes {
            return Err(format!("Response from {} exceeds {} bytes", url, max_bytes));
        }
        bytes.extend_from_slice(&chunk);
    }
    String::from_utf8(bytes).map_err(|e| format!("Response from {} is not UTF-8: {}", url, e))
}

/// Fetch a raster image with a byte cap, rejecting SVG and non-image types.
pub(crate) async fn fetch_bounded_image(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<(String, Vec<u8>), String> {
    let mut response = client.get(url).send().await.map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {} for {}", response.status(), url));
    }
    if response
        .content_length()
        .is_some_and(|length| length > max_bytes as u64)
    {
        return Err(format!("Image from {} exceeds {} bytes", url, max_bytes));
    }
    let mime = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or_default()
        .trim()
        .to_ascii_lowercase();
    if !mime.starts_with("image/") || mime == "image/svg+xml" {
        return Err(format!("Unsupported image content type '{}'", mime));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > max_bytes {
            return Err(format!("Image from {} exceeds {} bytes", url, max_bytes));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok((mime, bytes))
}

/// Read a local file as UTF-8 text, rejecting files above `max_bytes`.
pub(crate) fn read_bounded_file(path: &str, max_bytes: usize) -> Result<String, String> {
    let metadata =
        std::fs::metadata(path).map_err(|e| format!("Failed to inspect {}: {}", path, e))?;
    if metadata.len() > max_bytes as u64 {
        return Err(format!("File {} exceeds {} bytes", path, max_bytes));
    }
    std::fs::read_to_string(path).map_err(|e| format!("Failed to read file {}: {}", path, e))
}

/// Extract all remote stylesheet URLs from the DOM tree.
/// Returns a Vec of URLs starting with http:// or https://.
pub(crate) fn extract_remote_stylesheet_urls(node: &Node, document_url: &str) -> Vec<String> {
    let mut urls = Vec::new();
    collect_remote_stylesheet_urls(node, document_url, &mut urls);
    urls
}

fn collect_remote_stylesheet_urls(node: &Node, document_url: &str, urls: &mut Vec<String>) {
    if let NodeType::Element(ref elem) = node.node_type {
        if elem.tag_name.eq_ignore_ascii_case("link") {
            let is_stylesheet = elem
                .attributes
                .get("rel")
                .map(|r| r.eq_ignore_ascii_case("stylesheet"))
                .unwrap_or(false);
            if is_stylesheet {
                if let Some(href) = elem.attributes.get("href") {
                    if let Ok(base) = url::Url::parse(document_url) {
                        if let Ok(resolved) = base.join(href) {
                            if matches!(resolved.scheme(), "http" | "https") {
                                urls.push(resolved.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    for child in &node.children {
        collect_remote_stylesheet_urls(child, document_url, urls);
    }
}

/// Extract and resolve `@import` target URLs from a stylesheet against `base_url`.
/// Handles `@import "x.css";`, `@import url(x.css);`, quoted `url()`, and trailing
/// media conditions. Only http(s) targets are returned.
pub(crate) fn extract_css_imports(css: &str, base_url: &str) -> Vec<String> {
    let Ok(base) = url::Url::parse(base_url) else {
        return Vec::new();
    };
    let lower = css.to_ascii_lowercase();
    let mut out = Vec::new();
    let mut from = 0;
    while let Some(rel) = lower[from..].find("@import") {
        let after = from + rel + "@import".len();
        let stmt_end = css[after..]
            .find(';')
            .map(|e| after + e)
            .unwrap_or(css.len());
        let stmt = css[after..stmt_end].trim();
        let stmt_lower = stmt.to_ascii_lowercase();
        from = stmt_end.saturating_add(1).min(css.len());

        let value = if let Some(p) = stmt_lower.find("url(") {
            stmt[p + 4..]
                .split(')')
                .next()
                .unwrap_or("")
                .trim()
                .trim_matches(['"', '\''])
                .to_string()
        } else if let Some(q0) = stmt.find(['"', '\'']) {
            let quote = stmt.as_bytes()[q0] as char;
            stmt[q0 + 1..].split(quote).next().unwrap_or("").to_string()
        } else {
            String::new()
        };

        if value.is_empty() || value.starts_with("data:") {
            continue;
        }
        if let Ok(resolved) = base.join(&value) {
            let resolved = resolved.to_string();
            if resolved.starts_with("http://") || resolved.starts_with("https://") {
                out.push(resolved);
            }
        }
    }
    out
}

/// Depth/count budget shared across a recursive `@import` expansion.
pub(crate) struct ImportBudget {
    pub(crate) visited: HashSet<String>,
    pub(crate) remaining: usize,
}

/// Recursively fetch `@import`ed stylesheets (bounded by depth and total count)
/// and inline their (rebased, further-expanded) text *before* the importing
/// sheet's own text, approximating `@import`'s lower cascade position.
pub(crate) fn expand_css_imports<'a>(
    client: &'a reqwest::Client,
    css: String,
    base_url: String,
    depth: usize,
    budget: &'a mut ImportBudget,
) -> std::pin::Pin<Box<dyn std::future::Future<Output = String> + Send + 'a>> {
    Box::pin(async move {
        if depth >= MAX_IMPORT_DEPTH || budget.remaining == 0 {
            return css;
        }
        let mut prefix = String::new();
        for import_url in extract_css_imports(&css, &base_url) {
            if budget.remaining == 0 {
                break;
            }
            if !budget.visited.insert(import_url.clone()) {
                continue;
            }
            budget.remaining -= 1;
            if let Ok(text) =
                fetch_bounded_text(client, &import_url, MAX_CSS_BYTES, &["text/css"]).await
            {
                println!(
                    "[AETHER ENGINE] Fetched @import stylesheet: {} ({} bytes)",
                    import_url,
                    text.len()
                );
                let rebased = rebase_css_urls(&text, &import_url);
                let expanded =
                    expand_css_imports(client, rebased, import_url.clone(), depth + 1, budget)
                        .await;
                prefix.push_str(&expanded);
                prefix.push('\n');
            }
        }
        format!("{prefix}{css}")
    })
}

/// Collect absolute http(s) `<img src>` URLs from the DOM.
pub(crate) fn collect_image_urls(node: &Node, urls: &mut Vec<String>) {
    if let NodeType::Element(element) = &node.node_type {
        if element.tag_name == "img" {
            if let Some(src) = element.attributes.get("src") {
                if src.starts_with("http://") || src.starts_with("https://") {
                    urls.push(src.clone());
                }
            }
        }
    }
    for child in &node.children {
        collect_image_urls(child, urls);
    }
}

/// Replace `<img src>` values using the given URL → data-URI/empty map.
pub(crate) fn replace_image_urls(node: &mut Node, replacements: &HashMap<String, String>) {
    if let NodeType::Element(element) = &mut node.node_type {
        if element.tag_name == "img" {
            if let Some(src) = element.attributes.get_mut("src") {
                if let Some(replacement) = replacements.get(src) {
                    *src = replacement.clone();
                }
            }
        }
    }
    for child in &mut node.children {
        replace_image_urls(child, replacements);
    }
}
