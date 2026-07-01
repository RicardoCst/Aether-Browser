# Aether Browser

Aether Browser is a Windows-oriented, lightweight Tauri desktop browser prototype. It is built to experiment with custom browser components, showcasing a fully custom-built web rendering engine alongside a high-performance HTTP proxy server.

Aether provides two operational modes:
1. **Aether Native Engine (Default)**: Fetches pages, parses HTML/CSS, executes inline JavaScript, runs a layout engine, and generates a static, vector-based SVG layout injected directly into the user interface.
2. **Chromium Fallback**: A manual option that utilizes the native OS webview (via a per-tab iframe) to handle highly dynamic, complex modern web applications.

---

## Architecture Overview

Aether is split into a **Rust-based backend** powered by Tauri and a **vanilla HTML/CSS/JavaScript frontend** serving the browser chrome.

```
                                  +-----------------------+
                                  |   Frontend (Vite)     |
                                  |  HTML / CSS / JS UI   |
                                  +-----------+-----------+
                                              |
                                              | Tauri IPC
                                              v
                              +---------------+---------------+
                              |    Tauri Backend (Rust)       |
                              +-------+---------------+-------+
                                      |               |
               aether:// proxy protocol       |               | Custom commands
                                      v               v
                        +-------------+---+   +-------+---------------+
                        |  Network Proxy  |   |  Toy Rendering Engine |
                        |  - Radix Adblk  |   |  - Kuchikiki HTML5    |
                        |  - RAM Cache    |   |  - CSS Parser & var() |
                        |  - Dark Inject  |   |  - Inline JS (Boa)    |
                        |  - Reqwest      |   |  - Custom Flex Layout |
                        +-----------------+   |  - SVG Paint Backend  |
                                              +-----------------------+
```

---

## Core Backend Features

### 1. Custom HTTP Proxy & Protocol (`aether://`)
The application registers a custom `aether://` protocol handler in [main.rs](file:///src-tauri/src/main.rs), which proxies target web requests through `reqwest` and features:
* **Built-in Ad Blocker Framework**: Employs a radix-trie domain filter ([adblock.rs](file:///src-tauri/src/adblock.rs)) to efficiently drop advertising and tracking requests before they reach the network (currently populated with dummy rules for testing).
* **RAM Cache**: Minimizes network traffic and loading latency by storing response bodies in an in-memory cache ([cache.rs](file:///src-tauri/src/cache.rs)).
* **Dark Mode Injector**: Dynamically scans HTML response streams and injects CSS declarations to force dark backgrounds and white text.

### 2. Aether Toy Rendering Engine (`toy_engine/`)
The native rendering pipeline processes a request end-to-end:

```
[Fetch URL] ──> [HTML5 Parser] ──> [Inline JS Engine] ──> [CSS Cascade] ──> [Flex Layout] ──> [SVG Paint]
```

* **HTML5 Parsing & Recovery** ([html.rs](file:///src-tauri/src/toy_engine/html.rs)): Leverages standards-compliant parser structures via `kuchikiki` and `html5ever` to parse incoming HTML documents into DOM nodes.
* **Inline JavaScript Sandbox** ([js.rs](file:///src-tauri/src/toy_engine/js.rs)): Runs inline script blocks using the `boa_engine` (v0.19) JavaScript engine. Evaluates early DOM manipulation calls via a custom JS-to-Rust shim (`document.getElementById`, `textContent`, `style.<property>`, `setAttribute`) and applies mutations to the Rust DOM before layout.
* **CSS Parser & Style Cascading** ([css.rs](file:///src-tauri/src/toy_engine/css.rs), [style.rs](file:///src-tauri/src/toy_engine/style.rs)):
  * Computes selector specificity, cascade sorting, and inheritance.
  * Full resolution of CSS custom properties (`var()`), supporting nesting, fallbacks, and circular-reference protection.
  * Supports math resolution for absolute values using standard additive/subtractive `calc()` expressions.
  * Supports `:root` and simple `:not(...)` negations, alongside conditional `@supports` feature checks.
* **Layout Engine** ([layout.rs](file:///src-tauri/src/toy_engine/layout.rs)): Computes layout coordinates based on a custom implementation of CSS box models. Supports block flow, inline horizontal flow, and flexbox containers (`display: flex`, `inline-flex`) with direction, wrapping, and gaps. Integrates live viewport dimensions supporting `vw` and `vh` CSS units.
* **SVG Painter** ([paint.rs](file:///src-tauri/src/toy_engine/paint.rs), [svg_backend.rs](file:///src-tauri/src/toy_engine/svg_backend.rs)): Translates computed layout rectangles into an ordered collection of background, border (solid, dashed, dotted), image, bullet-list, and text paint commands, producing a scalable static SVG document.

---

## Project Structure

```
├── src/                          # Frontend Assets
│   ├── index.html                # Browser UI shell (tabs, address bar, SVG container)
│   ├── styles.css                # Interface styling
│   └── main.js                   # Tab state, navigation flow, and SVG injection
├── src-tauri/                    # Tauri Backend Application
│   ├── src/
│   │   ├── toy_engine/           # Custom browser rendering backend
│   │   │   ├── html.rs           # Kuchikiki-to-Aether-DOM translation
│   │   │   ├── css.rs            # CSS tokenizer, selector matching, and calc()
│   │   │   ├── style.rs          # Style tree walk and custom property inheritance
│   │   │   ├── js.rs             # Boa engine runner and script mutation capture
│   │   │   ├── layout.rs         # Box models, block flow, and flex layouts
│   │   │   ├── paint.rs          # Paint command generators
│   │   │   ├── svg_backend.rs    # SVG XML creation and escaping
│   │   │   ├── ipc.rs            # Tauri IPC, thread leasing, and render timeouts
│   │   │   ├── pipeline.rs       # End-to-end DOM/JS/CSS rendering orchestration
│   │   │   ├── resource_loader.rs # Network fetching for subresources (CSS, images)
│   │   │   ├── serialize.rs      # Layout tree serialization to JSON
│   │   │   ├── url_resolver.rs   # Relative URL resolution and rebasing
│   │   │   ├── fallback.rs       # Static error/fallback page generation
│   │   │   ├── limits.rs         # Rendering engine bounds and limits
│   │   │   └── mod.rs            # Module exports
│   │   ├── adblock.rs            # Radix-trie tracker/ad-blocking utility
│   │   ├── cache.rs              # RAM caching mechanisms
│   │   └── main.rs               # Custom scheme server and Tauri bootstrap
│   ├── Cargo.toml                # Rust dependencies (Tauri, Reqwest, Kuchikiki, Boa, Serde)
│   └── tauri.conf.json           # Tauri build and permission configs
├── package.json                  # Frontend packages and NPM scripts
└── vite.config.js                # Vite bundler options
```

---

## Getting Started

### Prerequisites
1. **Node.js** (v18 or higher recommended) and `npm`.
2. **Rust & Cargo** (stable toolchain).
3. **Windows Build Tools** (Visual Studio C++ build tools for Tauri compilation on Windows).

### Installation
Clone the repository and install the Node dependencies:
```bash
npm install
```

### Running Locally
Run the application in Tauri's development environment:
```bash
npm run tauri dev
```
This launches the frontend with a Vite hot-reloading dev server and compiles/runs the Rust backend.

### Production Build
To package Aether Browser as a standalone Windows executable:
```bash
npm run tauri build
```
This outputs compiled artifacts under `src-tauri/target/release/`.

---

## Testing

Aether includes unit and integration tests to verify parser correctness, CSS variable resolution, and layout formatting.

### Running Unit Tests
Run standard backend test suites:
```bash
cargo test --manifest-path src-tauri/Cargo.toml
```

### Cross-Examination Regression Tests
To check Aether against saved fixtures or live external websites (e.g., verifying fragment wrapping on real sites without overlap):
```bash
cargo test --manifest-path src-tauri/Cargo.toml cross_examine_live_websites -- --ignored --nocapture
```
*(Note: Live site tests are ignored by default to prevent dependency on network availability during local test runs).*

---

## Capability Boundary & Future Work

Aether's native engine is designed to be **best-effort**. Pages with complex script setups or unsupported CSS features fail gracefully, leaving layout rendering functional for readable parts.

### Current Limitations:
* **Glyph Approximations**: Text layout computes sizing using average character-width estimators rather than complex system font shaping.
* **No Post-Paint DOM Interaction**: The SVG output is a static snapshot; scripts cannot capture scroll events, click inputs, or run background animations after the initial page load execution.
* **Uncancellable Render Threads**: The Rust layout engine utilizes a global serialization lease. High-complexity layout computation hangs do not yield back ownership until the thread exits or the application is restarted.
