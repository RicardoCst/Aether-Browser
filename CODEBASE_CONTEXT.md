# Aether Browser — working context

This is a compact working-memory note for future Codex sessions. It describes the repository as inspected on 2026-06-28, with extra attention to the toy rendering engine.

## What the project is

Aether is a Windows-oriented Tauri 1 desktop browser prototype. The frontend is plain HTML/CSS/JavaScript served directly from `src/`; the backend is Rust in `src-tauri/`. It offers two modes:

- **Aether Engine** (default): fetches/parses/styles/layouts/paints a page with the custom Rust toy engine and injects the resulting SVG into the browser chrome.
- **Chromium Fallback**: assigns the requested URL directly to a per-tab iframe backed by the system webview.

There is also an `aether://` custom protocol/proxy path in `src-tauri/src/main.rs`, with an ad blocker, RAM cache, response rewriting/injection, and error pages. This is distinct from the toy engine's native SVG path.

## Main files

- `src/index.html` — browser chrome: tabs, address bar, controls, overlays, engine toggle, settings/dropdowns, canvas/SVG viewport area.
- `src/styles.css` — complete UI styling.
- `src/main.js` — all frontend state and behavior; no framework.
- `src-tauri/src/main.rs` — application bootstrap, `aether://` protocol/proxy, and Tauri rendering commands.
- `src-tauri/src/adblock.rs` — radix-trie domain blocker.
- `src-tauri/src/cache.rs` — RAM cache used by the proxy.
- `src-tauri/src/toy_engine/` — custom browser engine.
- `aether_trivial_test.html`, `aether_js_test.html` — local manual engine fixtures.
- `Tests/` — saved comparison pages/assets.

Toolchain: Vite 5, `@tauri-apps/api`/CLI 1.x, Rust 2021, Tauri 1, `reqwest`, `tokio`, `url`, `serde`, and Boa 0.19.

## Frontend model and navigation

`src/main.js` keeps an in-memory `tabs` array. Each tab stores its history/index, title/favicon, and cached `svgContent` plus `renderedUrl`. An iframe is created for every tab even when native mode is active.

Navigation normalizes input as follows: explicit HTTP/Aether/file/Windows paths pass through; a dotted token becomes HTTPS; anything else becomes a DuckDuckGo query. Native renders use a per-tab generation counter so results from stale asynchronous renders are discarded. The frontend calls `render_page_to_svg` with a 20-second JS timeout, retries twice when the backend render lock is busy, caches the returned SVG per tab, and displays it in a scrollable `#aetherSvgViewport`. Chromium mode hides the SVG surface and sets `iframe.src`.

The app starts in Aether mode and opens Wikipedia. Browser tabs/bookmarks/settings are session-only; no persistence layer is apparent.

## Toy engine pipeline

The native path is:

```text
URL/local file
  -> reqwest or filesystem read
  -> HTML parse (DOM)
  -> inline JavaScript execution in Boa + batched DOM mutations
  -> CSS collection and parse
  -> style tree / cascade / inheritance
  -> block, inline, or flex layout at a fixed 800 px viewport
  -> serializable layout JSON
  -> ordered paint commands
  -> SVG string
  -> frontend SVG viewport
```

`src-tauri/src/main.rs` exposes:

- `render_page_natively(url)` -> layout-tree JSON.
- `render_page_to_svg(url)` -> runs the same pipeline, then paints JSON to SVG. This is what the frontend currently uses.

### `html.rs`

A hand-written tokenizer/tree builder. DOM nodes are either `Element(ElementData)` or `Text(String)`. It decodes common named entities plus decimal/hex numeric entities. This is a pragmatic parser, not an HTML5 tree-construction implementation.

### `css.rs`

Parses rules into simple tag/id/class selectors and declarations. Values are keywords, colors, or lengths in px/pt/percent. It supports hex, `rgb()`/`rgba()`, named colors, inline styles, comments, and shorthand expansion for margin/padding/border/background-related forms.

Important simplification: compound/descendant selectors are reduced to their final simple selector; attributes and pseudo selectors are consumed but not matched, and at-rules (including media queries) are skipped. Cascade sorting uses selector specificity; source order naturally wins through later insertion. Inline styles are applied last in `style.rs`.

### `style.rs`

Builds a `StyledNode` tree containing specified/computed-ish property maps. Supports `display: block|inline|flex|inline-flex|none`, a fixed list of inherited text properties, and inline styles. It forces non-display for `hidden`, `aria-hidden=true`, `visibility:hidden`, and collapsed `overflow:hidden` zero-height containers.

### `js.rs`

Executes only inline `<script>` contents using Boa. External scripts are deliberately skipped. It creates a snapshot indexed by element `id`, then exposes a narrow DOM shim:

- `console.log`
- `document.getElementById`
- `element.textContent` get/set
- `element.style.<property>` get/set
- `getAttribute` / `setAttribute`

Writes are collected as `DomMutation`s. A shadow overlay provides read-after-write behavior during execution, and mutations are applied to the Rust DOM afterward. Script errors become warnings rather than renderer failures. This is page-load execution only: there is no event loop, timers, module loading, network JS, general selector APIs, or interactive DOM after SVG creation.

### `layout.rs`

Defines rectangles, edge sizes, dimensions, and `LayoutBox` variants: block, inline, flex, and anonymous block. It implements a simplified CSS box model, percentage resolution, vertical block flow, inline horizontal flow with approximate wrapping, row/column flex behavior, and some absolute/fixed positioning behavior. Text and leaf heights use estimates rather than font shaping/measurement.

The engine viewport is fixed at **800 px wide**. The layout and paint systems do not consume the actual Tauri window width.

### `ipc.rs`

Orchestrates fetching and rendering. Remote HTML uses a Chrome-like UA with 15-second request and 10-second connect limits. Local `file://` and Windows paths are supported. It pre-parses the HTML to detect visible content and discover remote stylesheets. Up to five absolute HTTP(S) stylesheets are fetched sequentially with a 3-second timeout; relative remote stylesheet URLs are not resolved against the document URL. Local linked CSS is resolved relative to the local HTML path.

CSS merge order is UA defaults, prefetched remote CSS, linked local CSS, then page `<style>` CSS. Inline style attributes are applied later at highest priority.

Rendering is globally serialized by a `try_lock`; overlapping requests fail immediately as “still rendering.” CPU rendering runs on a named thread with a 16 MiB stack and is polled for 10 seconds. A timeout returns an error but does not actually cancel the worker thread. The frontend understands the busy error and retries.

The style/layout lifetimes are bridged with raw pointers/`Box::into_raw`, then explicitly reclaimed after JSON serialization. Any work in this area deserves careful memory-safety review.

If the pre-parsed DOM has no visible text or images, the engine substitutes a friendly “JS SPA requires a full runtime” page. Note that remote stylesheet discovery still uses the original pre-DOM.

### `paint.rs` and `svg_backend.rs`

The painter converts serializable boxes into back-to-front commands: background rectangles, images, children, list bullets, and leaf text. Although `StrokeRect` exists, the current painter does not emit it. Text metrics are approximated (`character width ~= font size * 0.52`, line height `~= font size * 1.4`) and wrapping is whitespace/character-count based.

The SVG backend XML-escapes text/URLs, creates SVG `<rect>`, `<text>/<tspan>`, and `<image>` elements, and computes document height from command bounds. SVG width remains fixed at 800 px; the frontend visually scales it to 100% width. The output is essentially a static picture: links, forms, selection, accessibility semantics, and page JS interaction are not preserved.

## Current capability boundary

Works best for server-rendered, structurally simple documents using basic selectors, block/inline layout, modest flexbox, colors, spacing, headings, lists, text, and directly usable image URLs.

Expected weak spots include real HTML5 error recovery, selector combinators, media queries, modern CSS units/functions/variables, grid, sophisticated flex sizing, floats, tables, stacking/overflow, transforms, web fonts, accurate typography, relative asset URL resolution, responsive layout, JS-heavy SPAs, external scripts, event-driven interaction, navigation from painted links, and form controls.

## Tests and verification notes

Only one Rust unit test was found, in `toy_engine/ipc.rs`; it runs a trivial HTML/CSS pipeline and asserts the root is 800 px wide. The two root HTML fixtures appear intended for manual verification, especially the JS shim. There is no visible frontend test suite.

The repository currently contains build output (`src-tauri/target`) and installed `node_modules`, which makes broad file searches noisy. `git` was not available in the inspected shell, so repository status was not recorded.

## Useful next inspection points

For engine behavior, start at `toy_engine/ipc.rs::run_toy_engine` and `render_pipeline`, then follow `html -> js -> css/style -> layout -> paint -> svg_backend`. For UI race/state issues, start at `src/main.js::navigateTab`, `navigateTabSilently`, `switchTab`, and `renderNativeAether`. For the separate proxy path, start at `main.rs::handle_aether_protocol` and `execute_proxy_request`.
