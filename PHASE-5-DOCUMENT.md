# Aether Toy Engine — Phase 5 Implementation Plan

Phase 5 closes the remaining reference-site differences through four ordered workstreams: parsed SVG assets, generated pseudo-elements, stateful native interaction, and browser-grade text/link state. Security and bounded execution remain non-negotiable.

## Implementation status (2026-07-03)

Implementation intentionally stopped after the generated-content checkpoint at the user's request.

- Completed: SVG input is parsed by `usvg`, bounded to 4096 pixels per edge and 16 million pixels, and rasterized by `resvg`. DTD/entity input fails closed, external or active nodes cannot survive into output, intrinsic raster dimensions feed the existing image-sizing path, and original SVG XML is never emitted.
- Completed: terminal `::before`/`::after` and legacy `:before`/`:after` selectors cascade separately. Quoted strings, empty strings, `attr(...)`, `open-quote`, and `close-quote` materialize as synthetic boxes processed by the existing display, float, clear, layout, serialization, and paint paths.
- Verified: 62 ordinary tests pass; two live-network diagnostics remain ignored.
- Deferred: retained render sessions, event dispatch, external scripts, webfonts, shaping, hyphenation, and visited-link state. No partial session or text-engine work was left behind.

The SVG implementation currently rasterizes at the validated intrinsic size before layout rather than caching a second raster at the final CSS box size. This preserves the security boundary and intrinsic ratio, but final-size/device-scale raster caching remains a future quality improvement.

## 1. Parsed, non-executable SVG assets

### Current limitation

The current sanitizer searches raw SVG text for forbidden substrings. It safely rejects known active constructs, but it is neither namespace-aware nor a complete XML security model. It can reject harmless documents, cannot reliably normalize every encoding or reference form, and does not expose intrinsic width, height, viewBox, aspect ratio, or `preserveAspectRatio` to layout. Accepted original XML is embedded as a nested SVG image, leaving final interpretation to the SVG viewer.

### Target architecture

Introduce an explicit image resource model:

```rust
enum ImageAsset {
    Raster {
        mime: String,
        bytes: Vec<u8>,
        intrinsic_width: u32,
        intrinsic_height: u32,
    },
    Svg {
        source: Vec<u8>,
        intrinsic_width: f32,
        intrinsic_height: f32,
        view_box: [f32; 4],
        preserve_aspect_ratio: PreserveAspectRatio,
    },
}
```

The loader returns `ImageAsset` plus an opaque asset identifier instead of immediately replacing every `src` with a data URI. Raster metadata continues through the existing image decoder. SVG metadata comes from `usvg` parsing.

### Parsing and security rules

- Add `usvg`, `resvg`, and their minimal required dependencies with default resource-loading features disabled.
- Parse SVG from the already bounded two-megabyte buffer.
- Do not configure filesystem, HTTP, system-font, or nested remote-image loaders.
- Reject documents that fail parsing, have invalid/non-finite geometry, exceed 4096 units on either resolved intrinsic axis, or exceed 16 million output pixels.
- Reject unsupported external resources rather than resolving them.
- Keep the existing ten-image document budget and bounded process cache.
- Store validated source only for later `usvg` parsing/rasterization; never emit the original XML into output.
- Fail closed by replacing the resource with an empty image and a concise diagnostic.

### Intrinsic sizing and rasterization

- Attach asset IDs and intrinsic metadata to image DOM nodes before layout.
- Replace synthetic width/height attributes with explicit intrinsic dimensions in the serialized image record.
- Apply the browser sizing order: CSS width/height, HTML attributes, intrinsic dimensions/ratio, then the existing fallback.
- If only one used dimension exists, derive the other from the SVG viewBox ratio.
- Apply `preserveAspectRatio` when fitting the asset into its final CSS content box.
- Rasterize through `resvg` only after layout determines the final paint box.
- Use two device pixels per CSS pixel by default, clamped to 4096×4096 and 16 million pixels.
- Encode the resulting PNG as the `DrawImage` data URI. No SVG XML reaches the frontend.
- Cache raster output by `(asset_id, target_width, target_height, preserve_aspect_ratio)`.

### SVG tests

- Passive path/polygon logos and the four reference-site SVGs.
- Explicit pixel, point, percentage, and unitless width/height.
- ViewBox-only documents and one-dimension-only documents.
- `meet`, `slice`, and `none` aspect-ratio behavior.
- Malformed XML, namespace tricks, scripts, event attributes, DTD/entity payloads, foreign objects, external images/fonts, CSS imports, recursive references, and data-URL nesting.
- Negative, zero, non-finite, enormous, and filter-amplified dimensions.
- Cache reuse and document/image budget enforcement.

Acceptance requires correct reference-site icon ratios, no original SVG markup in generated output, and no external requests initiated by painting.

## 2. Generated `::before` and `::after` content

### Current limitation

Unsupported pseudo-elements deliberately make their selector match nothing. This prevents accidental broadening, but also removes decorative content and clearfix boxes. Phase 4's float containment approximates only the clearfix geometry.

### Selector and cascade model

- Add `PseudoElement::{Before, After}` to selectors.
- Accept a pseudo-element only as the final selector component; any combinator or selector component after it makes the selector unsupported.
- Continue supporting both legacy `:before`/`:after` and standards-style `::before`/`::after`.
- Match the ordinary selector against the originating element and cascade pseudo declarations into separate before/after property maps.
- Do not mix pseudo declarations into the originating element's normal computed properties.

### Generated layout boxes

- Add owned generated boxes so pseudo content does not borrow a synthetic DOM node.
- Support `content` values: quoted strings, `""`, `none`, `normal`, `open-quote`, `close-quote`, and one `attr(name)` substitution.
- Insert `::before` before real children and `::after` after them.
- Apply inherited text properties plus pseudo display, dimensions, box model, position, float, clear, background, borders, and color.
- Empty generated blocks must still participate in `clear` so the site's clearfix works.
- Once clearfix coverage passes, remove unconditional parent float containment and restore normal CSS float-height behavior.

### Generated-content tests

- Colored `span::before` squares with inline-block dimensions and margins.
- Blockquote opening quote and author prefix.
- Empty block `::after { clear:both }` containing adjacent floats.
- Cascade specificity, inheritance, `content:none`, invalid pseudo placement, and unsupported pseudo-elements matching nothing.

## 3. Stateful controls and bounded external JavaScript

### Current limitation

`render_page_to_svg` creates a static document and discards its DOM/Boa state. External scripts are not executed as an interactive document, `addEventListener` is a no-op, and generated SVG text has no stable DOM-node identity. Consequently, checkbox-driven contrast and inverted modes cannot update classes, colors, or labels.

### Public commands

Keep the existing stateless command unchanged. Add:

```text
start_native_render_session(url, viewportWidth, viewportHeight, prefersDark, tabId)
  -> { sessionId, svg }

dispatch_native_event(sessionId, nodeId, eventType, state)
  -> { svg }

close_native_render_session(sessionId)
  -> ()
```

The frontend switches native tabs to the session command atomically. Stateless tests and compatibility callers continue using `render_page_to_svg`.

### Session model and limits

- Retain the parsed DOM, computed resource store, Boa context, listener registry, form state, visited set, and bounded local storage in a `RenderSession`.
- Key sessions by cryptographically random IDs and associate them with the supplied tab ID.
- Allow one active session per tab, at most eight sessions globally, and evict least-recently-used inactive sessions.
- Apply the existing render lease per session mutation.
- Expire inactive sessions after 15 minutes and close them on navigation or tab closure.
- Preserve the existing JavaScript instruction, loop, recursion, stack, resource, and render-time limits.

### External scripts and DOM surface

- Fetch at most five same-origin scripts, 512KiB each, in document order.
- Reject unsupported schemes, redirects to another origin, failed MIME checks, and scripts exceeding the aggregate budget.
- Add `querySelector` for the supported selector subset.
- Implement `classList.add/remove/toggle/contains`, checkbox `checked`, label-for activation, `textContent`, and existing style/attribute mutation APIs.
- Implement `click` and `change` listener registration and dispatch.
- Implement session-scoped `localStorage` with a 64KiB quota.
- Implement bounded `requestAnimationFrame`: coalesce callbacks and permit at most one animation mutation batch per rendered frame, with a hard callback budget.

### Frontend event bridge

- Serialize stable node IDs onto interactive SVG groups or text elements.
- Intercept clicks on labels, checkboxes, links, and other annotated controls.
- Perform default label activation, then dispatch `click`/`change` with the new checked state.
- Replace the mounted SVG only when the returned session ID and render generation still match the active tab.
- Preserve selection and normal link navigation behavior.

Acceptance requires both reference-site controls to update the root class, colors, checkbox state, label text, and session storage without Chromium fallback.

## 4. Webfonts, shaping, hyphenation, and visited links

### Font resource pipeline

- Parse `@font-face` family, style, weight, stretch, display, and ordered `src` entries.
- Fetch only authorized HTTP(S) font resources under explicit count and byte budgets.
- Decode WOFF and WOFF2 to validated OpenType data before registration.
- Maintain a per-session font database; do not install fonts globally.
- Follow source order and fall back cleanly when decoding or validation fails.

### Shaping and selectable output

- Replace the AFM-like advance tables with `cosmic-text` as the authoritative shaper and measurement source.
- Produce shaped runs containing font ID, direction, glyph advances, offsets, and source-text cluster boundaries.
- Use the same shaped runs for wrapping, box geometry, painting, and SVG positioning.
- Preserve line-level selectable text. Emit source text with cluster-aligned `tspan` positioning and embed only the authorized fonts needed by the page.
- Retain a deterministic built-in fallback when no webfont supports a character.
- Support Unicode bidi, ligatures, grapheme clusters, combining marks, and fallback runs before removing the old metric implementation.

### Hyphenation

- Implement `hyphens:none`, `manual`, and `auto`.
- Preserve authored soft hyphens for `manual`.
- Select bounded language dictionaries from the element/document `lang` value for `auto`.
- Add discretionary hyphens only during line breaking; copied text must remain the original source text.
- Fall back to no automatic hyphenation when a language dictionary is unavailable.

### Visited state

- Maintain an in-memory set of normalized successfully navigated HTTP(S) URLs per session.
- Resolve links before comparison and ignore fragments for visited matching.
- Permit `:visited` to change only privacy-safe color properties: `color`, `background-color`, `border-color`, `outline-color`, `text-decoration-color`, and SVG fill/stroke colors.
- Never expose visited matching through JavaScript, serialization, geometry, generated content, or timing-visible resource behavior.
- Do not persist visited state to disk in Phase 5.

## Integration order

Implement and stabilize each checkpoint before starting the next:

1. `ImageAsset` model, parsed SVG metadata, and post-layout rasterization.
2. Pseudo-element selector/cascade support and synthetic layout boxes.
3. Stateful session commands, event bridge, then bounded external scripts.
4. Font loading and shaping, followed by hyphenation and visited state.
5. Differential reference-site verification at desktop, 1080px, and 500px widths.

No later checkpoint may introduce a second measurement path: layout and paint must share the same image metadata and shaped text runs.

## Test and acceptance gate

- Add deterministic fixtures for every workstream and hostile SVG/script cases.
- Compare Chromium and Aether geometry and screenshots at all three target widths.
- Require reference-site total height within 2%, heading baselines within 1px, correct image ratios, generated decorations, working controls, and privacy-safe visited colors.
- Require zero pairwise text overlap and intact double-click/select/copy behavior.
- Preserve Motherfucking Website semantic-flow, overlap, lease, security-budget, and selectable-fragment canaries.
- Run ordinary tests, ignored live diagnostics, strict Clippy, Rust formatting, and frontend syntax checks with an isolated Cargo target directory.

Phase 5 is complete only when these acceptance gates pass without Chromium fallback.
