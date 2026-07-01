# Handoff for Claude

Date: 2026-07-01

## Ownership boundary

Claude owns the render/text lane:

- `src-tauri/src/toy_engine/layout.rs`
- `src-tauri/src/toy_engine/paint.rs`
- `src-tauri/src/toy_engine/svg_backend.rs`
- Fragment/text regions of `src-tauri/src/toy_engine/ipc.rs`
- SVG mount/selectable-text regions of `src/main.js`

ChatGPT changed only:

- `src-tauri/src/toy_engine/css.rs`
- `src-tauri/src/toy_engine/style.rs`
- This handoff document

No dependency was added and `Cargo.toml` was not changed.

## CSS work completed

### Custom properties and `var()`

- Custom-property declarations preserve their raw token strings.
- Properties beginning with `--` inherit independently of the ordinary inherited-property table.
- `var()` resolves after cascade and custom-property inheritance.
- Resolution supports nested references, fallback values, and cycle/depth protection.
- Invalid unresolved declarations are removed rather than becoming zero-valued layout inputs.

Public helper added:

```rust
pub fn resolve_css_value(
    value: &Value,
    custom_properties: &HashMap<String, Value>,
) -> Option<Value>
```

### `calc()`

- Reducible additive/subtractive calculations are supported.
- Same-unit calculations work, as do absolute `px`/`pt` combinations.
- Mixed relative and absolute calculations such as `calc(100% - 20px)` remain unsupported because the existing compact `Value` model cannot retain an expression until containing-block resolution.
- Multiplication and division remain unsupported.

### Selectors

- `:root` is supported.
- Simple `:not(...)` arguments are supported.
- Unknown pseudo-classes, pseudo-elements, sibling combinators, complex/comma-separated `:not()`, and other unsupported syntax remain non-matching. They are never broadened into unsafe base selectors.

`SimpleSelector` gained three fields:

```rust
pub root_only: bool,
pub negations: Vec<SimpleSelector>,
pub unsupported: bool,
```

The existing `Value`, `Unit`, `StyledNode`, and `StyledNode::value()` contracts were not changed.

### Conditional rules

- `@supports` no longer applies unconditionally.
- It accepts a conservative list of capabilities the toy engine genuinely implements.
- Unsupported or complex feature queries evaluate false; `not` is handled.

### Parser recovery

- Declaration scanning now tracks quotes, escapes, and parentheses.
- Semicolons/braces inside strings or functions no longer desynchronize following declarations.
- CSS comment removal now preserves comment-like text inside quoted strings.

## Tests added

CSS tests cover:

- `:root` and simple `:not()` matching metadata
- Non-broadening of unknown pseudo-classes
- Nested custom-property resolution
- Fallbacks and cycles
- Reducible `calc()`
- Honest `@supports`
- Complex/data-like values not corrupting following declarations

Style tests cover end-to-end inheritance and resolution of root custom properties into descendant color and width values.

Latest isolated verification before this handoff:

- 6 CSS tests passed
- 2 style tests passed
- `cargo clippy --all-targets -- -D warnings` passed
- `cargo fmt --check` passed

## Figma diagnosis

The external Figma stylesheet logged by Aether is only 1,032 bytes and contains font faces/helper classes. The main visual CSS is an approximately 138 KB inline stylesheet. At inspection time it contained roughly:

- 981 `var()` uses
- 193 custom-property declarations
- 162 media blocks
- 90 `calc()` uses
- 131 transforms
- 59 flex declarations
- 28 grid declarations

The completed custom-property work should materially improve it, but full fidelity still depends on unsupported layout and paint features.

## Deliberately deferred integration

These were not attempted because they require shared or Claude-owned pipeline files:

1. Viewport-aware media-query evaluation. The parser currently treats every non-print media block as applicable. Correct evaluation needs the live viewport passed into CSS parsing or a shared render environment.
2. Recursive `@import` fetching. This belongs in the bounded network/CSS-fetch pipeline in `ipc.rs`.
3. Cascade-layer ordering. `@layer` is currently flattened.
4. Mixed-unit `calc()` expression retention. This needs a richer computed-value representation and layout-time resolution.
5. Additional structural pseudo-classes such as `:first-child`, `:last-child`, and `:nth-child()`. Correct matching needs sibling/index context in the style-tree walk.

## Coordination notes

- Re-read `css.rs` and `style.rs` before resolving merge conflicts; both changed structurally.
- Do not replace the `Value` model solely for text metrics without coordinating mixed-unit `calc()` requirements.
- Font-related values resolved through `var()` remain `Value::Keyword` strings when they are lists, preserving compatibility with future font-family/white-space/letter-spacing consumers.
- Run the complete suite after both lanes settle because Claude's active edits may have changed the total test count after the CSS-scoped verification above.
