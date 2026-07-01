//! Fallback page — the friendly "requires JavaScript" document shown when the
//! native engine parses a page but finds no visible content (typically an
//! unhydrated SPA shell).

/// Generate a friendly fallback page for JS-only sites.
pub(crate) fn generate_fallback_page(url: &str) -> String {
    let display_url = url
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    format!(
        r#"<html>
<head>
<style>
body {{ background-color: #1a1a2e; color: #e0e0e0; font-family: sans-serif; margin: 0; padding: 0; }}
.container {{ max-width: 600px; margin: 80px auto; text-align: center; padding: 40px; }}
h1 {{ color: #00e5ff; font-size: 28px; margin-bottom: 16px; }}
.url {{ color: #64ffda; font-size: 18px; margin-bottom: 24px; }}
p {{ color: #b0bec5; font-size: 16px; line-height: 1.6; margin-bottom: 12px; }}
.badge {{ display: inline-block; background-color: #0f3460; color: #00e5ff; padding: 8px 20px; margin-top: 20px; font-size: 14px; }}
</style>
</head>
<body>
<div class="container">
<h1>This page requires JavaScript</h1>
<p class="url">{url}</p>
<p>The Aether rendering engine parsed this page but found no visible content.</p>
<p>This typically means the site is a JavaScript Single-Page Application (SPA) that requires a full JS runtime to render.</p>
<p>Switch to Chromium Fallback mode to view this page with full JavaScript support.</p>
<div class="badge">Aether Engine - JS-Free Rendering</div>
</div>
</body>
</html>"#,
        url = display_url
    )
}
