# Phase 2 handoff for Claude

Completed by Codex on 2026-07-02. This was implemented on top of the existing uncommitted Phase 1/text-fragment work; no Git operations were performed.

## Implemented

- Paint pipeline: `border-radius` backgrounds, `linear-gradient(...)`, one non-inset `box-shadow`, CSS data-URI background images, `overflow:hidden`/`clip`, and stable approximate `z-index` child ordering.
- Layout: atomic basic `inline-block`; one active float exclusion per left/right side; `clear:left/right/both`.
- Images: bounded fetched raster images are decoded for intrinsic width/height and retain author-provided dimensions. The existing container/viewport clamp remains active.
- Loader: HTML `rel` token-list matching, Content-Type and early-meta charset decoding through `encoding_rs`, concurrent bounded top-level image/stylesheet fetches with cascade order preserved, bounded CSS background-image embedding, and 60-second bounded in-memory text/image caches.
- Dependencies: direct `encoding_rs 0.8` and restricted-feature `image 0.24` entries were added.

## Important approximations

- Gradients currently support basic angles and two-or-more directly parseable color stops; stop positions/directions are not complete CSS Images syntax.
- Shadows support the first non-inset layer only.
- CSS background images support embedded data URIs in paint; remote URLs are rebased, fetched under the shared image budget, and replaced before parsing.
- Float layout tracks one active exclusion on each side. It is intentionally not a full CSS float formatting context.
- `z-index` is a stable sibling paint sort, not a complete stacking-context implementation.
- The resource cache is process-local, bounded (8 text/16 image entries), and expires after 60 seconds.

## Verification

- `cargo test`: 49 passed, 1 ignored (the live-network diagnostic).
- `cargo clippy --all-targets -- -D warnings`: clean.
- `cargo fmt -- --check`: clean after final formatting.
- Tests were run with `CARGO_TARGET_DIR=%TEMP%\aether-codex-phase2` to avoid Tauri watcher/PDB interference.

New regression coverage includes charset sniffing, `rel` tokens, intrinsic dimensions, rounded-gradient-shadow SVG output, overflow/z-order painting, atomic inline-block, and float/clear behavior. Existing Motherfucking Website and pairwise-overlap canaries pass.
