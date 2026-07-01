# Adversarial Verification — Aether Toy Engine

**Reviewer stance:** adversary. I re-ran every headline claim independently and read the
code paths behind them rather than trusting the session narrative.
**Date:** 2026-07-01
**Scope:** `src-tauri/src/toy_engine/*`, `src-tauri/src/main.rs`, `src/main.js`, and the four
markdown reports produced during the session.

---

## 1. Methodology

- Ran the full Rust test suite in an **isolated target dir** (`CARGO_TARGET_DIR` outside the
  project tree) to sidestep the Windows PDB lock / Tauri watcher loop the session kept fighting.
- Ran `cargo clippy --all-targets` and `npm run build` independently.
- Traced the actual call graph for the biggest claims (HTML5 parser, viewport units, render
  lease, word-level fragments, Chromium fallback removal) instead of reading the summaries.

---

## 2. Claims that hold up (independently verified)

| Claim | Verdict | Evidence |
|---|---|---|
| "21 tests pass, 1 ignored" | **TRUE** | `test result: ok. 21 passed; 0 failed; 1 ignored` (fresh run) |
| "Clippy clean" | **TRUE** | `cargo clippy --all-targets` → 0 warnings |
| "Vite production build passes" | **TRUE** | `✓ built in 163ms`, 4 modules |
| "HTML5 parser replaces custom parser on active path" | **TRUE** | `parse_html` delegates to `kuchikiki::parse_html().one(...)` — [html.rs:528](src-tauri/src/toy_engine/html.rs:528) |
| "vw/vh use the live viewport" | **TRUE (and thread-safe)** | thread-local `VIEWPORT_SIZE` is set by `set_viewport_size` inside `render_dom_pipeline` — [ipc.rs:431](src-tauri/src/toy_engine/ipc.rs:431) — which runs *on the same worker thread* as layout, so the thread-local is correctly populated |
| "Render ownership stays exclusive until worker exits" | **TRUE** | `RenderLease` uses `compare_exchange` and is **moved into** the worker thread, so a timed-out render keeps the lease — [ipc.rs:20](src-tauri/src/toy_engine/ipc.rs:20), [ipc.rs:1184](src-tauri/src/toy_engine/ipc.rs:1184) |
| "Layout and paint share the same width contract" | **TRUE** | `font_size * 0.52` char-width and `* 1.2` line-height are consistent across `layout.rs`, `paint.rs`, `svg_backend.rs` |
| "Word-level fragments implemented and painted" | **TRUE** | `layout_text_fragments` produces per-word rects ([layout.rs:672](src-tauri/src/toy_engine/layout.rs:672)); painter consumes them ([paint.rs:226](src-tauri/src/toy_engine/paint.rs:226)) |
| "Auto-Chromium fallback removed" | **TRUE in effect** | backend emits **no** `AETHER_UNSUPPORTED:` string anywhere; the frontend trigger can never fire (see Finding F2) |

The core engineering is genuinely solid: the concurrency model is correct, the parser swap is
real, and the fragment/paint measurement contract is consistent. The findings below are about
**leftover dead code, stale docs, a weak headline test, and a few residual inconsistencies** —
not about the central claims being false.

---

## 3. Findings

Severity: **F1** = misleading correctness/quality signal, **F2** = dead/unreachable code,
**F3** = residual inconsistency or undocumented tradeoff.

### F1 — The headline "no overlap" test does not test for overlap
`motherfuckingwebsite_inline_fragments_do_not_paint_over_each_other`
([ipc.rs:1356](src-tauri/src/toy_engine/ipc.rs:1356)) has two assertions:

1. `trailing.0 == strong.0` — *meaningful*: proves the word after `</strong>` stays on the same
   line. Good.
2. `wrap_text(text, *width, *font_size * 0.52).len() == 1` for every fragment — **near-tautological**.
   Each fragment's `max_width` is set to `fragment.rect.width + 0.5` ([paint.rs:234](src-tauri/src/toy_engine/paint.rs:234)),
   i.e. its *own* width, and each fragment holds a single whitespace-free word. `wrap_text` of a
   word against its own width always returns 1 line by construction.

The test name promises spatial non-overlap, but **nothing compares fragment rectangles pairwise**.
A real overlap regression (two fragments sharing x-range on the same y) would pass this test. The
"do not paint over each other" guarantee currently rests on code reasoning, not on the test.

### F1 — `MOTHERFUCKING-BUGS.md` now contradicts the shipped behavior
The doc was not updated after the final word-fragment task and now describes the *opposite* of
what the code does:

- Line 46–49 says the test "verifies trailing text begins on a **later** layout line instead of
  colliding." The current test asserts the trailing word is on the **same** line
  (`trailing.0 == strong.0`, [ipc.rs:1407](src-tauri/src/toy_engine/ipc.rs:1407)).
- Line 51–55 ("Aether still uses **one rectangle per text node**… text after `<strong>` moves
  **wholly to the second line**") describes the pre-fragment engine. The last task explicitly
  removed that behavior.

Anyone reading this doc will be actively misled about how inline text now flows.

### F1 — `TOY_ENGINE_REMAINING_BUGS.md` still claims Chromium routing exists
Line 36 states pages "needing controls or runtime behavior are routed to Chromium," which
contradicts line 7 ("do not automatically force Chromium") and the actual removed behavior the
user requested. Stale, self-contradictory.

### F2 — Compatibility scanner is fully built, tested, and never called
`native_compatibility_issue` ([ipc.rs:864](src-tauri/src/toy_engine/ipc.rs:864), ~130 lines
scanning for grid, unsupported JS APIs, CSS, and selectors) has **no call site in the render
pipeline** — the only callers are its own unit test. Worse, that test is named
`compatibility_scanner_identifies_approximate_features_without_forcing_fallback`
([ipc.rs:1313](src-tauri/src/toy_engine/ipc.rs:1313)), which reads like it verifies live
product behavior. It verifies a function that production never runs.

### F2 — Frontend Chromium-fallback branch is unreachable
`src/main.js:698` gates fallback on `errStr.includes('AETHER_UNSUPPORTED:')`, but the backend
emits that token **nowhere** (grep: only occurrences are in `main.js` itself). The entire
`needsFallback` block (main.js:698–709), including its toast, is dead. Either the backend should
still surface an unsupported signal, or this branch should be deleted — right now it's a
maintenance trap that looks like working functionality.

### F2 — Legacy hand-written parser (~480 lines) still compiled
`html.rs` lines 1–483 are the old `HtmlParser` kept as dead reference code. This is *honestly
disclosed* in `TOY_ENGINE_REMAINING_BUGS.md:38`, so it's the least severe F2, but it's still
~480 lines of unused surface that survives clippy only because the items are `pub`.

### F3 — Text alignment is silently dropped for fragmented inline text
Fragment paint commands hardcode `text_align: None` ([paint.rs:242](src-tauri/src/toy_engine/paint.rs:242)),
while the legacy single-text path and list markers pass the real value
([paint.rs:219](src-tauri/src/toy_engine/paint.rs:219), [paint.rs:303](src-tauri/src/toy_engine/paint.rs:303)).
Consequence: `<p style="text-align:center">foo</p>` centers, but
`<p style="text-align:center">foo <b>bar</b></p>` (any block with inline children → fragment path)
renders **left-aligned**. The word-fragment feature regressed alignment for mixed inline content.

### F3 — Uncancellable render can wedge the native engine (undocumented tradeoff)
The P1 timeout fix trades one problem for another. On timeout the function `break Err(...)` and
drops the `JoinHandle` ([ipc.rs:1216](src-tauri/src/toy_engine/ipc.rs:1216)); the worker keeps
running and keeps the lease. Rust can't force-kill the thread, so:
- A render that eventually finishes past 10s has its result **discarded**, and every retry in the
  meantime returns "A previous page is still rendering."
- A genuinely non-terminating native render (pathological layout, not JS — JS has a Boa budget)
  **permanently wedges the native engine for the rest of the process lifetime.**

This is a legitimate design choice given Rust's constraints, but it is not called out in the
remaining-bugs doc as a residual risk.

### F3 — Hardcoded 800px image clamp despite dynamic viewport
`layout.rs:867` still clamps `<img>` width to a literal `viewport_limit: f32 = 800.0` even though
the rest of the engine now uses the live viewport width. Same 800×600 constants reappear as the
worker's fallback when viewport isn't supplied ([ipc.rs:1199](src-tauri/src/toy_engine/ipc.rs:1199)).
Minor, but it's exactly the class of "hardcoded 800" the vw/vh work set out to eliminate.

---

## 4. Bottom line

The session's substantive claims are **real and independently reproducible** — tests, clippy,
build, the parser swap, viewport units, the render lease, and word-level fragments all check out,
and the thread-local/threading details that could easily have been wrong are actually correct.

What an adversary finds is not fabrication but **drift and residue**:

1. Two of the four docs (`MOTHERFUCKING-BUGS.md`, `TOY_ENGINE_REMAINING_BUGS.md`) now describe
   behavior the code no longer has.
2. Three chunks of dead code (compatibility scanner + its test, frontend fallback branch, legacy
   parser) remain from removed features, two of them dressed up to look live.
3. The marquee regression test's overlap assertion is essentially a no-op; there is still no
   spatial overlap or golden-image test.
4. Two real behavioral gaps ride along with the fragment work: dropped text-alignment for mixed
   inline content, and an undocumented "wedge the engine" failure mode on timeout.

### Recommended cleanup (in priority order)
1. Add a real pairwise fragment-overlap assertion (or an SVG golden test) and rename/repair the
   current test so its name matches what it checks. *(F1)*
2. Reconcile the docs with the shipped engine, or delete the stale sections. *(F1)*
3. Delete or re-wire the dead compatibility scanner and the frontend `AETHER_UNSUPPORTED:` branch;
   drop the legacy `HtmlParser`. *(F2)*
4. Carry `text_align` into fragment paint commands. *(F3)*
5. Document the timeout/lease "no cancellation" tradeoff, and consider a hard wall-clock cap that
   also poisons the lease so a hung render can't wedge the engine forever. *(F3)*
6. Route the `<img>` clamp through the live viewport width. *(F3)*

---

## 5. Resolution status

Resolved after review:

- The Motherfucking Website overlap regression now compares every pair of same-line fragment rectangles.
- Stale inline-fragment and Chromium-routing documentation was corrected.
- The unused compatibility scanner, unreachable `AETHER_UNSUPPORTED:` frontend branch, and legacy hand-written parser/entity decoder were removed.
- Fragmented `center` and `right` alignment is applied once per complete line, not once per word.
- Render-timeout messaging and remaining-bugs documentation now explain that Rust worker threads cannot be force-cancelled and retain the render lease until exit.
- Inline image width is clamped against the live viewport rather than a fixed 800px value.

The ordinary 800×600 values used only when no viewport dimensions are supplied remain intentional defaults.
