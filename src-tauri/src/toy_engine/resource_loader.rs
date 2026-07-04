//! Resource loader — bounded HTTP(S) fetching of HTML, CSS, and images, plus
//! `@import` expansion and DOM URL collection/rewriting for images.

use crate::toy_engine::html::{Node, NodeType};
use crate::toy_engine::limits::{MAX_CSS_BYTES, MAX_IMPORT_DEPTH};
use crate::toy_engine::url_resolver::rebase_css_urls;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

const CACHE_TTL: Duration = Duration::from_secs(60);
const TEXT_CACHE_ENTRIES: usize = 8;
const IMAGE_CACHE_ENTRIES: usize = 16;

type TextCache = VecDeque<(String, String, Instant)>;
type ImageCache = VecDeque<(String, String, Vec<u8>, Instant)>;
static TEXT_CACHE: OnceLock<Mutex<TextCache>> = OnceLock::new();
static IMAGE_CACHE: OnceLock<Mutex<ImageCache>> = OnceLock::new();

fn cached_text(url: &str, max_bytes: usize) -> Option<String> {
    let mut cache = TEXT_CACHE.get_or_init(Default::default).lock().ok()?;
    cache.retain(|(_, _, inserted)| inserted.elapsed() <= CACHE_TTL);
    cache
        .iter()
        .find(|(cached_url, text, _)| cached_url == url && text.len() <= max_bytes)
        .map(|(_, text, _)| text.clone())
}

fn cache_text(url: &str, text: &str) {
    if let Ok(mut cache) = TEXT_CACHE.get_or_init(Default::default).lock() {
        cache.retain(|(cached_url, _, _)| cached_url != url);
        cache.push_back((url.into(), text.into(), Instant::now()));
        while cache.len() > TEXT_CACHE_ENTRIES {
            cache.pop_front();
        }
    }
}

fn cached_image(url: &str, max_bytes: usize) -> Option<(String, Vec<u8>)> {
    let mut cache = IMAGE_CACHE.get_or_init(Default::default).lock().ok()?;
    cache.retain(|(_, _, _, inserted)| inserted.elapsed() <= CACHE_TTL);
    cache
        .iter()
        .find(|(cached_url, _, bytes, _)| cached_url == url && bytes.len() <= max_bytes)
        .map(|(_, mime, bytes, _)| (mime.clone(), bytes.clone()))
}

fn cache_image(url: &str, mime: &str, bytes: &[u8]) {
    if let Ok(mut cache) = IMAGE_CACHE.get_or_init(Default::default).lock() {
        cache.retain(|(cached_url, _, _, _)| cached_url != url);
        cache.push_back((url.into(), mime.into(), bytes.into(), Instant::now()));
        while cache.len() > IMAGE_CACHE_ENTRIES {
            cache.pop_front();
        }
    }
}

/// HTML link-type values are an ASCII-whitespace separated token list, not a
/// single keyword. Browsers therefore accept values such as
/// `rel="preload stylesheet"` and mixed casing.
pub(crate) fn rel_contains(rel: &str, wanted: &str) -> bool {
    rel.split_ascii_whitespace()
        .any(|token| token.eq_ignore_ascii_case(wanted))
}

fn decode_text_bytes(bytes: Vec<u8>, content_type: &str, url: &str) -> Result<String, String> {
    let header_label = content_type
        .split(';')
        .skip(1)
        .find_map(|part| part.trim().strip_prefix("charset="))
        .map(|value| value.trim_matches(['\"', '\'']).as_bytes().to_vec());
    // HTML permits an early <meta charset> declaration when the response
    // header omits one. Keep the sniff bounded to the first 1024 bytes.
    let sniff = String::from_utf8_lossy(&bytes[..bytes.len().min(1024)]).to_ascii_lowercase();
    let meta_label = sniff.find("charset=").and_then(|start| {
        let rest = sniff[start + "charset=".len()..].trim_start_matches([' ', '\"', '\'']);
        let end = rest
            .find(|ch: char| ch.is_ascii_whitespace() || matches!(ch, '\"' | '\'' | '>' | ';'))
            .unwrap_or(rest.len());
        (!rest[..end].is_empty()).then(|| rest.as_bytes()[..end].to_vec())
    });
    let encoding = header_label
        .as_deref()
        .or(meta_label.as_deref())
        .and_then(encoding_rs::Encoding::for_label)
        .unwrap_or(encoding_rs::UTF_8);
    let (decoded, _, had_errors) = encoding.decode(&bytes);
    if had_errors && encoding == encoding_rs::UTF_8 {
        return Err(format!("Response from {} contains invalid UTF-8", url));
    }
    Ok(decoded.into_owned())
}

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
    if let Some(text) = cached_text(url, max_bytes) {
        return Ok(text);
    }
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
    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !content_type.is_empty() {
        let checked_type = content_type.as_str();
        if !accepted_types
            .iter()
            .any(|kind| checked_type.contains(kind))
        {
            return Err(format!(
                "Unsupported content type '{}' for {}",
                checked_type, url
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
    let text = decode_text_bytes(bytes, &content_type, url)?;
    cache_text(url, &text);
    Ok(text)
}

const MAX_SVG_EDGE: u32 = 4096;
const MAX_SVG_PIXELS: u64 = 16_000_000;

/// Parse an SVG into a deliberately non-executable tree and rasterize it before
/// it can enter Aether's output document. `from_data_nested` disables linked
/// image loading; disabling usvg's default features also leaves text/font
/// resolution unavailable to untrusted image documents.
fn rasterize_svg_image(bytes: &[u8]) -> Result<Vec<u8>, String> {
    let lexical = String::from_utf8_lossy(bytes).to_ascii_lowercase();
    if lexical.contains("<!doctype") || lexical.contains("<!entity") {
        return Err("SVG contains a DTD or entity declaration".into());
    }

    let options = usvg::Options::default();
    let tree = usvg::Tree::from_data_nested(bytes, &options)
        .map_err(|error| format!("Invalid SVG: {error}"))?;
    let size = tree.size();
    let width = size.width().ceil() as u32;
    let height = size.height().ceil() as u32;
    if width == 0
        || height == 0
        || width > MAX_SVG_EDGE
        || height > MAX_SVG_EDGE
        || u64::from(width) * u64::from(height) > MAX_SVG_PIXELS
    {
        return Err(format!(
            "SVG dimensions {width}x{height} exceed render limits"
        ));
    }

    let mut pixmap = resvg::tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| "Unable to allocate SVG raster surface".to_string())?;
    resvg::render(
        &tree,
        resvg::tiny_skia::Transform::identity(),
        &mut pixmap.as_mut(),
    );
    pixmap
        .encode_png()
        .map_err(|error| format!("Unable to encode rasterized SVG: {error}"))
}

/// Fetch a bounded image. SVG source is parsed and rasterized; untrusted XML is
/// never embedded into Aether's output SVG.
pub(crate) async fn fetch_bounded_image(
    client: &reqwest::Client,
    url: &str,
    max_bytes: usize,
) -> Result<(String, Vec<u8>), String> {
    if let Some(image) = cached_image(url, max_bytes) {
        return Ok(image);
    }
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
    if !mime.starts_with("image/") {
        return Err(format!("Unsupported image content type '{}'", mime));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|e| e.to_string())? {
        if bytes.len() + chunk.len() > max_bytes {
            return Err(format!("Image from {} exceeds {} bytes", url, max_bytes));
        }
        bytes.extend_from_slice(&chunk);
    }
    let (mime, bytes) = if mime == "image/svg+xml" {
        ("image/png".to_string(), rasterize_svg_image(&bytes)?)
    } else {
        (mime, bytes)
    };
    cache_image(url, &mime, &bytes);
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
                .map(|r| rel_contains(r, "stylesheet"))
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

/// Collect absolute HTTP(S) resources referenced by CSS `url(...)` values.
/// Import URLs are harmless here: the image fetcher's MIME check rejects CSS.
pub(crate) fn extract_css_resource_urls(css: &str) -> Vec<String> {
    let lower = css.to_ascii_lowercase();
    let mut cursor = 0;
    let mut urls = Vec::new();
    while let Some(relative) = lower[cursor..].find("url(") {
        let start = cursor + relative + 4;
        let Some(relative_end) = css[start..].find(')') else {
            break;
        };
        let end = start + relative_end;
        let value = css[start..end].trim().trim_matches(['\"', '\'']);
        if value.starts_with("http://") || value.starts_with("https://") {
            urls.push(value.to_string());
        }
        cursor = end + 1;
    }
    urls.sort();
    urls.dedup();
    urls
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

/// Attach decoded intrinsic dimensions to images that do not already provide
/// HTML width/height attributes. Layout already understands those attributes,
/// so this preserves aspect ratio without coupling the loader to layout types.
pub(crate) fn apply_image_dimensions(node: &mut Node, dimensions: &HashMap<String, (u32, u32)>) {
    if let NodeType::Element(element) = &mut node.node_type {
        if element.tag_name.eq_ignore_ascii_case("img") {
            if let Some((width, height)) = element
                .attributes
                .get("src")
                .and_then(|src| dimensions.get(src))
            {
                element
                    .attributes
                    .entry("width".into())
                    .or_insert_with(|| width.to_string());
                element
                    .attributes
                    .entry("height".into())
                    .or_insert_with(|| height.to_string());
            }
        }
    }
    for child in &mut node.children {
        apply_image_dimensions(child, dimensions);
    }
}

#[cfg(test)]
mod tests {
    use super::{apply_image_dimensions, decode_text_bytes, rasterize_svg_image, rel_contains};
    use crate::toy_engine::html::{parse_html, NodeType};
    use std::collections::HashMap;

    #[test]
    fn stylesheet_rel_is_a_case_insensitive_token_list() {
        assert!(rel_contains("preload StyleSheet alternate", "stylesheet"));
        assert!(!rel_contains("mystylesheet", "stylesheet"));
    }

    #[test]
    fn decodes_legacy_charset_from_header() {
        let decoded = decode_text_bytes(
            vec![b'c', b'a', b'f', 0xE9],
            "text/html; charset=windows-1252",
            "https://example.test",
        )
        .unwrap();
        assert_eq!(decoded, "café");
    }

    #[test]
    fn sniffs_early_meta_charset() {
        let decoded = decode_text_bytes(
            b"<meta charset=windows-1252><p>caf\xe9</p>".to_vec(),
            "text/html",
            "https://example.test",
        )
        .unwrap();
        assert!(decoded.contains("café"));
    }

    #[test]
    fn adds_intrinsic_image_dimensions_without_overwriting_author_values() {
        let mut root = parse_html("<img src='https://example.test/a.png' width='50'>".into());
        let dimensions = HashMap::from([("https://example.test/a.png".into(), (640, 480))]);
        apply_image_dimensions(&mut root, &dimensions);
        fn image(
            node: &crate::toy_engine::html::Node,
        ) -> Option<&crate::toy_engine::html::ElementData> {
            if let NodeType::Element(element) = &node.node_type {
                if element.tag_name == "img" {
                    return Some(element);
                }
            }
            node.children.iter().find_map(image)
        }
        let image = image(&root).unwrap();
        assert_eq!(
            image.attributes.get("width").map(String::as_str),
            Some("50")
        );
        assert_eq!(
            image.attributes.get("height").map(String::as_str),
            Some("480")
        );
    }

    #[test]
    fn svg_images_are_parsed_and_rasterized_with_intrinsic_dimensions() {
        let png = rasterize_svg_image(
            br##"<svg xmlns="http://www.w3.org/2000/svg" width="80" height="40" viewBox="0 0 8 4"><path fill="#fff" d="M0 0h8v4z"/></svg>"##,
        )
        .unwrap();
        let decoded = image::load_from_memory(&png).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (80, 40));
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn svg_rasterizer_fails_closed_on_entities_and_oversized_surfaces() {
        assert!(rasterize_svg_image(
            br#"<!DOCTYPE svg [<!ENTITY xxe SYSTEM "file:///secret">]><svg/>"#
        )
        .is_err());
        assert!(rasterize_svg_image(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="4097" height="1"/>"#
        )
        .is_err());
        assert!(rasterize_svg_image(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="4096" height="4096"/>"#
        )
        .is_err());
    }

    #[test]
    fn svg_active_nodes_and_external_images_never_reach_output_xml() {
        let png = rasterize_svg_image(
            br#"<svg xmlns="http://www.w3.org/2000/svg" width="8" height="8"><script>alert(1)</script><foreignObject>html</foreignObject><image href="https://tracker.invalid/x.png"/></svg>"#,
        )
        .unwrap();
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
        assert!(!String::from_utf8_lossy(&png).contains("tracker.invalid"));
    }
}
