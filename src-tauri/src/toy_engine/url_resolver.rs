//! URL resolution — rebasing `href`/`src` attributes and CSS `url(...)` targets
//! against a document or stylesheet base URL.

use crate::toy_engine::html::{Node, NodeType};

/// Rewrite `url(...)` targets in a stylesheet to absolute URLs resolved against
/// `stylesheet_url`. `data:` and fragment (`#`) references are left untouched.
pub(crate) fn rebase_css_urls(css: &str, stylesheet_url: &str) -> String {
    let Ok(base) = url::Url::parse(stylesheet_url) else {
        return css.to_string();
    };
    let mut out = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(index) = rest.to_ascii_lowercase().find("url(") {
        out.push_str(&rest[..index + 4]);
        rest = &rest[index + 4..];
        let Some(end) = rest.find(')') else {
            out.push_str(rest);
            return out;
        };
        let raw = rest[..end].trim();
        let (quote, value) = if (raw.starts_with('\'') && raw.ends_with('\''))
            || (raw.starts_with('"') && raw.ends_with('"'))
        {
            (raw.chars().next(), &raw[1..raw.len() - 1])
        } else {
            (None, raw)
        };
        if value.starts_with("data:") || value.starts_with('#') {
            out.push_str(raw);
        } else if let Ok(resolved) = base.join(value) {
            if let Some(q) = quote {
                out.push(q);
            }
            out.push_str(resolved.as_str());
            if let Some(q) = quote {
                out.push(q);
            }
        } else {
            out.push_str(raw);
        }
        out.push(')');
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// Rewrite relative `src`/`href` attributes throughout the DOM to absolute URLs
/// resolved against `document_url` (http/https/data schemes only).
pub(crate) fn resolve_resource_urls(node: &mut Node, document_url: &str) {
    let Ok(base) = url::Url::parse(document_url) else {
        return;
    };
    fn walk(node: &mut Node, base: &url::Url) {
        if let NodeType::Element(elem) = &mut node.node_type {
            for attr in ["src", "href"] {
                if let Some(value) = elem.attributes.get_mut(attr) {
                    if let Ok(resolved) = base.join(value) {
                        if matches!(resolved.scheme(), "http" | "https" | "data") {
                            *value = resolved.to_string();
                        }
                    }
                }
            }
        }
        for child in &mut node.children {
            walk(child, base);
        }
    }
    walk(node, &base);
}
