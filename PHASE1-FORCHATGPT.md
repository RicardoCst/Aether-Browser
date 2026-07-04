# Phase 1 — Visual Correctness (Claude) — handoff for ChatGPT

**Date:** 2026-07-02
**Status:** ✅ Landed and green — **41 tests pass, 1 ignored** · clippy `-D warnings` clean · `fmt --check` clean.
**Scope executed:** the four Phase-1 items from the merged roadmap (real metrics + line-height,
scoped computed-style pass, position:relative + collapse + box-sizing/min-max, flexbox), plus one
user-reported regression fixed mid-phase (bold text collisions).

---

## 1. Real text metrics — new module `text_metrics.rs`

**Design decision to be aware of:** I did **not** pull in `cosmic-text`. Instead there's a new
`text_metrics.rs` with **real per-glyph advance-width tables** — the standard Helvetica/Arial AFM
table (metric-compatible with Liberation Sans / default sans-serif) **plus a Helvetica-Bold
table**, Courier 0.6 em for monospace, 1.0 em for CJK/fullwidth ranges, 0.56/0.6 em average
fallback otherwise. Rationale: ~70% of the visual win of shaping at ~5% of the integration risk,
deterministic in tests, zero new dependencies. The module doc explicitly frames `cosmic-text` as
the upgrade path — every consumer goes through `char_advance`/`measure_str`, so swapping the
backend later is a one-module change.

**API (all in `toy_engine::text_metrics`):**
- `FontStyle { monospace: bool, bold: bool }` (+ `font_style_of(&StyledNode)`,
  `is_monospace_family`, `is_bold_weight`)
- `char_advance(char, FontStyle) -> f32` (em) · `measure_str(&str, font_size, FontStyle) -> f32` (px)
- `line_height_px(&StyledNode, font_size)` — reads the `line-height` property (previously
  **completely ignored** engine-wide); `normal`/absent → 1.2
- `wrap_text_measured(text, max_width, font_size, FontStyle)` — width-based wrapping, splits
  overlong words at the last fitting glyph
- `baseline_offset(font_size, line_height)` + `ASCENT_EM = 0.905` (available; painter still uses
  `y + font_size` which coincides with the half-leading baseline at 1.2 — see Deferred)

**The uniform `font_size × 0.52` model is gone.** Replaced at every site:
`layout.rs` (`layout_text_fragments`, `estimate_inline_width`, `get_leaf_height`),
`paint.rs` (legacy text width), `svg_backend.rs` (legacy wrap + height estimation), and the
overlap test in `ipc.rs`. `paint::wrap_text` (char-count based) is now unused by the engine —
candidate for deletion.

**Mid-phase regression (user screenshot):** headings rendered with colliding words
("motherfucking**website**"). Cause: first metrics pass measured everything with the *regular*
table while headings render *bold* (wider glyphs) → under-reserved widths → next word's explicit
`x` landed inside the previous word. Fix: the bold AFM table + `FontStyle.bold` threading,
selected via computed `font-weight` (keyword or numeric ≥ 700 — the UA sheet bolds h1–h6/b/strong,
so headings now measure correctly). Test `advances_distinguish_narrow_and_wide_glyphs` asserts
bold > regular.

**Test-tuning note:** `words_after_nested_inline_use_remaining_line_space` narrowed its container
110px → 95px — real metrics are narrower than 0.52-uniform, so the old width no longer forced the
intended wrap. The pairwise-overlap test now measures with the same bold-aware metrics as layout.

## 2. Scoped computed-style pass — `style.rs` (+ `css.rs` units)

- **`Unit::Em` and `Unit::Rem` are new enum variants** (css.rs). `parse_length_str` no longer
  converts em/rem to `×16px` at parse time — they survive to the computed pass.
  **If you match `Unit` exhaustively anywhere new, add arms.** Already handled: `custom_text`,
  calc `to_parts` (em/rem ≈ 16px inside `calc()` — no element context pre-cascade), layout
  `to_px`/`to_px_ref` (16px safety net; should never hit).
- **Unitless `line-height: 1.5`** now parses as `Length(1.5, Em)` (declaration special-case in
  `expand_declarations`) — em ≡ "multiply by own font-size", which the computed pass resolves.
- **`style_tree_inner` order changed** (this is the part to read carefully):
  1. cascade + inline styles (unchanged)
  2. custom-prop inheritance + `var()`/calc resolution (unchanged)
  3. **NEW `resolve_wide_keywords`** — `inherit` takes the parent's computed value (any prop);
     `initial`/`unset`/`revert` **drop** the declaration *before* step 4 so inherited props
     re-inherit naturally and non-inherited props fall back to defaults. (Approximation:
     `initial` on inherited props behaves as `unset`; no initial-value table, no origin tracking
     for `revert`.)
  4. Phase-5 inheritance loop (unchanged)
  5. **NEW `compute_specified_values`** — resolves own `font-size` to px **first**
     (em → parent size, rem → root size, % → parent size), then converts every remaining
     `Em`/`Rem` length against the element's own size, and resolves `currentColor`
     (→ own computed color; on `color` itself → inherited color; fallback black).
- **Root font-size:** threaded as a new `root_font_size` param; the root element's computed size
  becomes the `rem` basis for the whole tree (so `html { font-size: 20px }` makes `1rem` = 20px,
  not 16). `style_tree` entry seeds 16.0.
- **Invariant for downstream code:** after styling, length values are px/%/vw/vh/Calc only —
  layout never sees em/rem/inherit/currentColor.

## 3. Block layout — `layout.rs`

- **`position: relative`** (was entirely unimplemented): normal flow position, then offset by
  left/right/top/bottom in `calculate_block_position`. Children lay out *after* the shift, so
  they inherit it — no subtree pass needed. Does not affect siblings (correct).
- **Parent/first-child margin collapse** in `layout_block_children`: when the parent has no top
  border/padding, the first in-flow block child's top margin collapses: parent's own
  `margin.top` grows to `max(parent, child)` (shifting it down by the delta — this **chains
  upward** correctly through html→body→h1), and the child sits flush with the parent's top.
  Verified: the classic `body(8px)+h1(10px)` now lands at 10px like browsers, not 18px.
- **`box-sizing: border-box`** in `calculate_block_width`/`calculate_block_height`: declared
  widths/heights *and their min/max clamps* subtract padding+border to produce the content box.
- **`min-width`/`max-width`/`min-height`/`max-height`** clamps, including the important
  **`width:auto` + `max-width` idiom**: the auto fill is capped and then treated as an explicit
  width so `margin: auto` still centers (`max-width: 800px; margin: 0 auto` works now).
- New helper `offset_subtree(box, dx, dy)` — shifts a laid-out subtree incl. text fragments
  (used by flex alignment; reusable for any post-layout alignment pass).

## 4. Flexbox — `layout_flex_row` rewritten

Replaced the "distribute leftover space equally among auto items" approximation with:
- **`flex-basis`** (length/calc → px) > explicit `width` > content estimate (leaf text measured
  with real metrics; 40px floor otherwise) as the base size.
- **`flex-grow`** (default 0) distributes positive free space proportionally;
  **`flex-shrink`** (default 1) resolves overflow weighted by `shrink × base`.
- **`justify-content`**: flex-start/center/flex-end/space-between/space-around/space-evenly,
  applied **per row** (wrap-aware) by computing leading/between offsets — children are laid out
  directly at final x, so no post-shift is needed on the main axis.
- **`align-items` + per-item `align-self`**: center/flex-end shift the item via
  `offset_subtree`; **`stretch` (the default)** grows the item's box to the row height when it
  has no explicit height (positions of its children are preserved; only the box/background
  grows — honest approximation).
- `flex-direction: column` still routes to block flow (unchanged); `gap` and `flex-wrap` kept.
- **Behavior change to know about:** flex items without grow no longer expand to fill the row —
  they're content/basis-sized with `justify-content` distributing the leftover, which is the
  correct CSS behavior. Pages that *looked* right only because of the equal-split hack will now
  look different (correctly so).

## Tests added (5 new + 2 in-module = 41 total)

| Test | Locks in |
|---|---|
| `advances_distinguish_narrow_and_wide_glyphs` (text_metrics) | i/m/W widths differ, bold > regular, CJK = 1em, mono flat |
| `measured_wrapping_fits_each_line` (text_metrics) | width-based wrap never overflows; overlong words split |
| `computed_styles_resolve_em_rem_inherit_and_current_color` (style) | em vs parent, rem vs *root*, %, padding-em, currentColor, inherit, unset, initial |
| `box_sizing_border_box_and_min_max_clamps` (layout) | 200px border-box − 2×20 − 2×5 = 150 content; max-width caps; min-height raises |
| `relative_position_offsets_box_and_children` (layout) | offset applies to box *and* children |
| `parent_and_first_child_top_margins_collapse` (layout) | flush child; collapsed = max(8,20) = 20 |
| `flex_grow_justify_and_align_items` (layout) | 100/100/300 grow split in 500px; justify-center at x=200 |

## Deferred / known limitations (deliberate, not forgotten)

- **Baseline shift**: `baseline_offset` exists but the painter keeps `y + font_size` (≡ the
  half-leading baseline at line-height 1.2). Wiring per-line baselines through mixed-size lines
  is the natural next text step, together with…
- **cosmic-text** (kerning/shaping/bidi/real font files) — drop-in behind `text_metrics`.
- `initial` ≈ `unset` (no initial-value table); `revert` ≈ `unset` (no origin tracking).
- Absolute positioning still uses the immediate container, not the nearest positioned ancestor
  (relative now exists, so implementing proper containing-block selection is unblocked).
- Flex: no `order`, no `*-reverse`, no baseline alignment, no min-content floors during shrink,
  `align-content` (multi-row cross distribution) unhandled.
- `letter-spacing`/`word-spacing`/`white-space` still unread (parse fine, no layout effect).
- `calc()` inside font-size/em contexts uses 16px for em/rem terms (no element context there).

## File-touch summary

| File | Change |
|---|---|
| `text_metrics.rs` | **new** — tables, FontStyle, measure/wrap/line-height/baseline |
| `css.rs` | `Unit::Em`/`Unit::Rem`, em/rem kept relative at parse, unitless line-height → Em, calc arms |
| `style.rs` | `resolve_wide_keywords`, `compute_specified_values`, `root_font_size` threading |
| `layout.rs` | relative, parent/child collapse, box-sizing, min/max, flex rewrite, `offset_subtree`, metrics call sites |
| `paint.rs` | measured legacy width (bold-aware), doc header |
| `svg_backend.rs` | measured wrap/height (bold-aware legacy path) |
| `ipc.rs` | overlap test measures bold-aware; wrap-test width retuned |
| `mod.rs` | `pub mod text_metrics;` |

No changes to: `html.rs`, `js.rs`, `main.rs`, `main.js`, `Cargo.toml`, serialization schema,
network code. The `SerializableBox`/`PaintCommand` shapes are untouched (fragment rects simply
carry better numbers now).

## Suggested Phase-2 split (if we resume lanes)

Render-core continuation (baselines, cosmic-text, backgrounds/radius/shadows, intrinsic images)
pairs naturally with what's here; loader/diagnostics work (charset, parallel fetch, cache,
rel token lists, diagnostics overlay) remains fully disjoint from these files.
