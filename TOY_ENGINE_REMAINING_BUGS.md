# Toy engine remaining limitations

Status after the 2026-06-28 correctness pass.

## Severity status

Native rendering is deliberately best-effort. Unsupported web features degrade through the toy engine and do not automatically force Chromium. JavaScript errors are collected as warnings and rendering continues with the DOM state available at that point.

## Native subset

The native SVG path now supports:

- HTML5 parsing and recovery through `kuchikiki`/`html5ever`.
- Basic tag, ID, class, exact-attribute, descendant, and child selectors.
- Cascade specificity, source order, inline declarations, and `!important`.
- Screen/all conditional CSS blocks and safe rejection of unsupported selectors/features.
- Basic block/inline layout and a bounded flex subset with direction, wrapping, and gap.
- Dynamic viewport width, percentage widths, basic percentage heights, and bounded document depth/size.
- Backgrounds, solid/dashed/dotted borders, opacity, text colors, bold/italic/underline text, alignment, images, and ordered/unordered markers.
- Unicode-safe approximate wrapping, including breaking oversized words.
- Clickable SVG links routed through Aether tab navigation.
- Inline Boa JavaScript with a strict instruction, loop, recursion, and stack budget.
- Stable mutations across ID changes, parsed `innerHTML`, empty attributes, and delimiter-safe inline-style updates.
- Bounded/status/content-type-aware HTML, CSS, and image fetches.
- Document-relative URL resolution, stylesheet URL rebasing, and bounded image embedding so SVG does not perform uncontrolled image requests.
- Serialized render ownership that remains exclusive until a worker truly exits.

## P3 limitations

- Text uses estimated glyph metrics rather than font shaping, kerning, bidi layout, or installed/web fonts.
- Complex scripts and emoji can therefore have visibly imperfect spacing and line breaks.
- HTML parsing converts the standards-compliant Kuchikiki tree into Aether's intentionally small DOM representation; comments, doctypes, namespaces, and template contents are not retained.
- Media queries are treated as a single desktop/screen target rather than evaluated against the full media-feature grammar.
- `double` borders use an approximate dashed representation.
- Image intrinsic dimensions are not decoded for layout; HTML/CSS dimensions or defaults are used.
- The SVG backend remains a static rendering surface after paint. Supported links are interactive; Chromium is available only when the user manually selects fallback mode.
- Unsupported CSS, layout, and JavaScript features can produce approximate or missing content; Chromium remains a manual user choice.
- A render timeout cannot cancel a Rust worker thread. Native rendering remains exclusively leased until that worker exits; a truly non-terminating layout would require restarting the application.

## Test gaps

- Add browser-level SVG golden/screenshot tests.
- Add fuzz/property tests for HTML-to-Aether-DOM conversion and CSS parser progress.
- Add a local HTTP integration fixture for redirects, size limits, MIME rejection, stylesheet rebasing, and image embedding.
- Add a larger Unicode wrapping corpus.
- Add a real-site degradation corpus to improve best-effort native output.
