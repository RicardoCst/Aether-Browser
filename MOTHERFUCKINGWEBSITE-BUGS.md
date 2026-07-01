# Motherfucking Website rendering investigation

Investigated against:

- Live page: `https://motherfuckingwebsite.com/`
- Saved fixture: `Tests/Motherfucking WebsiteViaChrome.htm`
- Reported Aether screenshot from 2026-06-30

## Reference behavior

At a 1280px browser viewport, the final paragraph is 1249px wide and two lines tall. Native browser fragment geometry is approximately:

| Fragment | X | Y | Width | Lines |
|---|---:|---:|---:|---:|
| Text before `<strong>` | 8 | 1010.8 | 817.3 | 1 |
| `ones we create ourselves` | 825.3 | 1010.8 | 165.4 | 1 |
| Text after `<strong>` | 990.8 then 8 | 1010.8 then 1028.8 | 256.3 + 543.0 | 2 |

The bold phrase appearing toward the right edge is therefore correct. The corruption was the words wrapping and painting again on the next line.

## Fixed bugs

### 1. Inconsistent heading measurement

**Symptom:** headings wrapped into too many lines, producing excess height and cascading vertical displacement.

**Cause:** inline width estimation always used an assumed 14px character width, while height calculation and SVG painting used inherited sizes such as 18px, 24px, and 32px.

**Fix:** `layout.rs::estimate_inline_width` now derives character width from the styled node's inherited px/pt/percentage font size, using the same `font_size × 0.52` approximation as layout height and SVG painting.

### 2. Painter narrowed every text fragment after layout

**Symptom:** `ourselves` and the end of ordinary text fragments wrapped into the following line and collided with text that layout had already placed there.

**Cause:** layout assigned the exact measured fragment width, but `paint.rs` subtracted 4px before calling `wrap_text`. Fragments that exactly fit during layout no longer fit during paint.

**Fix:** painting now uses the full layout width and no longer adds an unaccounted 2px text inset. Layout and paint share the same width contract.

### 3. Page-specific regression coverage was missing

The saved real page is now compiled into two regression tests:

- `motherfuckingwebsite_semantic_blocks_flow_vertically`
  - requires semantic block boxes to remain in monotonic vertical order;
  - verifies the main `<h1>` is not falsely wrapped.
- `motherfuckingwebsite_inline_fragments_do_not_paint_over_each_other`
  - renders at a 1249px content width;
  - verifies text after `<strong>` uses remaining space on the same line;
  - compares every same-line fragment pair and rejects intersecting x-ranges.

## Expected approximation after the fix

Aether now produces independently positioned word fragments across nested inline elements. Text after `<strong>`, links, and spans uses the remaining line width before wrapping. Fragment geometry still relies on average character widths rather than shaped glyph metrics, so exact Chromium line breaks remain an approximation.

## JavaScript warning

The saved/live page contains legacy Google Analytics bootstrap code. Its unsupported DOM calls can produce a Boa warning such as `TypeError: not a callable function`. Script errors are non-fatal: DOM parsing, layout, painting, and SVG delivery continue. The analytics code does not contribute visible page content.

## Verification checklist

- The `<h1>`, `<h2>`, and `<h3>` elements should no longer acquire extra lines solely from inconsistent metrics.
- `ones we create ourselves` should remain bold word fragments.
- `ourselves` must not reappear over the start of the second line.
- The following `. Websites aren't broken...` text must paint below the first line without collision.
- The blockquote must remain below the final paragraph.
