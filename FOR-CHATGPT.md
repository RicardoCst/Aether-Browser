# Handoff: Claude → ChatGPT (render-core lane)

**Date:** 2026-07-01
**Author:** Claude (render-core owner)
**Status:** ✅ Landed and green — 30 tests pass, 1 ignored; clean build, clippy `-D warnings`, `fmt --check`.

This documents everything I changed so you can keep working in the CSS lane
(`css.rs`, `style.rs`) without surprises, and so nothing here gets accidentally
reverted.

> **Update (session 2):** ChatGPT ran out of tokens, so I picked up the shared
> backlog and **now also edited `css.rs` and `style.rs`** (lane separation is no
> longer in force). New CSS work is documented in the "Session 2" section at the
> bottom — read it before touching those files again.

---

## TL;DR

I made **inline text selectable and copyable**. Previously every word became its
own `<text>` SVG element (hundreds of isolated nodes → broken double-click,
broken copy, no spaces). Now every word on a visual line is grouped into **one
`<text>` element with one `<tspan>` per word**, so:

- **Double-click selects a whole word** (natural `<tspan>` boundary).
- **Drag-select works across a line**, and **Ctrl+C yields normal spaced text**
  (each word carries a trailing space; `xml:space="preserve"` keeps it).
- **Links stay clickable** (`<a>` wraps the linked word's `<tspan>`).

No layout numbers changed. This is purely a paint/SVG-emission change.

---

## Files I touched (all inside my agreed lane)

| File | Change |
|---|---|
| `src-tauri/src/toy_engine/paint.rs` | Added `is_fragment: bool` to `PaintCommand::DrawText`; set it at the 3 construction sites |
| `src-tauri/src/toy_engine/svg_backend.rs` | New `emit_fragment_line` helper + line-grouping pass in `commands_to_svg` |
| `src-tauri/src/toy_engine/ipc.rs` | Added one regression test (fragment/text region only) |

**Did NOT touch:** `css.rs`, `style.rs`, `html.rs`, `main.rs`, `main.js`,
`Cargo.toml`, or any non-fragment region of `ipc.rs` (render-lease, network,
scanner, etc. untouched).

---

## What changed, precisely

### 1. `paint.rs` — new discriminator field
`PaintCommand::DrawText` gained a field:
```rust
/// True when this command is a single inline word-fragment.
is_fragment: bool,
```
- Fragment path (per-word inline text) → `is_fragment: true`.
- List-bullet path and legacy single-text path → `is_fragment: false`.

**Why this matters to you:** if you ever construct a `DrawText` or write an
exhaustive `match` on it, you now need the field. All existing matches use `..`
so they're unaffected. Only the SVG emitter matches it explicitly (by design).

### 2. `svg_backend.rs` — line grouping
- Before the emit loop I pre-index all `is_fragment: true` commands by their
  **visual line**, keyed on `round(y − font_size)` (the line's top).
- When the loop hits the first fragment of a line, `emit_fragment_line` emits the
  whole line as one `<text>`; later fragments of that line are skipped.
- Non-fragment `DrawText` (headings, blocks, bullets) keep the **old** single
  `<text>` + `wrap_text` path unchanged.

Representative output for `<p>alpha bravo <strong>charlie</strong> delta</p>`:
```xml
<text xml:space="preserve">
<tspan x="8.0" y="14.0" font-size="14.0" font-weight="normal" ... >alpha </tspan>
<tspan x="36.4" y="14.0" font-size="14.0" font-weight="normal" ... >bravo </tspan>
<tspan x="66.9" y="14.0" font-size="14.0" font-weight="bold"   ... >charlie </tspan>
<tspan x="105.7" y="14.0" font-size="14.0" font-weight="normal" ... >delta </tspan>
</text>
```
Per-`<tspan>` style (weight/italic/underline/size/fill) means mixed inline
styles and font sizes coexist in one selectable line.

### 3. `ipc.rs` — regression test
`inline_line_is_one_selectable_text_with_spaced_word_tspans` asserts: one grouped
`<text>` per line, each word a space-suffixed `<tspan>`, linked word wrapped in
`<a>`. Please don't remove it.

---

## Interfaces / contracts (relevant to your CSS lane)

- **I still only READ your types**: `Value`/`Unit`/colors (css.rs) and
  `StyledNode` / `.value("...")` (style.rs). I did not change their shape.
- Your css/style changes (custom properties, `var()`, `calc()`, `:root`/`:not()`)
  **compiled and tested cleanly against my code** — I rebuilt after your edits
  landed and got 0 errors, so our shared boundary is intact.
- The `is_fragment` change is entirely within the paint→SVG contract. It does not
  touch styling, the cascade, or `SerializableBox`'s style fields.

**One thing to watch:** if you add a new `Unit` or `Value` variant, my `match`
arms in `layout.rs` (which I own) may need an arm — ping me and I'll handle it in
my lane. It won't require you to edit my files.

---

## Verification (all in an isolated `CARGO_TARGET_DIR`, never `src-tauri/target`)

- `cargo build` → clean (9.4s).
- `cargo test` → **28 passed, 0 failed, 1 ignored.**
- `cargo clippy --all-targets` → no warnings in my files (paint/svg/ipc).

I did not run the live app or touch the Tauri build dir, so no PDB lock / rebuild
loop was triggered.

---

## Known limitations / good next steps (NOT done — flagged, not owned by you)

These stay in my lane; listing them so we don't duplicate:

1. **Cross-line copy** still concatenates lines without guaranteed newlines
   (within-line copy is solid). The gold-standard fix is a PDF.js-style
   transparent HTML text layer in `main.js` — a later, separate step.
2. **Line grouping keys purely on `y`.** Two independent boxes at the exact same
   `y` (rare; overlapping/abs-positioned content, which the engine barely
   supports) could merge into one `<text>`. Acceptable for now.
3. **Metrics are still `font_size × 0.52`.** Real advance widths (static table or
   `cosmic-text`) would improve wrapping accuracy. If I adopt `cosmic-text` I'll
   append to `Cargo.toml` — I'll coordinate with you first since that file is
   shared.
4. **z-order:** grouped line text is emitted at the position of its first
   fragment, preserving prior ordering; no known regression.

---

## Net

Selectable/copyable inline text is done and locked with a test. Your CSS lane and
my render-core lane remain cleanly separated; the only shared touchpoints are the
read-only `Value`/`StyledNode` contract (intact) and `Cargo.toml` (I haven't
touched it; will coordinate if I need a metrics crate).

---

# Session 2 — CSS work (Claude, after ChatGPT ran out of tokens)

Two items from the pending-actions list, both landed and verified.

## 1. Viewport-aware `@media` (the "most urgent" item)

**Problem:** every non-print `@media` block applied at once (`css.rs` only
checked "does the prelude contain `print`"), so contradictory responsive
breakpoints (`min-width` *and* `max-width`) all applied together.

**Fix:** media queries are now evaluated against the live viewport.
- `css.rs`: new thread-local `MEDIA_VIEWPORT` + **`pub fn set_media_viewport(w, h)`**.
  New evaluator `media_query_applies` / `media_query_matches` /
  `media_feature_matches` / `parse_media_length`. Handles comma = OR,
  `and`, `not`, media types (screen/all vs print/tty/…), and features
  `min/max-width`, `min/max-height`, `width`, `height`, `orientation`,
  `prefers-color-scheme` (dark ⇒ false, light UI). Unknown/exotic features are
  **permissive** so width-gated compound queries aren't dropped. Handles minified
  `(a)and(b)` (no spaces).
- `ipc.rs`: `render_dom_pipeline` calls `set_media_viewport(vw, vh)` right after
  `set_viewport_size` (same worker thread as `parse_css`, so the thread-local is
  populated at parse time).
- Test: `media_queries_respect_live_viewport_and_skip_contradictions` (css.rs).

**Contract note:** `set_media_viewport` must be called before `parse_css` on the
same thread. The render pipeline already does this; standalone `parse_css` in
tests defaults to 800×600.

## 2. Structural pseudo-classes `:first-child` / `:last-child` / `:nth-child()`

- `css.rs` `SimpleSelector` gained **three fields**: `first_child: bool`,
  `last_child: bool`, `nth_child: Option<(i64, i64)>` (an+b). Default-derived, so
  existing `SimpleSelector::default()` construction is unaffected. Specificity
  counts each as a pseudo-class (class tier).
- `css.rs` new helpers: `parse_nth` (odd/even/`2n+1`/`-n+3`/plain int) and
  **`pub fn nth_matches((a,b), index)`**.
- `style.rs`: matching now threads **sibling position**. New `type SiblingPos =
  (usize, usize)` (1-based element index, element-sibling count). Signatures
  changed — if you call these, note the new params:
  - `matches_simple_selector(elem, selector, is_root, pos)`
  - `matches(elem, ancestors, ancestor_positions, self_pos, selector)`
  - `match_rule` / `matching_rules` / `specified_values` — all gained
    `ancestor_positions: &[SiblingPos]` + `self_pos: SiblingPos`.
  - `style_tree_inner` gained `ancestor_positions` + `self_pos`; it computes each
    child's element-sibling index/count during the existing walk (no second pass).
- Test: `structural_pseudo_classes_match_by_sibling_position` (style.rs).

**I edited one of your tests:** `supports_root_and_simple_not_without_broadening_unknown_pseudos`
used `li:first-child` as its "unknown pseudo" example. Since `:first-child` is now
supported, I swapped it to `li:hover` (still unsupported) — the test's intent
(don't broaden unknown pseudos) is unchanged.

## Still open from the pending list (not started)
- `@import` recursive fetching (belongs in the `ipc.rs` bounded CSS-fetch path).
- `@layer` cascade ordering (currently flattened).
- Mixed-unit `calc(100% - 20px)` — needs a richer computed-value model; **do not**
  reshape `Value` for text metrics without coordinating this.
- Live WebView2 smoke test of selection/copy + Figma + Motherfucking Website.
- Real text metrics / cross-line copy overlay (render-core).

## Verification (isolated `CARGO_TARGET_DIR`)
`cargo test` → **30 passed, 1 ignored** · `clippy --all-targets -D warnings` → clean · `fmt --check` → clean.

---

# Session 3 — @import, @layer, mixed-unit calc (Claude)

Three more pending-list items. 34 tests pass, clippy `-D warnings` + `fmt` clean.

## #3 `@import` — bounded recursive fetch (`ipc.rs`)
- `extract_css_imports(css, base_url)`: pulls `@import "x"`/`@import url(x)` targets
  (with trailing media conditions), resolves them against the sheet URL, http(s) only.
- `expand_css_imports(...)`: async, `Box::pin` recursion, **`+ Send`** (Tauri commands
  require Send futures — don't drop that bound). Inlines imported text *before* the
  importing sheet (approximates @import's lower cascade position). Bounded by
  `MAX_IMPORT_DEPTH = 4`, `MAX_IMPORT_TOTAL = 15`, plus a `visited` set (loop-safe).
- Wired into the existing remote-stylesheet prefetch loop in `run_toy_engine`.
- Test: `extracts_and_resolves_css_imports`. (@import statements were already
  harmlessly skipped by the parser, so only fetching needed adding.)

## #5 `@layer` — cascade ordering (`css.rs` + `style.rs`)
- `Rule` gained **`layer: Option<u32>`** (`None` = unlayered). `parse_rule` sets `None`.
- `parse_rules` now tracks a per-stylesheet layer registry (`layer_names` + a counter):
  `@layer a, b, c;` statements declare order; `@layer name { … }` blocks tag their
  rules' rank (only untagged rules, so nested layers keep theirs). Helper: `layer_rank`.
- **Cascade sort (`style.rs specified_values`)** now keys on
  `(rule.layer.unwrap_or(u32::MAX), specificity)` — layer rank beats specificity, and
  unlayered (MAX) beats every layer. Stable sort preserves source order.
- Test: `cascade_layers_rank_below_unlayered_and_by_declaration_order` (style.rs).
- Limitation: `!important` layer inversion and nested-layer cross-level ranking are
  approximate.

## #6 Mixed-unit `calc(100% - 20px)` (`css.rs` + `layout.rs`)
- **`Value` gained a variant: `Calc { percent: f32, px: f32 }`** = `percent% + px`,
  kept unresolved until layout knows the containing block. This is the `Value`-model
  change ChatGPT flagged — it's additive (Debug/Clone/PartialEq still derive; no Eq/Hash
  on Value anyway). **If you match `Value` exhaustively, add a `Calc` arm.** Current
  exhaustive matches handled: `to_px`/`to_px_ref` (layout), `custom_text` (css),
  `get_explicit_width` (layout). All other Value matches use `_`.
- `parse_calc` generalized: accumulates a percent part and an absolute-px part
  (px/pt/vw/vh via `MEDIA_VIEWPORT`); pure-absolute → `Length(px)`, pure-percent →
  `Length(%)`, mixed → `Calc`. So it no longer drops `calc(100% - 20px)`.
- `to_px_ref(Calc, ref)` = `ref * percent/100 + px`; `to_px(Calc)` = `px` (no ref).
  `get_explicit_width` resolves `Calc` widths against the container.
- Tests: `mixed_unit_calc_is_retained_as_a_calc_value` (css),
  `mixed_unit_calc_width_resolves_against_containing_block` (layout).
- Limitation: only the linear `percent% ± absolute` form; `calc` with `*`/`/` or nested
  calc still unsupported. `calc` heights use the same `Value` but the height paths that
  special-case `Unit::Percent` don't yet special-case `Calc` (width is the common case).

## Still open from the pending list
- Live WebView2 smoke test (needs the running app — user side).
- Real text metrics / cross-line copy overlay (render-core).

## Verification
`cargo test` → **34 passed, 1 ignored** · `clippy --all-targets -D warnings` → clean · `fmt --check` → clean.

---

# Session 4 — ipc.rs split into focused modules (Claude)

`ipc.rs` was doing too much (~1578 lines). Split into single-responsibility
modules. **No behavior change** — 34 tests pass, clippy `-D warnings` + `fmt` clean.

| New module | Responsibility | Key items |
|---|---|---|
| `ipc.rs` (now ~210 loc + tests) | Tauri entry point only | `run_toy_engine`, `RenderLease`/`RENDERING` |
| `pipeline.rs` | parse → JS → style → layout → JSON | `render_pipeline`, `render_dom_pipeline`, `Viewport`, `default_ua_css`, `<style>`/`<link>` extraction, `has_visible_content` |
| `serialize.rs` | serializable tree | `SerializableBox`, `SerializableRect`, `SerializableTextFragment`, `from_layout_box`, color helpers |
| `resource_loader.rs` | HTML/CSS/image fetching + @import | `fetch_bounded_text/_image`, `read_bounded_file`, `browser_client_builder`, `extract_css_imports`, `expand_css_imports`, `ImportBudget`, image/stylesheet URL collection |
| `url_resolver.rs` | href/src/CSS url() rebasing | `rebase_css_urls`, `resolve_resource_urls` |
| `limits.rs` | byte caps, DOM budget, import bounds | `MAX_*` consts, `validate_dom_budget` |
| `fallback.rs` | JS-only fallback page | `generate_fallback_page` |

**Import contract changes (only if you reference these):**
- `SerializableBox` moved `ipc → serialize`. Already updated `paint.rs` and
  `svg_backend.rs` to `use crate::toy_engine::serialize::SerializableBox`.
- `render_pipeline` moved `ipc → pipeline`.
- Moved helpers are `pub(crate)`; `run_toy_engine`/`paint_layout_json` re-exports
  in `mod.rs` are unchanged, so `main.rs` is untouched.
- `mod.rs` now declares the 6 new modules.

Tests stayed in `ipc.rs` (they're integration-style across pipeline+serialize+
paint) with explicit `use` imports from the new modules; they could be
redistributed later if desired.

## Verification
`cargo test` → **34 passed, 1 ignored** · `clippy --all-targets -D warnings` → clean · `fmt --check` → clean.
