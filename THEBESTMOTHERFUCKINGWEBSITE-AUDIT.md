# thebestmotherfucking.website — browser/Aether audit

Audit date: 2026-07-03. The live HTML, both linked stylesheets, image resources, and Chromium computed geometry were inspected at a 1280×720 viewport. The live site was fetched directly for Aether's ignored cross-engine diagnostic; no website source files are retained in the repository.

## Chromium reference

- Body content width: 800px.
- Body content x: 232.5px with Chromium's 1265px layout viewport after scrollbar allocation.
- Body rendered height: approximately 3573.7px.
- Body: 16px Open Sans/Arial, unitless 1.4 line-height (22.4px at body text).
- `h1`: 32px font, 44.8px line box, first y approximately 69.44px.
- `h2`: 24px font, 33.6px line box, first y approximately 161.97px.
- Dark color-scheme baseline: black page, `#d9d9d9` body text.
- The picture/text section uses adjacent 40% and 55% left floats plus a generated clearfix.

## Aether before this fix

- Body height: approximately 2900.8px.
- Every `h1` and `h2` inherited the body's fixed 22.4px line-height.
- `prefers-color-scheme: dark` was always false.
- Adjacent same-side floats overlapped and their parent could collapse.
- CSS-height-only SVG icons received the 200×150 fallback geometry.
- Remote SVG image resources were discarded.

## Fixes

- Unitless `line-height` remains an inherited multiplier and resolves against each descendant's font size.
- Browser-like UA margins for headings, paragraphs, lists, and blockquotes.
- The frontend passes its live dark/light preference into CSS media-query evaluation.
- Same-side floats accumulate horizontally, wrap when needed, and preserve the tallest active float band.
- Float parents contain the remaining band as a safe approximation for generated clearfix boxes.
- Images with CSS/HTML height but no width use a square inline fallback, fixing the site's technology logos.
- Passive SVG images are embedded after a conservative sanitizer rejects scripts, event handlers, external references, foreign objects, active style content, and DTD subsets.
- Grid is now correctly advertised by `@supports` because the Phase 3 grid pass exists.
- The site is permanently included in the ignored live cross-engine diagnostic, with a second ignored test able to produce a temporary SVG artifact.

## Aether after this fix

- Body content width: 800px.
- Body content x: 240px in Aether's full 1280px viewport (the 7.5px difference from Chromium is scrollbar allocation).
- Body height: approximately 3490.3px.
- `h1`: first y 69.44px, line box 44.8px.
- `h2`: first y 162.0px, line box 33.6px.
- All five document images are embedded: four sanitized SVG resources and one JPEG.
- Generated SVG contains the black theme fill and correct 32px/24px heading text.

The first-page geometry now tracks Chromium closely. Later vertical positions differ modestly because Aether uses approximate font advances and does not perform browser-grade shaping/hyphenation.

## Honest remaining differences

- `::before`/`::after` generated content is not constructed. The colored sample squares and decorative blockquote quote/author prefix are therefore absent; float containment substitutes only for the clearfix geometry.
- The contrast and inverted-mode controls depend on external JavaScript, checkbox state, and dynamic class changes. Native SVG output is currently static, so those controls render but do not toggle state.
- Open Sans webfonts are not decoded; Aether uses its built-in proportional metrics and the SVG viewer's available sans-serif font.
- CSS hyphenation, full intrinsic SVG aspect-ratio extraction, visited-link state, and exact browser glyph shaping remain unsupported.

## Verification

- Deterministic regression covers the site's body width/position, dark media query, text color, and heading geometry.
- Additional regressions cover unitless line-height inheritance, CSS-height-only images, adjacent float placement/containment, and passive-vs-active SVG handling.
- The complete ordinary suite and strict Clippy gate are required before handoff.
