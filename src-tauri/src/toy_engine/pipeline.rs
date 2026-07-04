//! Render pipeline — parse HTML → execute JS → build the style tree → lay out →
//! serialize to JSON. Also owns the default user-agent stylesheet, `<style>` /
//! `<link>` extraction, and the JS-only-page visibility check.

use crate::toy_engine::css::parse_css;
use crate::toy_engine::html::{parse_html, Node, NodeType};
use crate::toy_engine::layout::{
    build_layout_tree, resolve_positioned_layout, set_viewport_size, BoxType, Dimensions,
    LayoutBox, Rect,
};
use crate::toy_engine::serialize::SerializableBox;
use crate::toy_engine::style::{materialize_pseudo_elements, style_tree};
use crate::toy_engine::url_resolver::resolve_resource_urls;

pub struct Viewport {
    pub dimensions: Dimensions,
}

pub(crate) struct RenderEnvironment {
    pub(crate) prefers_dark: bool,
    pub(crate) viewport_size: (f32, f32),
}

impl Default for Viewport {
    fn default() -> Self {
        Self::new(800.0)
    }
}

impl Viewport {
    pub fn new(width: f32) -> Self {
        Viewport {
            dimensions: Dimensions {
                content: Rect {
                    x: 0.0,
                    y: 0.0,
                    width: width.clamp(320.0, 3840.0),
                    height: 0.0,
                },
                ..Default::default()
            },
        }
    }
}

/// Default user-agent stylesheet applied to every page.
pub(crate) fn default_ua_css() -> String {
    "
        html, body, div, header, nav, main, section, article, aside, footer,
        h1, h2, h3, h4, h5, h6, p, ul, ol, li, dl, dt, dd,
        figure, figcaption, form, fieldset, legend, details, summary,
        table, thead, tbody, tfoot, tr, td, th, blockquote, pre, address,
        hr, hgroup, data, center, dialog, search, caption { display: block; }
        span, a, b, i, em, strong, small, s, u, sub, sup, mark,
        abbr, code, var, samp, kbd, cite, q, dfn, time, label,
        img, br, wbr, input, select, textarea, button, svg, path { display: inline; }
        script, style, template, link, meta, title, head, noscript, option,
        datalist, colgroup, col, source, picture { display: none; }
        body { margin: 8px; }
        ul, ol { padding-left: 40px; margin-top: 1em; margin-bottom: 1em; }
        li { display: block; }
        blockquote { margin-left: 40px; margin-right: 40px; margin-top: 1em; margin-bottom: 1em; }
        h1 { font-size: 32px; font-weight: bold; margin-top: 0.67em; margin-bottom: 0.67em; }
        h2 { font-size: 24px; font-weight: bold; margin-top: 0.83em; margin-bottom: 0.83em; }
        h3 { font-size: 18px; font-weight: bold; margin-top: 1em; margin-bottom: 1em; }
        h4 { font-size: 16px; font-weight: bold; margin-top: 1.33em; margin-bottom: 1.33em; }
        h5 { font-size: 14px; font-weight: bold; }
        h6 { font-size: 12px; font-weight: bold; }
        b, strong { font-weight: bold; }
        p  { margin-top: 1em; margin-bottom: 1em; }
        center { text-align: center; }
        img { max-width: 800px; }
    "
    .to_string()
}

/// Run the full pipeline: parse HTML → execute JS → style tree → layout tree → JSON.
pub fn render_pipeline(
    html: String,
    ua_css: String,
    base_path: Option<&str>,
    prefetched_css: String,
    document_url: Option<&str>,
) -> String {
    let root_node = parse_html(html);
    render_dom_pipeline(
        root_node,
        ua_css,
        base_path,
        prefetched_css,
        document_url,
        true,
        RenderEnvironment {
            prefers_dark: false,
            viewport_size: (800.0, 600.0),
        },
    )
}

pub(crate) fn render_dom_pipeline(
    mut root_node: Node,
    ua_css: String,
    base_path: Option<&str>,
    prefetched_css: String,
    document_url: Option<&str>,
    execute_javascript: bool,
    environment: RenderEnvironment,
) -> String {
    let (viewport_width, viewport_height) = environment.viewport_size;
    set_viewport_size(viewport_width, viewport_height);
    crate::toy_engine::css::set_media_viewport(viewport_width, viewport_height);
    crate::toy_engine::css::set_media_prefers_dark(environment.prefers_dark);
    if let Some(base) = document_url {
        resolve_resource_urls(&mut root_node, base);
    }

    // Phase JS: Extract and execute <script> tags
    let scripts = if execute_javascript {
        crate::toy_engine::js::extract_scripts(&root_node)
    } else {
        Vec::new()
    };
    if !scripts.is_empty() {
        println!(
            "[AETHER ENGINE] Found {} script(s), executing...",
            scripts.len()
        );
        let snapshot = crate::toy_engine::js::DomSnapshot::from_tree(&root_node);
        let result = crate::toy_engine::js::execute_scripts(scripts, &snapshot);

        // Apply DOM mutations
        if !result.mutations.is_empty() {
            println!(
                "[AETHER ENGINE] Applying {} DOM mutation(s)",
                result.mutations.len()
            );
            crate::toy_engine::js::apply_mutations(&mut root_node, &result.mutations);
        }

        // Warnings are already logged by execute_scripts via eprintln!
    }

    // Extract linked external stylesheets (local files)
    let linked_css = extract_linked_stylesheets(&root_node, base_path);

    // Extract <style> tag contents from the (possibly mutated) DOM
    let page_css = extract_styles(&root_node);

    // Merge: UA defaults < prefetched remote CSS < linked local CSS < inline <style> CSS
    let combined_css = format!(
        "{}\n{}\n{}\n{}",
        ua_css, prefetched_css, linked_css, page_css
    );
    let stylesheet = parse_css(combined_css);
    materialize_pseudo_elements(&mut root_node, &stylesheet);

    let style_root = style_tree(&root_node, &stylesheet);
    let mut layout_root =
        build_layout_tree(&style_root).unwrap_or_else(|| LayoutBox::new(BoxType::AnonymousBlock));
    let viewport = Viewport::new(viewport_width);
    layout_root.layout(viewport.dimensions);
    resolve_positioned_layout(&mut layout_root, viewport_width, viewport_height);

    // Serialize to JSON while borrows are still valid
    let serializable = SerializableBox::from_layout_box(&layout_root);
    serde_json::to_string(&serializable).unwrap_or_else(|e| format!("{{\"error\": \"{}\"}}", e))
}

// ============================================================================
// Style Extraction
// ============================================================================

/// Recursively walk the DOM tree and extract all `<style>` tag contents.
fn extract_styles(node: &Node) -> String {
    let mut css = String::new();

    if let NodeType::Element(ref elem) = node.node_type {
        if elem.tag_name.eq_ignore_ascii_case("style") {
            for child in &node.children {
                if let NodeType::Text(ref text) = child.node_type {
                    css.push_str(text);
                    css.push('\n');
                }
            }
        }
    }

    for child in &node.children {
        css.push_str(&extract_styles(child));
    }

    css
}

/// Walk the DOM for `<link rel="stylesheet" href="...">` elements and load
/// the referenced CSS files from the local filesystem.
fn extract_linked_stylesheets(node: &Node, base_path: Option<&str>) -> String {
    let mut css = String::new();
    collect_linked_stylesheets(node, base_path, &mut css);
    css
}

fn collect_linked_stylesheets(node: &Node, base_path: Option<&str>, css: &mut String) {
    if let NodeType::Element(ref elem) = node.node_type {
        if elem.tag_name.eq_ignore_ascii_case("link") {
            let is_stylesheet = elem
                .attributes
                .get("rel")
                .map(|r| crate::toy_engine::resource_loader::rel_contains(r, "stylesheet"))
                .unwrap_or(false);
            if is_stylesheet {
                if let Some(href) = elem.attributes.get("href") {
                    if let Some(content) = load_stylesheet_file(href, base_path) {
                        println!("[AETHER ENGINE] Loaded external stylesheet: {}", href);
                        css.push_str(&content);
                        css.push('\n');
                    }
                }
            }
        }
    }

    for child in &node.children {
        collect_linked_stylesheets(child, base_path, css);
    }
}

/// Attempt to load a stylesheet file from the local filesystem.
/// Supports relative paths (resolved against base_path) and absolute paths.
fn load_stylesheet_file(href: &str, base_path: Option<&str>) -> Option<String> {
    // Remote URLs are handled by the async pre-fetch in run_toy_engine
    if href.starts_with("http://") || href.starts_with("https://") {
        return None;
    }

    // Server-relative paths (e.g. /_netlify/...) are meaningless without a local base
    if href.starts_with('/') && base_path.is_none() {
        return None;
    }

    // Build the full path
    let path = if href.starts_with("./") || href.starts_with("../") || !href.contains("://") {
        // Relative path — resolve against base_path
        if let Some(base) = base_path {
            let base_dir = std::path::Path::new(base)
                .parent()
                .unwrap_or(std::path::Path::new("."));
            base_dir.join(href).to_string_lossy().to_string()
        } else {
            href.to_string()
        }
    } else {
        href.to_string()
    };

    match std::fs::read_to_string(&path) {
        Ok(content) => Some(content),
        Err(e) => {
            println!(
                "[AETHER ENGINE] Could not load stylesheet '{}': {}",
                path, e
            );
            None
        }
    }
}

/// Check if a DOM tree has any visible content (text or images).
pub(crate) fn has_visible_content(node: &Node) -> bool {
    match &node.node_type {
        NodeType::Text(t) => !t.trim().is_empty(),
        NodeType::Element(e) => {
            let tag = e.tag_name.to_lowercase();
            // Skip non-visual elements
            if matches!(
                tag.as_str(),
                "script" | "style" | "noscript" | "meta" | "link" | "head" | "title"
            ) {
                return false;
            }
            if tag == "img" {
                return true;
            }
            node.children.iter().any(has_visible_content)
        }
    }
}
