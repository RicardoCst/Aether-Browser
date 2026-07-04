//! IPC entry point — the async `run_toy_engine` command called by the Tauri
//! handler. It owns the render lease (serialization guard) and orchestrates the
//! other toy-engine modules: fetch (resource_loader) → resolve URLs
//! (url_resolver) → render (pipeline) → serialize (serialize).

use crate::toy_engine::fallback::generate_fallback_page;
use crate::toy_engine::html::parse_html;
use crate::toy_engine::limits::{
    validate_dom_budget, MAX_CSS_BYTES, MAX_HTML_BYTES, MAX_IMPORT_TOTAL,
};
use crate::toy_engine::pipeline::{
    default_ua_css, has_visible_content, render_dom_pipeline, RenderEnvironment,
};
use crate::toy_engine::resource_loader::{
    apply_image_dimensions, browser_client_builder, collect_image_urls, expand_css_imports,
    extract_css_resource_urls, extract_remote_stylesheet_urls, fetch_bounded_image,
    fetch_bounded_text, read_bounded_file, replace_image_urls, ImportBudget,
};
use crate::toy_engine::url_resolver::{rebase_css_urls, resolve_resource_urls};
use std::sync::atomic::{AtomicBool, Ordering};

static RENDERING: AtomicBool = AtomicBool::new(false);

struct RenderLease;

impl RenderLease {
    fn acquire() -> Result<Self, String> {
        RENDERING
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .map(|_| Self)
            .map_err(|_| "A previous page is still rendering. Please wait a moment.".to_string())
    }
}

impl Drop for RenderLease {
    fn drop(&mut self) {
        RENDERING.store(false, Ordering::Release);
    }
}

/// Async entry point for the Tauri `render_page_natively` command.
/// Returns the layout tree as a JSON string.
pub async fn run_toy_engine(
    url: String,
    viewport_width: Option<f32>,
    viewport_height: Option<f32>,
    prefers_dark: Option<bool>,
) -> Result<String, String> {
    // The lease is ultimately owned by the render worker. If the caller times
    // out, it remains held until that worker really exits.
    let lease = RenderLease::acquire()?;
    let html = if url.starts_with("file://") {
        let path = url.replace("file:///", "").replace("%20", " ");
        read_bounded_file(&path, MAX_HTML_BYTES)?
    } else if url.to_lowercase().starts_with("c:\\") || url.to_lowercase().starts_with("c:/") {
        read_bounded_file(&url, MAX_HTML_BYTES)?
    } else {
        // Phase 6: send a real browser User-Agent to get server-rendered HTML
        let client = browser_client_builder()
            .timeout(std::time::Duration::from_secs(15))
            .connect_timeout(std::time::Duration::from_secs(10))
            .build()
            .map_err(|e| e.to_string())?;
        fetch_bounded_text(
            &client,
            &url,
            MAX_HTML_BYTES,
            &["text/html", "application/xhtml+xml"],
        )
        .await
        .map_err(|e| format!("Network document fetch failed: {}", e))?
    };

    // Determine the base path for resolving relative stylesheet references
    let base_path: Option<String> = if url.starts_with("file://") {
        Some(url.replace("file:///", "").replace("%20", " "))
    } else if url.to_lowercase().starts_with("c:\\") || url.to_lowercase().starts_with("c:/") {
        Some(url.clone())
    } else {
        None
    };

    // Pre-parse HTML once to check for visible content and extract remote CSS URLs.
    // This avoids parsing the HTML 3 times (was: once here, once for CSS, once in render_pipeline).
    let mut pre_dom = parse_html(html.clone());
    validate_dom_budget(&pre_dom)?;
    // Visibility must reflect the subset of page-load JavaScript we support;
    // otherwise an empty app shell that fills an existing node is incorrectly
    // replaced by the SPA fallback before its script ever runs.
    let pre_scripts = crate::toy_engine::js::extract_scripts(&pre_dom);
    if !pre_scripts.is_empty() {
        let snapshot = crate::toy_engine::js::DomSnapshot::from_tree(&pre_dom);
        let result = crate::toy_engine::js::execute_scripts(pre_scripts, &snapshot);
        crate::toy_engine::js::apply_mutations(&mut pre_dom, &result.mutations);
    }

    // Phase 6: detect JS-only pages and generate a fallback
    let url_clone = url.clone();
    let mut render_dom = if !has_visible_content(&pre_dom) {
        parse_html(generate_fallback_page(&url_clone))
    } else {
        pre_dom
    };

    let default_css = default_ua_css();

    let mut remaining_image_slots = 10_usize;
    if url.starts_with("http://") || url.starts_with("https://") {
        resolve_resource_urls(&mut render_dom, &url);
        let mut image_urls = Vec::new();
        collect_image_urls(&render_dom, &mut image_urls);
        image_urls.sort();
        image_urls.dedup();
        let image_client = browser_client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .map_err(|e| e.to_string())?;
        let mut replacements = std::collections::HashMap::new();
        let mut image_dimensions = std::collections::HashMap::new();
        for image_url in image_urls.iter().skip(10) {
            replacements.insert(image_url.clone(), String::new());
        }
        let mut image_tasks = tokio::task::JoinSet::new();
        let scheduled_images = image_urls.len().min(remaining_image_slots);
        remaining_image_slots -= scheduled_images;
        for image_url in image_urls.into_iter().take(scheduled_images) {
            let client = image_client.clone();
            image_tasks.spawn(async move {
                let result = fetch_bounded_image(&client, &image_url, 2 * 1024 * 1024).await;
                (image_url, result)
            });
        }
        while let Some(task) = image_tasks.join_next().await {
            let Ok((image_url, result)) = task else {
                continue;
            };
            match result {
                Ok((mime, bytes)) => {
                    if let Ok(reader) =
                        image::io::Reader::new(std::io::Cursor::new(&bytes)).with_guessed_format()
                    {
                        if let Ok(dimensions) = reader.into_dimensions() {
                            image_dimensions.insert(image_url.clone(), dimensions);
                        }
                    }
                    use base64::Engine;
                    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
                    replacements.insert(image_url, format!("data:{};base64,{}", mime, encoded));
                }
                Err(error) => {
                    println!(
                        "[AETHER ENGINE] Failed to fetch image '{}': {}",
                        image_url, error
                    );
                    // Never let output SVG trigger an uncontrolled follow-up request.
                    replacements.insert(image_url, String::new());
                }
            }
        }
        apply_image_dimensions(&mut render_dom, &image_dimensions);
        replace_image_urls(&mut render_dom, &replacements);
    }

    // Pre-fetch remote stylesheets asynchronously before entering the sync render thread.
    let mut prefetched_css = {
        let remote_urls = if url.starts_with("http://") || url.starts_with("https://") {
            extract_remote_stylesheet_urls(&render_dom, &url)
        } else {
            Vec::new()
        };
        if remote_urls.is_empty() {
            String::new()
        } else {
            // Cap at 5 stylesheets to prevent excessively slow page loads
            let capped_urls: Vec<_> = remote_urls.into_iter().take(5).collect();
            println!(
                "[AETHER ENGINE] Fetching {} remote stylesheet(s)...",
                capped_urls.len()
            );
            let client = browser_client_builder()
                .timeout(std::time::Duration::from_secs(3))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new());

            let mut budget = ImportBudget {
                visited: capped_urls.iter().cloned().collect(),
                remaining: MAX_IMPORT_TOTAL,
            };
            let mut stylesheet_tasks = tokio::task::JoinSet::new();
            for (index, css_url) in capped_urls.iter().cloned().enumerate() {
                let task_client = client.clone();
                stylesheet_tasks.spawn(async move {
                    let result =
                        fetch_bounded_text(&task_client, &css_url, MAX_CSS_BYTES, &["text/css"])
                            .await;
                    (index, css_url, result)
                });
            }
            let mut top_level = Vec::new();
            while let Some(task) = stylesheet_tasks.join_next().await {
                if let Ok(result) = task {
                    top_level.push(result);
                }
            }
            // Network completion order must not alter CSS cascade order.
            top_level.sort_by_key(|(index, _, _)| *index);
            let mut fetched = String::new();
            for (_, css_url, result) in top_level {
                match result {
                    Ok(text) => {
                        println!(
                            "[AETHER ENGINE] Fetched remote stylesheet: {} ({} bytes)",
                            &css_url,
                            text.len()
                        );
                        let rebased = rebase_css_urls(&text, &css_url);
                        // Inline any @import-ed stylesheets (bounded recursion).
                        let expanded =
                            expand_css_imports(&client, rebased, css_url.clone(), 0, &mut budget)
                                .await;
                        fetched.push_str(&expanded);
                        fetched.push('\n');
                    }
                    Err(e) => println!(
                        "[AETHER ENGINE] Failed to fetch stylesheet '{}': {}",
                        &css_url, e
                    ),
                }
            }
            fetched
        }
    };

    // Embed bounded CSS background images just like <img> resources. The
    // rebasing pass above has already made these URLs absolute.
    if remaining_image_slots > 0 && !prefetched_css.is_empty() {
        let css_image_urls = extract_css_resource_urls(&prefetched_css);
        let client = browser_client_builder()
            .timeout(std::time::Duration::from_secs(5))
            .build()
            .unwrap_or_else(|_| reqwest::Client::new());
        let mut tasks = tokio::task::JoinSet::new();
        for resource_url in css_image_urls.into_iter().take(remaining_image_slots) {
            let task_client = client.clone();
            tasks.spawn(async move {
                let result =
                    fetch_bounded_image(&task_client, &resource_url, 2 * 1024 * 1024).await;
                (resource_url, result)
            });
        }
        while let Some(Ok((resource_url, Ok((mime, bytes))))) = tasks.join_next().await {
            use base64::Engine;
            let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
            prefetched_css =
                prefetched_css.replace(&resource_url, &format!("data:{};base64,{}", mime, encoded));
        }
    }

    // Native mode is deliberately best-effort. Unsupported web-platform
    // features degrade inside the toy engine instead of forcing Chromium.

    // Spawn on a thread with a 16 MB stack to handle deeply nested DOM trees.
    // Wrap in a timeout so the UI never gets stuck on "Rendering..." forever.
    let handle = std::thread::Builder::new()
        .name("aether-render".into())
        .stack_size(16 * 1024 * 1024)
        .spawn(move || {
            let _lease = lease;
            let document_url =
                if url_clone.starts_with("http://") || url_clone.starts_with("https://") {
                    Some(url_clone.as_str())
                } else {
                    None
                };
            render_dom_pipeline(
                render_dom,
                default_css,
                base_path.as_deref(),
                prefetched_css,
                document_url,
                false,
                RenderEnvironment {
                    prefers_dark: prefers_dark.unwrap_or(false),
                    viewport_size: (
                        viewport_width.unwrap_or(800.0),
                        viewport_height.unwrap_or(600.0),
                    ),
                },
            )
        })
        .map_err(|e| format!("Failed to spawn render thread: {}", e))?;

    // Wait for the render thread, but with a 10-second timeout
    let start = std::time::Instant::now();
    let timeout = std::time::Duration::from_secs(10);
    let result: Result<String, String> = loop {
        if handle.is_finished() {
            match handle.join() {
                Ok(json) => break Ok(json),
                Err(_) => break Err("Render thread panicked".to_string()),
            }
        }
        if start.elapsed() > timeout {
            break Err("Render timed out after 10 seconds. The worker is still winding down; native rendering remains busy until it exits.".to_string());
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };

    result
}

// ============================================================================
// Tests
// ============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::toy_engine::pipeline::render_pipeline;
    use crate::toy_engine::resource_loader::extract_css_imports;
    use crate::toy_engine::serialize::{SerializableBox, SerializableRect};

    #[test]
    fn test_pipeline() {
        let html =
            r#"<html><body><div id="main" class="container">Test</div></body></html>"#.to_string();
        let css = "#main { width: 100px; height: 50px; }".to_string();
        let json = render_pipeline(html, css, None, String::new(), None);
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        // Root box is the <html> element which gets the full viewport width
        assert_eq!(root.rect.width, 800.0);
    }

    #[test]
    fn resolves_document_relative_resources() {
        let mut dom =
            parse_html("<div><img src='../img/p.png'><a href='/next'>next</a></div>".into());
        resolve_resource_urls(&mut dom, "https://example.test/docs/page.html");
        let debug = format!("{dom:?}");
        assert!(debug.contains("https://example.test/img/p.png"));
        assert!(debug.contains("https://example.test/next"));
    }

    #[test]
    fn render_lease_stays_exclusive_until_owner_drops() {
        let lease = RenderLease::acquire().unwrap();
        assert!(RenderLease::acquire().is_err());
        drop(lease);
        assert!(RenderLease::acquire().is_ok());
    }

    #[test]
    fn serializes_padding_and_border_geometry() {
        let html = "<div style='display:block;width:100px;height:20px;padding:5px;border:2px solid red;background:blue'>x</div>".into();
        let json = render_pipeline(html, default_ua_css(), None, String::new(), None);
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        fn find<'a>(node: &'a SerializableBox, tag: &str) -> Option<&'a SerializableBox> {
            if node.tag_name.as_deref() == Some(tag) {
                return Some(node);
            }
            node.children.iter().find_map(|child| find(child, tag))
        }
        let div = find(&root, "div").unwrap();
        assert!(div.background_rect.is_some());
        assert!(div.border_rect.is_some());
        assert_eq!(div.border_widths, Some([2.0, 2.0, 2.0, 2.0]));
        assert_eq!(div.border_color, Some([255, 0, 0, 255]));
    }

    #[test]
    fn motherfuckingwebsite_semantic_blocks_flow_vertically() {
        let html = include_str!("../../../Tests/Motherfucking WebsiteViaChrome.htm").to_string();
        let json = render_pipeline(html, default_ua_css(), None, String::new(), None);
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        fn collect_blocks<'a>(node: &'a SerializableBox, blocks: &mut Vec<&'a SerializableBox>) {
            if matches!(
                node.tag_name.as_deref(),
                Some("header" | "h1" | "h2" | "h3" | "p" | "ul" | "blockquote")
            ) {
                blocks.push(node);
            }
            for child in &node.children {
                collect_blocks(child, blocks);
            }
        }
        let mut blocks = Vec::new();
        collect_blocks(&root, &mut blocks);
        assert!(blocks
            .windows(2)
            .all(|pair| pair[1].rect.y >= pair[0].rect.y));
        let h1 = blocks
            .iter()
            .find(|node| node.tag_name.as_deref() == Some("h1"))
            .unwrap();
        assert!(
            h1.rect.height <= 50.0,
            "h1 unexpectedly wrapped: {}",
            h1.rect.height
        );
    }

    #[test]
    fn motherfuckingwebsite_inline_fragments_do_not_paint_over_each_other() {
        let html = include_str!("../../../Tests/Motherfucking WebsiteViaChrome.htm").to_string();
        let root_node = parse_html(html);
        let json = render_dom_pipeline(
            root_node,
            default_ua_css(),
            None,
            String::new(),
            None,
            true,
            RenderEnvironment {
                prefers_dark: false,
                viewport_size: (1249.0, 720.0),
            },
        );
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        fn collect_paragraphs<'a>(
            node: &'a SerializableBox,
            paragraphs: &mut Vec<&'a SerializableBox>,
        ) {
            if node.tag_name.as_deref() == Some("p") {
                paragraphs.push(node);
            }
            for child in &node.children {
                collect_paragraphs(child, paragraphs);
            }
        }
        let mut paragraphs = Vec::new();
        collect_paragraphs(&root, &mut paragraphs);
        let paragraph = paragraphs.last().unwrap();
        let mut commands = Vec::new();
        crate::toy_engine::paint::paint_box(paragraph, &mut commands);
        let texts: Vec<_> = commands
            .iter()
            .filter_map(|command| match command {
                crate::toy_engine::paint::PaintCommand::DrawText {
                    x,
                    y,
                    text,
                    font_size,
                    bold,
                    ..
                } => Some((
                    *x,
                    *y,
                    crate::toy_engine::text_metrics::measure_str(
                        text,
                        *font_size,
                        crate::toy_engine::text_metrics::FontStyle {
                            monospace: false,
                            bold: *bold,
                        },
                    ),
                    text,
                    *font_size,
                )),
                _ => None,
            })
            .collect();
        let strong = texts
            .iter()
            .find(|(_, _, _, text, _)| text.as_str() == "ones")
            .unwrap();
        let trailing = texts
            .iter()
            .find(|(_, _, _, text, _)| text.as_str() == "Websites")
            .unwrap();
        assert_eq!(
            trailing.1, strong.1,
            "text after </strong> should continue on the same line when space remains"
        );
        for (index, left) in texts.iter().enumerate() {
            for right in &texts[index + 1..] {
                if (left.1 - right.1).abs() < 0.1 {
                    assert!(
                        left.0 + left.2 <= right.0 + 0.1 || right.0 + right.2 <= left.0 + 0.1,
                        "overlapping text fragments on y={}: '{}' ({:.1}..{:.1}) and '{}' ({:.1}..{:.1})",
                        left.1,
                        left.3,
                        left.0,
                        left.0 + left.2,
                        right.3,
                        right.0,
                        right.0 + right.2
                    );
                }
            }
        }
    }

    #[test]
    fn words_after_nested_inline_use_remaining_line_space() {
        // Width tuned to real Helvetica metrics: "alpha beta go" ≈ 84.8px fits,
        // adding " on" (≈ +19.5px) must wrap.
        let html = "<style>p { width:95px }</style><p>alpha <strong>beta</strong> go on later</p>";
        let json = render_pipeline(html.into(), default_ua_css(), None, String::new(), None);
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        let mut commands = Vec::new();
        crate::toy_engine::paint::paint_box(&root, &mut commands);
        let word_y = |needle: &str| {
            commands
                .iter()
                .find_map(|command| match command {
                    crate::toy_engine::paint::PaintCommand::DrawText { y, text, .. }
                        if text == needle =>
                    {
                        Some(*y)
                    }
                    _ => None,
                })
                .unwrap()
        };
        assert_eq!(word_y("beta"), word_y("go"));
        assert!(word_y("on") > word_y("go"));
    }

    #[test]
    fn fragmented_inline_text_aligns_as_a_complete_line() {
        let html =
            "<style>p { width:200px; text-align:center }</style><p>alpha <strong>beta</strong></p>";
        let json = render_pipeline(html.into(), default_ua_css(), None, String::new(), None);
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        fn find_tag<'a>(node: &'a SerializableBox, tag: &str) -> Option<&'a SerializableBox> {
            if node.tag_name.as_deref() == Some(tag) {
                return Some(node);
            }
            node.children.iter().find_map(|child| find_tag(child, tag))
        }
        fn collect_fragments(node: &SerializableBox, rects: &mut Vec<SerializableRect>) {
            rects.extend(
                node.text_fragments
                    .iter()
                    .map(|fragment| fragment.rect.clone()),
            );
            for child in &node.children {
                collect_fragments(child, rects);
            }
        }
        let paragraph = find_tag(&root, "p").unwrap();
        let mut fragments = Vec::new();
        collect_fragments(paragraph, &mut fragments);
        let min_x = fragments.iter().map(|rect| rect.x).fold(f32::MAX, f32::min);
        let max_x = fragments
            .iter()
            .map(|rect| rect.x + rect.width)
            .fold(f32::MIN, f32::max);
        let line_center = (min_x + max_x) / 2.0;
        let container_center = paragraph.rect.x + paragraph.rect.width / 2.0;
        assert!((line_center - container_center).abs() < 0.1);
    }

    #[test]
    fn inline_line_is_one_selectable_text_with_spaced_word_tspans() {
        // Words on the same visual line must be emitted as a single <text>
        // element (so the browser selects/copies them as continuous text),
        // each word its own space-suffixed <tspan> (so copy yields spaced
        // words and double-click selects a whole word), with linked words
        // still wrapped in <a> for click navigation.
        let html = "<style>p { width:600px }</style>\
                    <p>alpha bravo <strong>charlie</strong> <a href=\"https://ex.test/x\">delta</a></p>";
        let json = render_pipeline(html.into(), default_ua_css(), None, String::new(), None);
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        let svg = crate::toy_engine::svg_backend::paint_to_svg(&root);

        assert_eq!(
            svg.matches("<text xml:space=\"preserve\">").count(),
            1,
            "expected a single grouped <text> line:\n{svg}"
        );
        for word in ["alpha", "bravo", "charlie", "delta"] {
            assert!(
                svg.contains(&format!(">{word} </tspan>")),
                "word `{word}` should be a space-suffixed tspan:\n{svg}"
            );
        }
        assert!(
            svg.contains("href=\"https://ex.test/x\""),
            "linked word must stay clickable:\n{svg}"
        );
    }

    #[test]
    fn best_site_core_css_matches_browser_geometry_and_dark_media() {
        let root_node = parse_html(
            "<html><body><h1>The <i>best</i> website</h1><p class='st'>For real.</p><h2>Styling?</h2></body></html>".into(),
        );
        let css = "body{font-family:Open Sans,Arial;color:#454545;font-size:16px;margin:2em auto;max-width:800px;padding:1em;line-height:1.4}p.st{margin-top:-1em}@media (prefers-color-scheme:dark){html{background-color:#000}body{color:#d9d9d9}}".into();
        let json = render_dom_pipeline(
            root_node,
            default_ua_css(),
            None,
            css,
            None,
            false,
            RenderEnvironment {
                prefers_dark: true,
                viewport_size: (1280.0, 720.0),
            },
        );
        let root: SerializableBox = serde_json::from_str(&json).unwrap();
        fn find<'a>(node: &'a SerializableBox, tag: &str) -> Option<&'a SerializableBox> {
            if node.tag_name.as_deref() == Some(tag) {
                return Some(node);
            }
            node.children.iter().find_map(|child| find(child, tag))
        }
        let html = find(&root, "html").unwrap();
        let body = find(&root, "body").unwrap();
        let h1 = find(&root, "h1").unwrap();
        let h2 = find(&root, "h2").unwrap();
        assert_eq!(html.background_color, Some([0, 0, 0, 255]));
        assert_eq!(body.text_color, Some([217, 217, 217, 255]));
        assert!((body.rect.x - 240.0).abs() < 0.1);
        assert!((body.rect.width - 800.0).abs() < 0.1);
        assert!((h1.rect.y - 69.44).abs() < 0.2);
        assert!((h1.rect.height - 44.8).abs() < 0.1);
        assert!((h2.rect.height - 33.6).abs() < 0.1);
    }

    #[test]
    fn extracts_and_resolves_css_imports() {
        let css = "@import \"reset.css\";\n\
                   @import url(theme/dark.css) screen and (min-width:700px);\n\
                   @import url('https://cdn.test/x.css');\n\
                   @import 'data:text/css,foo';\n\
                   .x { color:red }";
        let imports = extract_css_imports(css, "https://ex.test/css/main.css");
        assert_eq!(
            imports,
            vec![
                "https://ex.test/css/reset.css".to_string(),
                "https://ex.test/css/theme/dark.css".to_string(),
                "https://cdn.test/x.css".to_string(),
            ]
        );
    }

    #[tokio::test]
    #[ignore = "live network cross-engine diagnostic"]
    async fn cross_examine_live_websites() {
        for url in [
            "https://thebestmotherfucking.website/",
            "https://example.com/",
            "https://info.cern.ch/hypertext/WWW/TheProject.html",
            "https://httpbin.org/html",
            "https://www.w3.org/Style/Examples/011/mypage.html",
        ] {
            let json = run_toy_engine(url.to_string(), Some(1280.0), Some(720.0), Some(true))
                .await
                .unwrap();
            let root: SerializableBox = serde_json::from_str(&json).unwrap();
            struct Stats {
                nodes: usize,
                text_chars: usize,
                links: usize,
                images: usize,
                zero_sized: usize,
                max_bottom: f32,
                body: Option<(f32, f32, f32, f32)>,
                headings: Vec<(String, f32, f32, f32, f32)>,
            }
            fn walk(node: &SerializableBox, stats: &mut Stats) {
                stats.nodes += 1;
                if let Some(text) = &node.text_content {
                    stats.text_chars += text.trim().chars().count();
                }
                if node.link_url.is_some() {
                    stats.links += 1;
                }
                if node.image_url.is_some() {
                    stats.images += 1;
                }
                if node.visible && node.rect.width <= 0.0 && node.rect.height <= 0.0 {
                    stats.zero_sized += 1;
                }
                stats.max_bottom = stats.max_bottom.max(node.rect.y + node.rect.height);
                if node.tag_name.as_deref() == Some("body") {
                    stats.body =
                        Some((node.rect.x, node.rect.y, node.rect.width, node.rect.height));
                }
                if matches!(node.tag_name.as_deref(), Some("h1" | "h2" | "h3")) {
                    stats.headings.push((
                        node.tag_name.clone().unwrap(),
                        node.rect.x,
                        node.rect.y,
                        node.rect.width,
                        node.rect.height,
                    ));
                }
                for child in &node.children {
                    walk(child, stats);
                }
            }
            let mut stats = Stats {
                nodes: 0,
                text_chars: 0,
                links: 0,
                images: 0,
                zero_sized: 0,
                max_bottom: 0.0,
                body: None,
                headings: Vec::new(),
            };
            walk(&root, &mut stats);
            let mut commands = Vec::new();
            crate::toy_engine::paint::paint_box(&root, &mut commands);
            println!(
                "CROSS_EXAM url={url} body={:?} nodes={} text_chars={} links={} images={} zero_sized={} max_bottom={} headings={:?} paint_commands={}",
                stats.body,
                stats.nodes,
                stats.text_chars,
                stats.links,
                stats.images,
                stats.zero_sized,
                stats.max_bottom,
                stats.headings,
                commands.len(),
            );
        }
    }

    #[tokio::test]
    #[ignore = "live network SVG diagnostic"]
    async fn render_best_site_svg_diagnostic() {
        let json = run_toy_engine(
            "https://thebestmotherfucking.website/".into(),
            Some(1280.0),
            Some(720.0),
            Some(true),
        )
        .await
        .unwrap();
        let svg = crate::toy_engine::paint_layout_json(&json).unwrap();
        let path = std::env::temp_dir().join("aether-thebestmotherfucking-website.svg");
        std::fs::write(&path, svg).unwrap();
        println!("AETHER_SVG={}", path.display());
    }
}
