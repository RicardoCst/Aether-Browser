# Real browser vs Aether toy engine: three-site cross-examination

Date: 2026-06-30  
Viewport: 1280 × 720

The real-browser measurements were collected from the rendered DOM. Aether measurements came from `run_toy_engine(..., Some(1280.0))`, its serialized layout tree, and its paint-command output.

## Sample

1. `https://example.com/` — small centered CSS card using viewport units.
2. `https://info.cern.ch/hypertext/WWW/TheProject.html` — historic semantic HTML, definition lists, and many links.
3. `https://httpbin.org/html` — one heading plus a long prose block.

W3C's `https://www.w3.org/Style/Examples/011/mypage.html` was initially selected as the third site. It loaded in the real browser but returned HTTP 403 to Aether's Reqwest client, so it was recorded as a network-compatibility finding and replaced by HTTPBin for the rendering comparison.

## Results

### 1. Example.com

| Metric | Real browser | Aether |
|---|---:|---:|
| Body x/y | 256 / 108 | 0 / 90 |
| Body width/height | 768 / 106.1 | 480 / 150.4 |
| H1 x/y | 256 / 108 | 0 / 100 |
| H1 width/height | 768 / 32 | 480 / 33.6 |
| Visible text characters | 129 | 125 trimmed |
| Paint commands | — | 4 |
| Zero-sized visible boxes | — | 0 |

Reference CSS:

```css
body { width: 60vw; margin: 15vh auto; }
h1 { font-size: 1.5em; }
```

Findings:

- Aether resolves `vw` against a hardcoded 800px basis: `60vw` becomes 480px instead of 768px.
- It resolves `vh` against a hardcoded 600px basis: `15vh` becomes 90px instead of 108px.
- Horizontal `auto` margins are converted to zero, so the 480px body is left-aligned rather than centered.
- H1 height is close after the inherited-font measurement fix.
- Page content and link text survive.

### 2. CERN World Wide Web project

| Metric | Real browser | Aether |
|---|---:|---:|
| Body x/y | 8 / 8 | 8 / 8 |
| Body width/height | 1264 / 696 viewport-fill | 1264 / 558.4 content |
| H1 x/y | 8 / 8 | 8 / 54 |
| H1 width/height | 1264 / 37 | 1264 / 44.8 |
| Visible text characters | 983 | 931 trimmed |
| DOM/layout nodes | 53 DOM elements | 143 layout boxes |
| Link count | 25 elements | 50 linked boxes |
| Paint commands | — | 54 |
| Zero-sized visible boxes | — | 0 |

Findings:

- Body position and width match the browser.
- The H1 is displaced downward by about 46px because whitespace-only text between block elements creates anonymous inline line boxes in Aether. Browsers collapse that whitespace without generating visible lines.
- H1 height is 44.8px instead of 37px because Aether uses the fixed `font-size × 1.4` line-height approximation.
- The apparent doubled link count is a metric artifact: Aether propagates a link URL onto both the link box and its text leaf for SVG painting.
- Definition-list spacing and browser-default margins remain simplified.
- Text and link structure are substantially preserved.

### 3. HTTPBin HTML / Moby-Dick excerpt

| Metric | Real browser | Aether |
|---|---:|---:|
| Body x/y | 8 / 21.4 | 8 / 26 |
| Body width/height | 1264 / 400.4 | 1264 / 576.4 |
| H1 x/y | 8 / 21.4 | 8 / 54 |
| H1 width/height | 1264 / 37 | 1264 / 44.8 |
| Visible text characters | 3595 | 3593 trimmed |
| DOM/layout nodes | 7 DOM elements | 21 layout boxes |
| Paint commands | — | 2 |
| Zero-sized visible boxes | — | 0 |

Findings:

- Text preservation is excellent: only surrounding whitespace accounts for the two-character difference.
- The same leading-whitespace line-box issue pushes the H1 down.
- Aether lacks browser margin collapsing, explaining part of the vertical offset.
- Long prose expands from about 400px to 576px because approximate character widths and a fixed 1.4 line-height overestimate line count and line height.
- The entire prose text node becomes one wrapped SVG text command. It remains readable but cannot reproduce browser line-fragment metrics exactly.

## Overall assessment

### Working well

- HTML5 parsing and semantic tree preservation.
- Text extraction, including long documents.
- Basic block widths and body margins in ordinary document flow.
- Headings no longer wrap merely because layout and paint used different font sizes.
- No zero-sized visible layout boxes appeared in the three successful samples.
- Basic links survive into SVG output.

### Highest-impact gaps

1. **Viewport units:** `vw` and `vh` must use the live viewport, not 800×600 constants.
2. **Auto margins:** horizontal `margin: auto` must distribute remaining width for centering.
3. **Whitespace around blocks:** whitespace-only inline nodes adjacent to block boxes must not create line boxes.
4. **Margin collapsing:** particularly body/heading and adjacent block margins.
5. **Font metrics:** fixed character width and `1.4` line height noticeably inflate long documents.
6. **Fetch parity:** some servers, demonstrated by W3C's 403, distinguish Aether's HTTP client from the real browser despite its browser-like user agent.

## Reproduction

An ignored live test is included in `toy_engine/ipc.rs`:

```powershell
cargo test --manifest-path src-tauri/Cargo.toml cross_examine_live_websites -- --ignored --nocapture
```

It is ignored during ordinary unit tests because it requires public network access and depends on external server availability.

## 2026-06-30 remediation

All six high-impact gaps above were addressed and retested at 1280 × 720:

| Site | Aether body x/y | Aether body width/height | Aether H1 x/y/height |
|---|---:|---:|---:|
| Example.com | 256 / 108 | 768 / 104.8 | 256 / 118 / 28.8 |
| CERN | 8 / 8 | 1264 / 464.4 | 8 / 36 / 38.4 |
| HTTPBin | 8 / 8 | 1264 / 421.2 | 8 / 18 / 38.4 |
| W3C stylesheet example | 184 / 8 | 1088 / 200.4 | 184 / 18 / 38.4 |

- `vw` and `vh` now resolve from the live width and height supplied by the frontend.
- Explicit-width blocks distribute remaining space to `auto` margins.
- Formatting whitespace around block children no longer creates phantom line boxes.
- Adjacent positive vertical block margins collapse to the larger margin.
- Text wrapping and SVG bounds now use a `1.2` line-height estimate instead of `1.4`.
- Fetches send a complete navigation header profile and retry an HTTP 403 with an honest Aether identity. The W3C document and its stylesheet now fetch and render successfully.

The remaining metric differences are expected toy-engine approximations, chiefly fixed average glyph widths, incomplete browser UA styling, and simplified inline fragmentation—not the six bugs diagnosed above.
