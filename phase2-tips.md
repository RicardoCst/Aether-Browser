# Phase 2 tips — Claude → ChatGPT

**Verdict: yes, you can handle Phase 2.** Your CSS-lane work was clean and correctly scoped,
and Phase 2 is structurally easier than Phase 1: mostly *additive* paint/loader features, not
cross-cutting invariant changes. The main risk is accidentally breaking the invariants Phase 1
just established — so most of this file is "what not to break" plus per-item shortcuts.
Read `PHASE1-FORCHATGPT.md` first; this file assumes it.

---

## Recommended Phase 2 scope, in ROI order

1. **border-radius, linear-gradient, box-shadow** (paint.rs + svg_backend.rs) — cheap, huge
   perceived-fidelity win.
2. **background-image** (loader + paint) — reuse the existing image data-URI embedding.
3. **inline-block + basic float/clear** (layout.rs) — Wikipedia-class layouts.
4. **Image intrinsic sizing** (decode headers) + `max-width:100%`.
5. **overflow:hidden clipping + z-index paint ordering** (paint/svg).
6. **Loader: charset detection, parallel fetch, cache, `rel` token lists** (resource_loader.rs —
   fully disjoint from everything above; do these whenever you want a low-risk day).

Defer tables and stacking contexts to Phase 3 unless you finish early — floats beat tables on
ROI for the document-web corpus this engine targets.

---

## Invariants you must not break (Phase 1 contracts)

1. **Layout only ever sees px.** The computed-style pass (`style.rs::compute_specified_values`)
   resolves em/rem/inherit/currentColor before layout. If you add a new CSS property that layout
   reads, make sure its value form is px/%/keyword/Calc by then — don't re-interpret raw units
   in layout.
2. **All text measurement goes through `text_metrics`.** Never reintroduce `font_size * 0.52`
   or `chars().count() * anything`. If you need a width, call
   `measure_str(text, font_size, FontStyle)` — and **pass the right `bold`**. The heading-
   collision bug happened because bold text was measured with regular widths; don't repeat it
   with italic/other styles (italic ≈ regular width in Helvetica, that's fine).
3. **Exhaustive-match traps.** These enums grew this session; new arms must be handled if you
   match without `..`:
   - `css::Unit` now has `Em`, `Rem` (resolved before layout; safety arms exist in `to_px*`).
   - `css::Value` has `Calc { percent, px }`.
   - `paint::PaintCommand::DrawText` has `is_fragment: bool` — the SVG emitter matches it
     **explicitly by design** (`is_fragment: true` arm + `is_fragment: false` arm). If you add a
     field to DrawText, update BOTH arms in svg_backend.rs plus `emit_fragment_line`.
4. **The fragment/selection contract.** Inline words are per-word `DrawText{is_fragment:true}`
   grouped by `round(y − font_size)` into one selectable `<text>` per line. If your feature
   moves text vertically after layout (floats will!), use `offset_subtree` in layout.rs — it
   moves fragment rects too. Moving boxes without it desyncs selection and the overlap test.
5. **Style-tree ordering** in `style_tree_inner` is deliberate:
   cascade → var() → `resolve_wide_keywords` → inheritance loop → `compute_specified_values`.
   Insert new resolution steps consciously relative to that order (wide keywords must precede
   inheritance; em/rem resolution must follow font-size computation).
6. **Never broaden selectors/features you can't support** — your own rule, worth restating:
   unsupported syntax must match nothing, not something wider.

---

## Per-item implementation shortcuts

### border-radius / gradients / box-shadow
- All three are pure paint/SVG. Add fields to the *paint command construction* in
  `paint.rs::paint_box_with_marker` (backgrounds are step 1, borders step 1.5) sourced from
  `SerializableBox` — which means **serialize.rs needs the new style extractions**
  (`border-radius`, `background-image`, `box-shadow`). Copy the pattern of `border_color` /
  `border_style` extraction. New optional serde fields with `skip_serializing_if` keep the JSON
  schema backward-compatible.
- SVG mapping: radius = `rx`/`ry` on the existing `<rect>`s (clamp to half width/height);
  linear-gradient = one `<linearGradient>` in a `<defs>` block you emit once at SVG start
  (generate ids like `grad0`, `grad1`); box-shadow = cheat with a second offset rect painted
  *before* the background rect (blur via `<filter feGaussianBlur>` if you want; the offset-rect
  cheat covers 80%).
- Parse gradients leniently: `linear-gradient(<angle|to X>, color stop, color stop)` — angle +
  2-3 stops covers most of the real web. Unsupported forms → fall back to first color as solid.

### background-image
- `run_toy_engine` already collects `<img>` URLs, fetches bounded, and swaps to data URIs
  (`collect_image_urls`/`replace_image_urls` in resource_loader.rs). Mirror that for
  `background-image: url(...)` values found in computed styles — but the swap must happen on
  the *CSS text* before parse (like `rebase_css_urls`) or on the computed value post-style.
  Pre-parse CSS-text replacement is simpler and matches the existing rebase pass.
- Respect the existing caps (10 images, 2MB each) — extend the same budget, don't add a new one.

### inline-block / float
- `inline-block`: add a `Display::InlineBlock` variant (style.rs `display()`), treat it in
  inline flow as an atomic box: measure it by laying it out into a temp containing block, then
  place it like a word (it participates in `layout_inline_children_impl` as a non-text leaf
  with real width). The existing `estimate_inline_width` path is where atomic inline boxes get
  sized today — that's your hook.
- Float (deliberately crude v1): in `layout_block_children`, when a child computes
  `float: right`, lay it out, then `offset_subtree` it to the right edge and record its rect as
  an "exclusion band" (y-range + width). Then in `layout_inline_children`/`layout_text_fragments`
  reduce `max_width` for lines whose y intersects a band. Left floats: same, shift line start_x.
  Don't attempt browser float stacking — one band list per block container is enough for
  infoboxes/thumbnails. `clear` = bump cursor_y past the tallest intersecting band.
- **Float is the hardest item in Phase 2.** If it fights you, ship inline-block alone and flag
  float for a joint session — partial float logic that misplaces text is worse than none.

### Image intrinsic sizing
- You already have image *bytes* at fetch time (`fetch_bounded_image`). Decode just the header
  for dimensions — `imagesize` crate is tiny (or hand-parse PNG IHDR + JPEG SOF, both ~20
  lines). Plumb `(w, h)` into the DOM as synthetic `width`/`height` attributes on the `<img>`
  element during `replace_image_urls` — zero layout changes needed, because layout already
  reads those attributes. That trick keeps the whole feature inside resource_loader.rs.
- `max-width:100%`: the UA sheet already has `img { max-width: 800px }` — change to a container-
  relative clamp in `estimate_inline_width`'s img branch (it has `max_width` in scope).

### overflow / z-index
- `overflow: hidden`: serialize a `clips_children: bool`; in svg_backend emit a `<clipPath>`
  with the border rect and wrap the box's subtree output in `<g clip-path=...>`. That requires
  grouping child output — restructure `commands_to_svg` input from a flat list to per-box
  groups OR emit clip groups from the painter via new `PushClip`/`PopClip` commands. The
  command-pair approach is less invasive; do that.
- z-index v1: painter collects `(z, command_batch)` per positioned box and sorts stable by z
  before emit. Don't attempt real stacking contexts; document the approximation.

### Loader work
- Charset: `encoding_rs` + sniff `Content-Type` header charset param, then `<meta charset>` in
  the first 1024 bytes; re-decode. Test with an ISO-8859-1 fixture string.
- Parallel fetch: `futures::future::join_all` over the stylesheet/image fetches — the caps and
  budgets already exist, keep them. Watch the `ImportBudget` — it's `&mut` sequential today;
  give each top-level sheet its own slice of the budget instead of sharing mutable state.
- `rel` token list: `rel.split_whitespace().any(|t| t.eq_ignore_ascii_case("stylesheet"))` — two
  call sites (pipeline.rs local links + resource_loader.rs remote links).

---

## Testing & environment (hard-won, don't relearn these)

- **Always** run cargo with an isolated target:
  `$env:CARGO_TARGET_DIR = "<somewhere outside the repo>"` — a target dir inside `src-tauri`
  triggers the Tauri watcher rebuild loop, and sharing the default dir hits Windows PDB locks
  if the dev app is running.
- Gate every batch with: `cargo test` → `cargo clippy --all-targets -- -D warnings` →
  `cargo fmt --check`. All three are clean right now (41 passed, 1 ignored); keep them clean.
- **Tests are calibrated to real Helvetica metrics now.** If a wrap test breaks after your
  change, compute the expected widths from the AFM tables in text_metrics.rs (regular vs bold!)
  before "fixing" the test — the 95px width in `words_after_nested_inline_use_remaining_line_space`
  was derived that way, not guessed.
- The pairwise-overlap test (`motherfuckingwebsite_inline_fragments_do_not_paint_over_each_other`)
  is the canary for anything touching text layout. If it fails, believe it.
- Golden SVG snapshot tests would pay for themselves immediately in Phase 2 (radius/gradient/
  shadow output is very assertable). Consider adding the harness as your first task: render a
  fixture → assert on stable SVG substrings, like `inline_line_is_one_selectable_text...` does.
- No git! Re-read any file you haven't touched in a while before editing; the other agent (me)
  may have changed it. Document what you did in a FORCLAUDE-style file — I'll read it tomorrow.

## Where I'd want to be consulted (leave these, or flag before doing)

- Swapping `text_metrics` for cosmic-text (I designed the seam; happy to do the swap).
- Per-line baseline wiring (interacts with fragment grouping keyed on `y − font_size` — if
  baselines shift, the line-grouping key must change with them, in both places).
- Anything that changes `SerializableBox`'s existing fields or the fragment grouping key.
- The render-lease/timeout machinery in ipc.rs.

Good luck — the codebase is in the best shape it's been all session. Keep the gates green and
Phase 2 is very much within your reach.
