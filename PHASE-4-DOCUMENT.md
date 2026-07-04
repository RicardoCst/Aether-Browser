# Aether Toy Engine — Phase 4 Handoff

Phase 4 hardened Aether against a real styled document rather than another synthetic fixture. The target was [thebestmotherfucking.website](https://thebestmotherfucking.website/), cross-examined at a 1280×720 viewport in Chromium and through Aether's live native pipeline.

## Outcome

The native rendering moved from approximately 2901px of body height to approximately 3490px, compared with Chromium's approximately 3574px. The first-page geometry now follows Chromium closely:

| Measurement | Chromium | Aether before | Aether after |
|---|---:|---:|---:|
| Body content width | 800px | 800px | 800px |
| Body content x | 232.5px | 240px | 240px |
| Body height | 3573.7px | 2900.8px | 3490.3px |
| First `h1` y | 69.44px | 58px | 69.44px |
| `h1` line box | 44.8px | 22.4px | 44.8px |
| First `h2` y | 161.97px | 106.8px | 162px |
| `h2` line box | 33.6px | 22.4px | 33.6px |

The remaining 7.5px horizontal difference is expected because Chromium's measured layout viewport excludes its scrollbar while Aether uses the complete supplied 1280px width.

## Completed changes

### CSS and typography

- Unitless `line-height` is retained as an inherited multiplier and resolved against each descendant's font size. It is no longer converted into the parent's fixed pixel length.
- Browser-like UA margins now cover headings, paragraphs, lists, and blockquotes.
- Numeric font weight 600 uses the available bold metric table, providing a closer approximation for semibold text.
- `@supports(display:grid)` now succeeds because Phase 3 provides a dedicated Grid layout pass.

### Media environment

- The frontend reads `prefers-color-scheme` and passes `prefersDark` through both native-render commands.
- The render environment carries viewport size and color preference together into CSS parsing.
- `@media (prefers-color-scheme:dark)` and `light` now select the matching rules instead of hard-coding a light surface.
- The reference site therefore receives its black page background and `#d9d9d9` body color in a dark host environment.

### Floats and replaced elements

- Adjacent same-side floats accumulate horizontally instead of painting at the same origin.
- Float bands wrap when their combined width exceeds the containing block.
- The widest active band and tallest bottom edge remain available to following content.
- Parents contain their remaining float band as a safe approximation for clearfix pseudo-elements until generated content exists.
- Images with CSS or HTML height but no usable width use that height as a square inline fallback. This fixes icon-sized SVGs without reintroducing the old 200×150 box.
- Raster images continue using decoded intrinsic dimensions and author-provided dimensions retain priority.

### Current sanitized SVG support

SVG input remains subject to the existing two-megabyte per-image and ten-image document budgets. A simple external doctype is removed before validation. The lexical sanitizer then rejects:

- scripts, iframes, objects, embeds, and foreign objects;
- inline event-handler attributes;
- active `<style>` content and CSS imports;
- JavaScript and HTML data URLs;
- remote or protocol-relative `href` references;
- external `url(http...)` references;
- entities, remaining doctypes, and internal DTD subsets.

Accepted SVG bytes are base64-embedded and never left as remote output URLs. The reference site's four SVG images and one JPEG are now embedded successfully.

This sanitizer is deliberately conservative. It is not an XML-aware security boundary and Phase 5 must replace it with parsed, non-executable image handling.

## Diagnostics and regression coverage

- `thebestmotherfucking.website` is included in the ignored live cross-engine diagnostic.
- A second ignored diagnostic renders the live page to a temporary SVG for structural inspection.
- A deterministic core fixture verifies body width and position, dark media selection, body color, and `h1`/`h2` geometry.
- Focused tests cover unitless line-height inheritance, CSS-height-only images, adjacent float placement and containment, media color scheme selection, and passive-versus-active SVG handling.
- The generated diagnostic SVG contains four sanitized SVG images, one JPEG, black theme fills, and 32px/24px heading text.

## Verification status

Verification completed with an isolated Cargo target directory:

- 59 ordinary tests passed.
- Two live-network diagnostics are ignored by default.
- Clippy passes for all targets with warnings denied.
- Rust formatting passes.
- `node --check src/main.js` passes.
- Motherfucking Website overlap, semantic flow, and selectable-text canaries remain green.

## Honest remaining differences

- `::before` and `::after` boxes are not constructed. Colored sample squares, decorative blockquote quotes, author prefixes, and other generated content are absent. Float containment currently substitutes only for clearfix geometry.
- Contrast and inverted-mode controls rely on external JavaScript, checkbox state, event listeners, local storage, and dynamic root classes. Native SVG output is stateless, so the controls cannot toggle the document.
- Open Sans webfonts are not fetched or decoded. Layout uses built-in proportional metrics and the SVG viewer's available sans-serif font.
- CSS hyphenation, complete Unicode bidi/shaping, ligatures, grapheme clusters, and exact browser glyph positioning are unsupported.
- SVG intrinsic width, height, viewBox ratio, and `preserveAspectRatio` are not propagated through the resource model. Height-only SVGs use the square fallback.
- Visited-link state is not tracked and `:visited` never matches.

These items define Phase 5. The detailed implementation sequence and acceptance criteria live in `PHASE-5-DOCUMENT.md`.
