# Aether Toy Engine — Phase 3

Phase 3 moves the toy engine beyond basic block/inline/flex rendering into structured document layout, positioned geometry, layered painting, and more faithful text flow.

## Implemented

### Table formatting

- Dedicated table layout pass for `<table>` boxes.
- Nested row groups such as `thead`, `tbody`, and `tfoot`.
- Rows and cells receive stable two-dimensional geometry.
- Column tracks use explicit cell width hints and distribute remaining width.
- `colspan` reserves and combines multiple column tracks.
- Cells in a row are equalized to the tallest row height.

### CSS Grid

- Dedicated Grid pass while retaining `FlexNode` as an internal tree carrier.
- Fixed pixel, percentage, and fractional (`fr`) column tracks.
- Bounded numeric `repeat()` expansion.
- Basic `minmax()` maximum-track handling.
- `gap`, `column-gap`, and `row-gap`.
- Source-order auto placement.
- Basic `grid-column` start and `span` placement.

### Positioned layout

- A post-flow positioning pass resolves `position:absolute` against the nearest positioned ancestor.
- `position:fixed` resolves against the live viewport.
- `left`, `right`, `top`, and `bottom` accept resolved lengths and `calc()` values.
- Moving a positioned subtree also moves its text fragments and descendants.

### Painting and stacking

- Siblings retain stable z-index order.
- Negative and normal layers paint before the element's in-flow text.
- Positive z-index layers paint after in-flow text.
- Nested paint recursion isolates descendant layers inside their parent subtree.
- Phase 2 overflow clips continue to enclose all child and text layers.

### Typography

- Text baselines now use the shared font ascent/line-height metrics instead of `y + font-size`.
- `letter-spacing` affects both layout measurement and emitted SVG text.
- `word-spacing` affects inline advances.
- `white-space: nowrap` suppresses automatic wrapping.
- `pre`, `pre-wrap`, and `pre-line` preserve explicit newline breaks.
- Basic `direction: rtl` reverses word flow within toy-engine text runs.
- Selectable line-level SVG text grouping remains intact.

## Deliberate support boundaries

This remains a toy browser engine, so Phase 3 implements bounded, deterministic subsets rather than pretending to provide the complete specifications.

- Tables do not yet implement `rowspan`, collapsed-border conflict resolution, captions, anonymous table object repair, or full intrinsic min/max-content sizing.
- Grid does not yet implement named lines/areas, implicit track declarations, dense placement, row spans, alignment properties, or full min/max-content track sizing.
- Stacking is tree-local and deterministic but is not the complete CSS stacking-context algorithm for transforms, filters, isolation, and compositing groups.
- RTL support is word-order approximation, not Unicode Bidirectional Algorithm processing.
- Text still lacks script shaping, ligatures, font fallback runs, grapheme-aware caret geometry, and vertical writing modes. A shaping library remains the right next architectural step.
- Preserved whitespace keeps explicit line breaks, but exact runs of multiple spaces/tabs are still normalized by the fragment model.
- Positioned percentage-width changes do not trigger a second full descendant reflow pass.

## Verification

Run from `src-tauri` with an isolated target directory to avoid Tauri watcher and PDB locking:

```powershell
$env:CARGO_TARGET_DIR="$env:TEMP\aether-codex-phase3"
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt -- --check
```

Result on 2026-07-03:

- 54 tests passed.
- 1 live-network diagnostic ignored by design.
- Clippy clean with warnings denied.
- Formatting clean.
- Existing Motherfucking Website flow/overlap and selectable-fragment canaries pass.

New Phase 3 regression tests cover tables/colspan, Grid tracks/gaps/spans, nearest positioned ancestors, fixed viewport positioning, nowrap/newline/spacing/RTL behavior, and positive z-index paint order.

## Suggested Phase 4

1. Integrate real shaping and Unicode bidi while preserving selectable SVG text.
2. Add min-content/max-content sizing shared by tables, Grid, Flexbox, and replaced elements.
3. Implement complete stacking-context collection and compositing groups.
4. Add `rowspan`, implicit Grid rows, row spans, and alignment.
5. Add a differential screenshot corpus against Chromium and Firefox.
