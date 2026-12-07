# Conrod: replace Tauri + React with Slint — full build plan (v2)

Repo: `/mnt/nvme-1tb/code/src/photo/conrod`. Branch off `main` → `feat/slint-ui`.
Target: a native Slint app (`crates/conrod-ui`, binary `Conrod.exe`) with FULL parity with the React
UI (no dropped screens, no dropped behaviour), a tighter greycard-style interface, a real
self-updater, and colour-managed previews. Ships as the next release after 1.0.5; existing Tauri installs
upgrade through their current Tauri updater. Then `frontend/` and `crates/conrod-app` are deleted.

Reference implementation: **greycard** (`github.com/jessolmstead/greycard`, GPL-3.0-or-later,
Rust + Slint 1.19, cloned at `/tmp/opencode/greycard`, HEAD `0f3e037`). It solves most of the hard
parts we face (virtualized grid + filmstrip, loupe, theme, sheets, capture flags, Slint gotchas).
We copy patterns and, where useful, code. Copied files keep their GPL-3.0-or-later header plus a
"from greycard <path>@0f3e037" line; that is compatible with our AGPL-3.0-only workspace (GPLv3
§13). Lucide icons are ISC.

## No-compromise requirements (acceptance bar)

1. Every screen, sheet, modal, hotkey and engine action the React app has today works in Slint.
2. Custom frameless window chrome (drag, resize from every edge, Windows snap, double-click maximize).
3. Signed self-updater: check, download with progress, verify, install, relaunch. current Tauri release → Slint release
   upgrade path through the old Tauri updater works.
4. Colour-managed previews on Windows (monitor ICC profile), better than greycard (which falls back
   to sRGB on Windows).
5. OS folder drop, tray icon + tooltip, taskbar progress + flash, single instance, Explorer reveal.
6. Faster and lighter than the WebView2 app on every measured metric (§Phase 9 table).
7. Visually: greycard's design language (tokens, density, sections, chips, panes, filmstrip), adapted
   to Conrod's screens.

---

## 0. Ground truth

### Conrod today (exploration 2026-12-07)
| Fact | Where |
|---|---|
| Engine is UI-agnostic: no tauri dep outside `conrod-app` | `crates/*/Cargo.toml` |
| `conrod-app` = 416 LOC, one file | `crates/conrod-app/src/main.rs` |
| Two Tauri commands: `command(action,args)` → `Desktop::dispatch`; `choose_folder` (rfd) | `main.rs:10-31` |
| 85 engine commands, typed enum, JSON in/out | `crates/conrod-engine/src/commands.rs:519-676` |
| `Desktop::open(data_root())`, `dispatch` (903), `run` (930) | `crates/conrod-engine/src/desktop.rs` |
| 250 ms pump emits `startup-progress`, `scan-progress`, `identify-progress`, `decider-progress`, `status`; also tray tooltip + taskbar progress | `main.rs:277-326` |
| Images are JPEG files: `cache/native/thumb-{id}.jpg`, `view-{id}.jpg` (lazy via `Preview`), `crop_path` | `desktop.rs:2044,3025,3419-3435` |
| Review payload: one ~15 MB JSON from `review_payload` | `desktop.rs:~433` |
| Engine: `std::thread` + rayon + atomics, no tokio | `conrod-engine` |
| Tauri config: `productName Conrod`, `identifier com.kapsikkum.conrod`, `publisher kapsikkum`, NSIS `installMode currentUser`, resources `resources/` + `lightroom-plugin/ConrodBridge.lrplugin`, updater endpoint `.../releases/download/updater/latest.json`, minisign pubkey | `crates/conrod-app/tauri.conf.json` |
| Manifest keys `windows-x86_64-nsis` + `windows-x86_64`, `{signature,url}` | `scripts/latest-json.mjs` |
| Frontend 30,084 LOC: 11,976 TSX, 10,521 MJS, 4,216 CSS, 3,371 TS; 49 test files | `frontend/` |
| `lib/presetPolicies.mjs` (3,970) is GENERATED from `conrod-core` `profile.rs` → do not port | file header |
| Workspace licence AGPL-3.0-only | root `Cargo.toml` |

### greycard facts we reuse
| Fact | Where (greycard repo) |
|---|---|
| Slint 1.19, features `unstable-wgpu-30`, `unstable-winit-030`, `renderer-femtovg-wgpu`, `unstable-fontique-012` | `Cargo.toml:100` |
| Renderer femtovg-over-wgpu (DX12 on Windows), software adapter (WARP) last rung, re-exec on refused device | `crates/greycard-ui/src/adapter.rs`, `software_start.rs` |
| Vendored `i-slint-renderer-femtovg` with whole-pixel glyph origins (text blur/row-drop fix) | `vendor/`, `vendor/README.md`, `docs/notes/773-*` |
| Style `fluent-dark` set in build.rs; all visible controls custom on tokens | `crates/greycard-slint/build.rs` |
| One `App` window; panels as `ui/panel/*.slint`; `controls.slint`, `theme.slint`, `structs.slint` | `crates/greycard-slint/ui/` |
| Theme tokens (palettes Charcoal/Grey/Light/Lambda, type 11/12/13/15/18, space 4..32, radius 4/6/10, control 28 px, icon 16, quick 80 ms) | `ui/theme.slint` |
| Controls: `Section`, `Segmented`, `Switch`/`Toggle`, `EditSlider`, `RangeSlider`, `ValueField`, `TipArea` tooltips, `ScrollPane`, `DragEdge`, thumb badges | `ui/controls.slint` |
| Chips with counts: `Chip`, `ChipRun`, `FacetChips`, `FilterBar` | `ui/panel/filter.slint` |
| Sheets = Rectangles layered over the window (not PopupWindow); focus held by two FocusScopes | `ui/panel/*-sheet.slint`, `docs/notes/664-*` |
| Virtualization: NO ListView. Full `Rows` model + small `Cells` window model, row r in slot r % slots, re-pointed as remove+add | `crates/greycard-ui/src/cells.rs` |
| Pure layout math: `grid.rs` (GAP 4, PAD 12, LABEL 22, steps 96..512), `strip.rs` (filmstrip), `zoom.rs` | `crates/greycard-ui/src/` |
| Thumbs: pool `(cores/2).clamp(2,8)`, near-screen first, `SharedPixelBuffer<Rgb8Pixel>` → `Image::from_rgb8` → `set_row_data`; only on-screen rows hold images | `thumbpool.rs`, `panel/browser.rs:1002-1010` |
| Panes: left 240 (200..w/3), right 334 (280..w/3), filmstrip photos 60..h/3 default 91; F6/F7/F8, Tab hides all | `app.slint:3418-3450`, `panes.rs` |
| Big images: integer-factor reduction to the device max texture (asks 16384) | `greycard-viewport/src/render/reduce.rs` |
| Display colour: lcms2 33³ LUT to the monitor profile; Windows WCS NOT read (sRGB fallback) | `greycard-viewport/src/display.rs`, `crates/greycard-ui/src/display.rs` |
| UI tests: `i-slint-backend-testing` + software renderer, `find_by_accessible_label` | `crates/greycard-ui/src/testing.rs` |
| Capture: `--snapshot PATH` (+ `--sheet`, `--press`, `--keys`, `--grid`, `--window-size`, ...) | `main.rs:130-470`, `capture.rs` |
| Updater: check only (GitHub API, once a day, opt-out) — we go further | `crates/greycard-ui/src/update.rs` |
| Documented Slint gotchas (menus, focus, clip layers, idle redraw, scroll-to-focus, scale factor) | `docs/notes/*` (list in §Gotchas) |

---

## 1. Design language (greycard-style, Conrod-specific)

The whole UI is rebuilt on these rules. Lane 1B implements them; every screen lane follows them.

### 1.1 Tokens (`ui/theme.slint`)
- Copy greycard's `Tones` struct (`ui/theme.slint`) and ADD one field `on-accent: color` (text/icon
  colour on an accent-filled button). Three themes: **Charcoal** (default), **Grey**, **Light**.
  Title-bar toggle flips Charcoal ↔ Light; Settings → Display offers all three. Pref key
  `conrod-theme`, values `charcoal|grey|light`; old values `dark`→charcoal, `light`→light.
- **Accent = Conrod amber** (decided D1). Neutral tones from greycard, accent fields from Conrod's
  current CSS (`frontend/src/styles/base.css:9,37`). Exact values — paste as is:

  ```slint
  // Neutrals are greycard's (theme.slint @0f3e037); accents are Conrod amber.
  property <Tones> charcoal: {
      canvas: #0f0f0f, base: #171717, surface: #1e1e1e, raised: #262626,
      hover: #2e2e2e, hover-veil: #ffffff0d, pressed: #353535,
      border: #303030, border-strong: #3d3d3d, sheet: #232323,
      text: #ececec, text-secondary: #a9a9a9, text-muted: #737373, text-strong: #ffffff,
      accent: #e3a83a, accent-hover: #efbb58, accent-pressed: #c98f24,
      accent-muted: #e3a83a40, accent-dark: #7a5200, accent-dark-muted: #7a520066,
      selection-ring: #e3a83a99, fill: #e3a83a, accent-text: #e3a83a, on-accent: #1a1407,
      selection: #e3a83a26, focus-ring: #e3a83a99,
      warn-red: #e0645c, warn-yellow: #dcb63c, ok-green: #55b46e,
      scrollbar-thumb: #a0a0a0, scrollbar-thumb-hover: #c4c4c4,
      scrollbar-track: #2c2c2c, scrollbar-track-rest: #2c2c2c,
  };
  property <Tones> grey: {
      canvas: #2a2a2a, base: #333333, surface: #3b3b3b, raised: #444444,
      hover: #4c4c4c, hover-veil: #ffffff10, pressed: #555555,
      border: #4e4e4e, border-strong: #5c5c5c, sheet: #404040,
      text: #f2f2f2, text-secondary: #c2c2c2, text-muted: #909090, text-strong: #ffffff,
      accent: #e3a83a, accent-hover: #efbb58, accent-pressed: #c98f24,
      accent-muted: #e3a83a40, accent-dark: #7a5200, accent-dark-muted: #7a520066,
      selection-ring: #e3a83a99, fill: #e3a83a, accent-text: #efbb58, on-accent: #1a1407,
      selection: #e3a83a2e, focus-ring: #e3a83a99,
      warn-red: #e0645c, warn-yellow: #dcb63c, ok-green: #55b46e,
      scrollbar-thumb: #b0b0b0, scrollbar-thumb-hover: #d4d4d4,
      scrollbar-track: #474747, scrollbar-track-rest: #474747,
  };
  property <Tones> light-palette: {
      canvas: #b0b0b0, base: #c4c4c4, surface: #d4d4d4, raised: #e2e2e2,
      hover: #c8c8c8, hover-veil: #00000010, pressed: #bcbcbc,
      border: #bababa, border-strong: #a4a4a4, sheet: #cbcbcb,
      text: #161616, text-secondary: #444444, text-muted: #666666, text-strong: #000000,
      accent: #a86c0c, accent-hover: #8a5607, accent-pressed: #734804,
      accent-muted: #a86c0c40, accent-dark: #7a5200, accent-dark-muted: #7a520066,
      selection-ring: #a86c0c99, fill: #a86c0c, accent-text: #7a5200, on-accent: #fffaf0,
      selection: #a86c0c30, focus-ring: #7a5200,
      warn-red: #a12a22, warn-yellow: #6e5600, ok-green: #1f6531,
      scrollbar-thumb: #666666, scrollbar-thumb-hover: #484848,
      scrollbar-track: #bdbdbd, scrollbar-track-rest: #bababa,
  };
  ```
  Primary buttons: `fill` background, `on-accent` text. Lane 1B must check contrast of
  `on-accent` on `accent` (≥ 4.5:1) and `accent-text` on `surface` (≥ 4.5:1) in each theme with a
  unit test in `conrod-view::contrast` (WCAG formula) and adjust only the failing value.
- Semantic colours beyond greycard's (add to `Theme` as computed props):
  `keep` = `ok-green`, `cull` = `warn-red`, `suggested` = `ok-green` 2 px outline + pill,
  `no-keeper` = `text-muted` pill, `pan` = `#6ea8ff` (greycard blue, distinct from amber),
  `cancelled` = `warn-yellow`, `af-box` = `accent` DASHED 1.5 px (amber dashed as today),
  `detection-box` = `text` at 85 % alpha SOLID 1.5 px (white, so it never looks like the AF box),
  `detection-label-bg` = `#000000b3`.
- Type: 11 / 12 / 13 / 15 / 18 px, weights 400/500/600. Window `default-font-size: 13px`.
  Font: system default (Segoe UI Variable on Windows) like greycard; numbers in tables use
  tabular figures if available, else IBM Plex Mono bundled for numeric columns only.
- Spacing 4/8/12/16/24/32; radius 4 (controls) / 6 (cards, chips) / 10 (sheets);
  control height **28 px** (React used 32 → tighter); icon 16 px; animation `quick` 80 ms.
- Contrast targets copied with the palettes (text 12:1, secondary 6.8:1, muted 3.6:1 on Charcoal).

### 1.2 Layout grammar
- **Panes like greycard**: left pane (240 px, resizable 200..w/3), centre view, right pane
  (334 px, resizable 280..w/3), bottom filmstrip in loupe mode (photo height default 91 px,
  60..h/3). `DragEdge` 4 px hot zones, double-click resets, F6 left / F7 right / F8 filmstrip,
  Tab hides/restores all (remembering what it hid). Sizes persisted in prefs.
- **Sections**: every pane is a stack of collapsible `Section`s: chevron + 16 px Lucide icon +
  UPPERCASE 11 px semibold title (letter-spacing 0.8 px) + optional hint/count/action at the
  right. Fold state persisted per section id.
- **Filter bar**: chips with counts in a row above the grid (`Any 6912 · 1+ · 2+ ... · Keep ·
  Cull · Undecided · Suggested · No keeper · Pan · Soft · AF miss · Car # facet · Make ·
  Camera · Lens ...`), zero-count chips dimmed, wrapping onto a second row; range sliders
  for ISO/focal like greycard. Replaces the React Facets panel.
- **Sheets** (Import, Export, Shoot settings, Shoot stats, Global stats, Identifications,
  Lightroom import, Settings, Setup wizard, What's new, confirmations): Rectangle layered over
  the window with a dim backdrop, radius 10, `sheet` tone, title 15 px, label column 68–116 px
  (greycard `LabelColumn`), footer buttons right-aligned (Cancel ghost, primary accent with icon).
- **Tooltips**: greycard `Tips`/`TipArea` (600 ms rest), on every icon-only button, with the
  shortcut key in the tip.
- **Keyboard hint lines** in muted 11 px under relevant sections (as greycard's Culling section:
  "1-5 stars · P keep · X cull · U clear · B keep+cull stack · Space 1:1").
- **Toasts**: greycard has none; ours: bottom-centre plate in `sheet` tone, 13 px, 4 s, max 3.

### 1.3 Screen mapping (React → greycard-style)
| React screen | Slint layout |
|---|---|
| Library (album cards) | Centre: album tiles grid (cover, name, frame count, keepers, date range, status). Left pane: sections LIBRARY (all albums, queue), TOTALS (counts + "View statistics…"), WATCH. Right pane hidden. |
| Review (grid / stacks) | Top: page switch `Library | Review | Loupe | Compare` segmented + pipeline stepper + Identify split + Manage shoot. Filter bar. Centre: grid or stacks. Left pane: ALBUM (name, stepper detail, workflow mode), SHOOT (preset, strictness), GROUPING, NAVIGATOR (selected frame). Right pane = Inspector as sections: FRAME (name, shot block), CULL (stars, keep/cull, suggested, keeper reason, hint line), SHARPNESS (rating, verdict, pan, AF box %), COMPOSITION (pills), SUBJECTS (vehicle block, number, make/model, team, colour, plate, OCR only), TASTE. |
| Viewer (loupe) | Centre loupe, filmstrip bottom, same left/right panes (right = Inspector). Top-right star overlay like greycard. |
| Compare | Centre 2–4 tiles (greycard tile math `zoom.rs::offset_in_tile`), synced zoom/pan, filmstrip bottom. |
| Ingest / Import / Scan | Import = sheet. Scan = centre pipeline flowchart (FlowNodes) + live ingest lane; right pane WORKERS / QUEUE / RECENT sections; left pane ALBUM + STAGES (holds/skip/rerun). |
| Identify | Centre: per-worker panels grid; right pane RECENT; left pane MODEL / CONCURRENCY / ERRORS. |
| Settings, AI settings | Settings sheet like greycard's `settings-sheet.slint`: left list of categories, right content with Sections; save bar at bottom. |
| Known, Benchmark | Centre table (custom virtualized table, same Cells technique) + left pane sections. |
| Splash / Setup wizard / What's new | Splash: centred mark + startup steps. Wizard and What's new as sheets. |

### 1.4 Visual verification
- Baselines are now TWO sets: React screenshots (behaviour/content reference) and greycard
  screenshots (look reference: `/tmp/opencode/gc/*.png` plus `--snapshot` runs of greycard if
  built). Lanes compare content against React and look against greycard.

---

## 2. Architecture

```
crates/
  conrod-view/   NEW. Pure Rust, no slint. Ports of frontend/src/lib/*.mjs + types + layout math
                 (grid.rs, strip.rs, zoom.rs, cells window math, panes.rs) — all unit tested.
  conrod-ui/     NEW. Slint app binary "Conrod".
    build.rs     slint_build (style fluent-dark, 256 MB stack thread like greycard), winresource icon
    ui/          app.slint, theme.slint, structs.slint, controls.slint, icons/ (Lucide), panel/*.slint
    src/         bridge/, screens/, models/ (rows.rs, cells.rs), images/, color/, shell/, update/,
                 prefs.rs, hotkeys.rs, capture.rs, testing.rs
  conrod-app/    OLD, untouched until cutover.
frontend/        OLD, untouched until cutover.
vendor/i-slint-renderer-femtovg/   copied from greycard (text-snap patch), [patch.crates-io]
```

### 2.1 Engine bridge (`conrod-ui/src/bridge/`)
```rust
pub trait EngineApi: Send + Sync + 'static {
    fn call(&self, action: &str, args: serde_json::Value) -> anyhow::Result<serde_json::Value>;
    fn review(&self, job: i64) -> anyhow::Result<ReviewPayload>;   // typed hot path (§2.2)
    fn snapshots(&self) -> Snapshots;  // startup, scan, identify, decider, status (+revisions)
}
```
- `real.rs`: wraps `Arc<Desktop>`; `snapshots` = exactly what the Tauri pump calls (`main.rs:285-326`).
- `mock.rs`: port of `mock.ts` (810), `mockIngest.ts` (283), `mockSeeds.mjs` (258),
  `mockDecider.ts` (91); `--mock`, `--frames N`; timer thread drives scan/identify progress.
- `exec.rs`: 4-thread worker pool; `call(action, args, done)` runs on a worker, returns via
  `Weak<App>::upgrade_in_event_loop`.
- `api.rs`: one typed fn per call in `frontend/src/lib/api.ts`, replies into `conrod_view::types`.
- `pump.rs`: 250 ms thread, drops unchanged snapshots, pushes changes via `invoke_from_event_loop`;
  updates tray + taskbar.

### 2.2 Typed review payload (engine change)
- `review_payload_typed(db, job) -> ReviewPayload` with the SAME SQL as `review_payload`
  (`desktop.rs:~433`), mapped into `ReviewFrame` / `ReviewDetection` / known-match structs defined in
  `conrod-engine::review_types` (re-exported by `conrod-view`).
- `review_payload` becomes `to_value(review_payload_typed(..))`; snapshot test on a fixture DB proves
  identical JSON. `Desktop::review_data(job)`.
- Target: review open < 300 ms on Bathurst job 108 (6,912 frames).

### 2.3 State and controllers
- Rust owns state; Slint renders. Per screen a controller `src/screens/<name>.rs` with Rust state +
  `conrod-view` logic, writing properties/models on one `App` window (greycard pattern: one window,
  plain properties/callbacks, panels as components bound to them).
- Shared state: one `State` struct in a thread-local `Rc<RefCell<State>>` holding `Weak<App>`
  (greycard `shared.rs`), borrows short and never across callbacks into Slint.
- Callbacks are typed per screen (`review-mark(int, Decision)`), never generic JSON from .slint.
- Pure math called from Slint as `pure callback`s implemented in Rust (greycard: no string funcs or
  loops in Slint).

### 2.4 Virtualization (greycard Cells model, not ListView)
- `models/rows.rs`: `Rows` = full list of frame view-models (cheap structs, no images).
- `models/cells.rs`: port of greycard `cells.rs`: a `Cells` model with a fixed slot count holding
  only on-screen rows + margin (grid: 2 rows; filmstrip: 3 either side). Row r lives in slot
  r % slots; a slot that changes row is reported as `row_removed` + `row_added` (fresh instance,
  no stale hover). Slot count grows when needed, shrinks below half.
- Layout math in `conrod-view::grid` (GAP 4, PAD 12, LABEL 22, cell steps 96/128/176/256/360/512,
  default 176; `columns`, `rows`, `at`, `step`, `end`, `visible`, `window`, `reveal`,
  `max_scroll`, variable-height `Layout` for headings/expanded bursts) and
  `conrod-view::strip` (filmstrip). Port from greycard `grid.rs`/`strip.rs` with tests.
- Grid view in Slint: a `Flickable`-free custom scroller (greycard `ScrollPane` + `ScrollBand`)
  whose `viewport-y` Rust reads/writes; children = `for c in cells : ThumbCell { x/y from Rust }`.
- Stacks view = same Layout with variable rows: stack covers + expanded burst strip as a heading-
  row with its own frames (greycard `Layout` already supports variable heights and headings).
- Wheel over grid: scroll; Ctrl+wheel: cell size step (greycard `wheel-resizes`).

### 2.5 Images and colour (`src/images/`, `src/color/`)
- Thumb pool: `(cores/2).clamp(2,8)` threads, override `CONROD_THUMB_THREADS`; priority: visible,
  then window margin, then prefetch; generation counter cancels stale requests on scroll.
  Decode `thumb-{id}.jpg` (DCT scaling to the cell size × scale factor) → colour transform (§below)
  → `SharedPixelBuffer<Rgb8Pixel>` → batched `upgrade_in_event_loop` → `cells.set_row_data`.
  Only rows inside a Cells window carry an `Image` (greycard `settle_pictures`); an in-memory LRU of
  decoded buffers, 256 MB budget, keeps back-scrolling instant.
- Preview service: `Preview` command → `view-{id}.jpg` → decode at fit size first, then full
  (CR3 previews ≤ 6000×4000, under the 16384 texture limit we request). If any image exceeds the
  device limit: integer-factor box reduction (greycard `reduce.rs`). Prefetch ±1 in navigation order.
- Crop service for `crop_path` (detections table, identify panels, inspector).
- **Colour management (better than greycard on Windows)**: `color/monitor.rs` reads the monitor
  profile on Windows via `MonitorFromWindow` → `GetMonitorInfoW` device name →
  `WcsGetDefaultColorProfile` (WCS, `windows` crate `Win32_UI_ColorSystem`), re-read on
  `WM_DISPLAYCHANGE`/window move across monitors. `color/transform.rs`: lcms2 (`lcms2` crate)
  transform from the JPEG's embedded ICC (or sRGB if none) to the monitor profile, perceptual
  intent, applied on decode threads for thumbs, previews and crops (cached per profile pair).
  Setting "Colour-manage previews" (default on). If no profile: sRGB passthrough (identity, skipped).
  UI chrome stays sRGB (same as greycard on Windows).

### 2.6 Renderer
- Slint `=1.19.x` with greycard's feature set: `renderer-femtovg-wgpu`, `unstable-wgpu-30`,
  `unstable-winit-030`, `unstable-fontique-012`, `backend-winit`; style `fluent-dark`.
- Copy greycard's vendored femtovg renderer (text on the pixel grid) + `[patch.crates-io]`;
  `CONROD_TEXT_SNAP=0` to disable.
- Request `max_texture_dimension_2d = 16384` when the adapter supports it (greycard
  `greycard-gpu/src/lib.rs:193-266`). Adapter ladder: DX12 → Vulkan → WARP software; on a refused
  device re-exec self on the next rung (greycard `software_start.rs`).
- Phase 0 compares this against Skia-D3D on the laptop; femtovg-wgpu is the default unless Skia
  wins clearly (greycard's experience says femtovg-wgpu + patch).

### 2.7 Preferences
`<data_root>/ui-prefs.json` (serde, atomic write, 500 ms debounce). Same key names as today's 16
`localStorage` keys (grep `localStorage` in `frontend/src`) plus pane sizes, fold states, theme,
cell size. WebView2 localStorage is not migrated (release note).

---

## 3. Phases

| # | Phase | Depends | Lanes | Executor | Wall time |
|---|---|---|---|---|---|
| 0 | Env, baselines, spike, go/no-go | — | 3 | DeepSeek | 0.5–1 d |
| 1 | Foundations: crates, bridge, typed review, theme + controls kit | 0 | 2 | DeepSeek | 1 d |
| 2 | Logic + layout-math port to `conrod-view`, mock engine | 1A crate | 5 | DeepSeek | with 1 |
| 3 | Images, colour, Cells grid, filmstrip, loupe | 1 | 2 | DeepSeek | 1 d |
| 4 | Shell: chrome, panes, sheets, hotkeys, toasts, capture | 1B | 1 | DeepSeek | with 3 |
| 5 | Screens | 1–4 | 5 | DeepSeek (small lanes) | 1.5–2 d |
| 7 | OS integration | 4 | 1 | DeepSeek | with 5 |
| 8 | Updater + packaging + CI | 1A | 1 | DeepSeek | with 5 |
| 9 | Parity QA, perf, cutover, release | all | 2 | DeepSeek | 1 d |

Critical path: 0 → 1B (kit) → 3 + 4 → S1 Review → 9. Realistic: **5–7 working days** with
parallel lanes. Parity is the bar; no screen is dropped to save time.

### Rules for every lane (paste into every brief)
- Own git worktree (`tools.opencode.worktree_create`) and own `CARGO_TARGET_DIR=<repo>/target/wt-<lane>`.
  `conrod-view`-only lanes may share `target/wt-view`.
- Max 2 concurrent `conrod-ui` builds; `CARGO_BUILD_JOBS=4`.
- Commit only after tests pass; never push; the main agent merges into `feat/slint-ui`.
- Foreground, long timeouts, don't end before the REPORT; if resuming, read `git diff` first.
- Slint docs via context7 `/slint-ui/slint` and docs.slint.dev; check unfamiliar APIs first.
  Read the greycard file named in the brief before writing the equivalent.
- Run tests to a file and read it (engine test binary hangs at exit on Windows).
- Every new visible string goes through one place (`ui/strings` or `@tr`) — see Phase 4 i18n note.
- Read §Gotchas before writing any .slint.

---

## Phase 0 — Environment, baselines, spike (0.5–1 day)

### 0A. Environment (main agent)
1. The engine builds and runs on squareeyes (Linux): confirmed, the user runs it there. Linux is the
   dev box; the Windows laptop is only for the Windows gates.
2. NixOS dev shell (repo `flake.nix` devShell or `shell.nix`): rust toolchain, `pkg-config`,
   `fontconfig`, `freetype`, `libxkbcommon`, `wayland`, `vulkan-loader`, `libGL`, X11 libs
   (`libX11 libXcursor libXi libXrandr`), `lcms2`, `clang`/`libclang`. Check greycard's CI/Nix notes
   for its Linux deps.
3. Clone greycard to `/tmp/opencode/greycard` (done) and build it once (`cargo build -p greycard-ui
   --release` or its bin) to run `--snapshot` for look references at 1440×920.

### 0B. Baselines (DeepSeek `frontend`, browser tool)
- React mock mode, both themes, 1440×920, every page/state → `target/slint/baseline/react/*.png`:
  library, review grid, review stacks, expanded burst, viewer fit + 1:1 with boxes, compare,
  inspector open, scan mid-run, identify with workers, settings each tab, AI settings card, known,
  benchmark, wizard, splash hold, empty, what's new, shoot settings, shoot stats, global stats,
  export sheet, identifications sheet, lightroom import, menu open, toast.
- Metrics on the Windows laptop, real Bathurst job 108: RAM (WebView2 processes summed) idle and
  after scrolling the grid end to end, review open ms, scroll fps, startup ms to interactive,
  installer size → `target/slint/baseline/metrics.md`.
- greycard look refs: copy `/tmp/opencode/gc/*.png` + greycard `--snapshot` grid/loupe/import/
  settings into `target/slint/baseline/greycard/`.

### 0C. Spike (DeepSeek, branch `spike/slint`, crate `conrod-ui-spike`, deleted after)
1. Frameless Slint window, femtovg-wgpu + vendored patch: drag (`WinitWindowAccessor::drag_window`),
   edge resize (`drag_resize_window`), Windows snap, maximize.
2. Real `Desktop::open`, typed review of job 108, timing.
3. Cells-virtualized grid of 6,912 thumbs (port greycard `cells.rs` + `grid.rs` minimally),
   thumb pool, LRU.
4. Loupe: `view-{id}.jpg` Fit / 1:1, wheel zoom to cursor, drag pan, two detection boxes + amber
   dashed AF box following the transform.
5. lcms2 transform with the monitor profile read via WCS on the laptop.
6. OS folder drop → path printed.
7. Same build with Skia-D3D feature for comparison.

Go/no-go gates (Windows laptop, release):
| Gate | Pass |
|---|---|
| Grid fling 6,912 frames | ≥ 55 fps; no blank cells 300 ms after stop |
| RAM after full scroll | < 50 % of WebView2 baseline, absolute < 600 MB |
| Review open (typed) | < 300 ms |
| Loupe 6000×4000 at 1:1 | renders, pan ≥ 55 fps |
| Chrome | drag/resize/snap/maximize work |
| Drop | folder path received |
| Text at 100/125/150 % | crisp, no clipping |
| Colour | monitor profile read; transform applied < 3 ms per thumb |

Fail on grid/RAM → stop and do the Tauri fixes instead. Fail elsewhere → fix in the spike before
Phase 1 (no compromise means fix, not drop).

---

## Phase 1 — Foundations (1 day, 2 lanes)

### 1A. Crates, bridge, typed review, capture (DeepSeek, worktree `slint-core`)
1. Workspace: add `crates/conrod-view`, `crates/conrod-ui`, `vendor/i-slint-renderer-femtovg`
   patch. Workspace deps: `slint`, `slint-build` (pinned 1.19.x, greycard features),
   `crossbeam-channel`, `lru`, `lcms2`, `rfd`, `opener`, `cargo-packager-updater`, `semver`,
   `ureq` (or reuse the engine's HTTP client), `winresource` (build), `windows` (features:
   `Win32_UI_ColorSystem`, `Win32_Graphics_Gdi`, `Win32_UI_Shell`, `Win32_System_Threading`,
   `Win32_UI_WindowsAndMessaging`), `raw-window-handle`, `i-slint-backend-testing` (dev).
2. `conrod-ui`: `[[bin]] name = "Conrod"`, `#![windows_subsystem = "windows"]` in release,
   icon + version info from `crates/conrod-app/icons/conrod.ico`. `build.rs` like greycard's
   (`with_style("fluent-dark")`, 256 MB stack thread, debug element ids in debug).
3. `main.rs` order: single instance → args (`--mock`, `--frames`, `--page`, `--state`, `--theme`,
   `--snapshot PATH`, `--window-size WxH`, `--press KEY`, `--keys "..."`, `--sheet NAME`) →
   hidden `App` window (bg `canvas`) → `Desktop::open` + startup steps on a thread feeding the
   splash → pump → show on first frame → `slint::run_event_loop()`. Copy the dev data root and
   `[DEV]` title logic from `conrod-app/src/main.rs`.
4. Bridge (§2.1), typed review + JSON-equality test (§2.2).
5. `capture.rs` (greycard `capture.rs` pattern): `--snapshot` waits for idle (thumb/preview pending
   == 0, no animations), `window.take_snapshot()` → PNG, exits. `SLINT_SCALE_FACTOR` respected.
6. `testing.rs`: `i-slint-backend-testing` harness (greycard `testing.rs:80-112`) for UI tests via
   `find_by_accessible_label`.
7. Done: `cargo run -p conrod-ui -- --mock` shows splash then empty shell; review JSON test green;
   `--snapshot` works.

### 1B. Theme + controls kit (DeepSeek, worktree `slint-kit`)
Read first: greycard `ui/theme.slint`, `ui/controls.slint` (Section 295, Segmented 2457, Switch
180, Toggle 2145, EditSlider 1357, RangeSlider 1946, ValueField 1151, TipArea 34, ScrollPane 3562,
ScrollBand 3367, DragEdge 774, ThumbBadges 2928, ThumbMarks 3014), `ui/panel/filter.slint`
(Chip 14, ChipRun 135, FacetChips 186, FilterBar 413), `ui/panel/import-sheet.slint`.
Then React: `components/basics.tsx`, `MenuDropdown.tsx`, `Sheet.tsx`, `Stars.tsx`,
`DecisionPill.tsx`, `FrameChips.tsx`, `StrictnessSlider.tsx`, `ShootTypeSelect.tsx`.

1. `ui/theme.slint` per §1.1 (copy greycard tones + Conrod semantic additions).
2. `ui/controls.slint`: `Button` (primary/secondary/ghost/danger, icon+text, 28 px),
   `IconButton` (+ tip with shortcut), `SplitButton`, `Segmented`, `Switch`, `Toggle`,
   `Checkbox`, `Radio`, `TextField`, `NumberField`/`ValueField`, `Select` (popup list, keyboard,
   "Other…" free text), `Slider` with value label, `RangeSlider`, `StrictnessSlider`,
   `Chip` (count, dot, tones, dimmed at 0), `ChipRun`, `Pill` (keep/cull/suggested/no-keeper/pan/
   soft/amber), `Stars` (hover preview, click), `DecisionPill`, `ProgressBar`, `StackedBar`,
   `HBar`, `Spinner`, `Section` (+ `SectionStack`, fold persistence), `Tabs`, `TipArea` + `Tips`
   global, `MenuButton` using `ContextMenuArea`/`Menu` with `MenuFit` caps, `Sheet` (backdrop
   closes only when the press starts on it; Escape closes; focus ring with two FocusScopes),
   `ConfirmSheet`, `Toast`, `Card`, `KeyHint`, `EmptyState`, `Icon` (Lucide SVG + `colorize`),
   `ScrollPane` + `ScrollBand` (greycard scrollbars: 2/4/6 px rest, widened on hover), `DragEdge`.
3. `ui/icons/`: Lucide SVGs for every icon the React app uses (map each inline SVG in the TSX to
   a Lucide name; keep `icons/LICENSE` ISC). Brand mark from `crates/conrod-app/icons/conrod-mark.svg`.
4. `--page kit`: gallery of every control in every state, Charcoal + Light; snapshot both.
5. Done: kit snapshots reviewed by the main agent against greycard refs; every control has
   `accessible-role`/`accessible-label`, visible focus ring, keyboard operation.

---

## Phase 2 — `conrod-view` port (DeepSeek, 5 lanes, alongside Phase 1)

Common brief: port each file to `crates/conrod-view/src/<snake>.rs`, same names (snake_case),
same behaviour and edge cases; port its `frontend/tests/<name>.test.mjs` assertions 1:1 (report test
counts before/after); no slint dep; may use `conrod-core`. Done: `cargo test -p conrod-view` green.

| Lane | Files |
|---|---|
| P1 (first; others start after `types.rs` lands ~1 h) | `types.ts` (752) → serde structs matching engine JSON (check camelCase vs snake per field against `bridge/mock` seeds and engine output), `format.ts`, `shot.mjs` (UTC wall clock, fixed English months, 24 h), `shotStats.mjs`, `globalStats.mjs`, `composition.mjs`, `subjects.mjs`, `taste.mjs`, `facets.mjs`, `album.mjs`, `decisions.mjs`, `undo.mjs`, `apply.mjs`, `export.mjs` |
| P2 | `review.ts` + `review.mjs`, `stacks.mjs`, `moments.mjs`, `navigation.mjs`, `viewer.mjs`, `zoom.mjs` (merge with greycard `zoom.rs` ideas: fit never enlarges, edge-clamped wheel pan, tile offsets), `identified.mjs`, `library.mjs`, `hotkeyScope.mjs`, `snapshotOrder.mjs` |
| P3 | `scan.mjs`, `scanStatus.mjs`, `scanError.mjs`, `runSnapshot.mjs`, `stageState.mjs`, `progressCache.mjs`, `rerun.mjs`, `ingest.mjs`, `identifyFlow.mjs`, `identify.mjs`, `decider.mjs`, `startup.mjs`, `health.mjs`, `workflow.mjs` |
| P4 | `settings.mjs`, `aiCard.mjs`, `vision.mjs`, `vlm.ts`, `wizard.mjs`, `whatsNew.mjs`, `lightroom.mjs`, `lightroomPlugin.mjs`, `presetPolicy.mjs` + `surface.mjs` rewritten against `conrod_core` policy table (do NOT port `presetPolicies.mjs`), `shootSave.mjs`, `devInfo.mjs`, `theme.mjs` |
| P5 | Layout math ported from greycard with its tests: `grid.rs`, `strip.rs`, `cells.rs` window math (pure part), `panes.rs`, `selection.rs` (set + current; Ctrl toggle, Shift range, union) |

Lane P6 (DeepSeek `backend`, after P1): `conrod-ui/src/bridge/mock.rs` (see §2.1). Mock images:
generate coloured JPEGs with frame numbers at runtime into a temp dir.

Not ported: `api.ts` (→ bridge), `devMode.mjs`/`dev.ts` (→ CLI flags), `anchoredMenu.mjs`,
`focusTrap.mjs` (→ Slint menus / sheet focus ring).

---

## Phase 3 — Images, colour, grid, filmstrip, loupe (DeepSeek, 2 lanes, after 1A+1B)

### 3A. Images + colour (lane `slint-img`)
Implement §2.5 fully: `images/thumbs.rs`, `images/preview.rs`, `images/crops.rs`,
`color/monitor.rs` (WCS), `color/transform.rs` (lcms2, per-profile-pair cache, embedded ICC read
from JPEG APP2), setting toggle, pending counters for capture idle. Unit tests: transform identity
for sRGB→sRGB, known Adobe RGB swatch conversion, LRU eviction, generation cancel.

### 3B. Grid, stacks, filmstrip, loupe (lane `slint-views`)
Read first: greycard `cells.rs`, `grid.rs`, `strip.rs`, `zoom.rs`, `ui/panel/grid.slint`
(lines ~876–900), `ui/panel/strip.slint`, `ui/panel/viewport.slint` (96–470 interaction,
1298–1353 boxes), `structs.slint:159-235` (Thumb), `panel/browser.rs:1002-1010`.
React: `PhotoGrid.tsx`, `StackGrid.tsx`, `lib/stacks.mjs`, `Media.tsx`, `ZoomImage.tsx`,
`BurstFilmstrip.tsx`, `FrameChips.tsx`.

1. `ThumbCell` component: picture (aspect-fit in the cell), name label 22 px, badges/marks:
   stars, keep/cull pill, Suggested green outline + pill (click = accept/picked), grey
   "No keeper", pan, soft, AF miss, set kind, stack count, cover edge (green/red), selected ring
   (`selection-ring`), focus ring, failed/offline states. Hover affordances like greycard (pencil
   etc. → our stars/decision on hover).
2. `PhotoGrid` (Cells, §2.4), keyboard nav (arrows, Home/End, PgUp/PgDn, Shift extends),
   click/Ctrl/Shift selection (`conrod-view::selection`), reveal on focus, Ctrl+wheel cell size.
3. `StackGrid`: Layout with stack cover rows and expanded burst heading-rows; "best of N",
   "No keeper: all N frames are soft", "No 4★+"; cross-stack arrows (`conrod.crossStacks`):
   → on a collapsed card opens its first frame; at the last frame goes to the next non-empty
   stack; ← walks back, closes to the cover, then crosses; held key crosses at most one stack.
   Per-job view prefs `conrod.review.view.<jobId>`.
4. `Filmstrip` (greycard strip: PAD 12, GAP 8, RING 2, photo 91 default, aspect clamp 0.5..3,
   name floor 96, `held` steadiness), bound to the current navigation order.
5. `Loupe`: Slint `Image` in a clip; position/size from Rust zoom state; wheel zoom around the
   cursor, drag pan (middle-drag and Space-drag too, like greycard), double-click Fit↔1:1,
   presets Fit/1:1/2:1, pinch via `ScaleRotateGestureHandler`, pan clamp, 80 ms animate unless
   reduced motion. Overlays as Slint elements positioned in view pixels by Rust: detection boxes
   (label, number), amber dashed AF box under detections (Path with dash segments), label toggle,
   box-focus cycling, top-right stars overlay. Viewer keys L/Z/F/+/−. Never re-set an unchanged
   `Image` (idle redraw gotcha).
6. Done: `--mock --frames 7000 --page review` fling smooth; snapshots of grid, stacks, expanded
   burst, loupe Fit/1:1 with boxes, filmstrip; UI tests for selection + cross-stack nav.

---

## Phase 4 — Shell (DeepSeek, after 1B, alongside Phase 3)

Port `App.tsx`, `TitleBar.tsx`, `main.tsx`, `state/useHotkeys.ts`, `state/toast.tsx`,
`state/hooks.ts`, `state/useEngine.ts`, `state/useStartup.ts`, `state/useWhatsNew.ts`,
`state/useWizard.ts`, `components/DevStatus.tsx`, `components/WhatsNewSheet.tsx`.

1. `ui/app.slint` `export component App inherits Window`: `no-frame: true`, 1440×920 preferred,
   min 900×620, `background: Theme.tones.canvas`, `default-font-size: 13px`, title
   (`[DEV]` prefix in dev). Structure: TitleBar / main (left pane · centre page · right pane) /
   filmstrip / sheets layer / tips layer / toasts / drop overlay. Pages switch via properties,
   not `if` under rounded clips (gotcha).
2. TitleBar (36 px): brand mark (amber), page segmented (Library · Review · Loupe · Compare ·
   Scan · Identify), app menus via `ContextMenuArea` (copy every item from `TitleBar.tsx`),
   health badge (`health.mjs`), theme toggle, window buttons. Empty area: press → `drag_window()`,
   double-click → maximize toggle. 5 px edge `TouchArea`s → `drag_resize_window(dir)` + cursors.
   Restore/maximize icon follows winit state.
3. Panes per §1.2 with `DragEdge`, F6/F7/F8/Tab, persisted sizes.
4. Navigation (`navigation.rs`), startup → splash (startup steps) → setup wizard if needed → Library.
5. Hotkeys: root `FocusScope` → Rust `hotkeys.rs` (port `useHotkeys.ts` + `hotkeyScope.mjs`), scope
   stack (page, sheet, text input → ignore single letters). Map: arrows, 0–5, X/Del, P, U, B,
   Shift+B, N, G, E, C, Tab (panes when no sheet), Enter, Space, Ctrl+Z/Ctrl+Shift+Z, Escape,
   F6/F7/F8, viewer keys. Accept only when handled.
6. Sheets layer manager in Rust (`App.sheet` enum + stack), focus ring per sheet (greycard §664).
7. Toasts (`slint::Timer` dismiss). What's new sheet. DevStatus (dev only).
8. i18n-ready: all strings via `@tr(...)` (English only now; greycard's bundled-translations setup
   makes later languages free).
9. Done: shell snapshots in Charcoal/Light; on Windows drag/resize/snap/maximize; theme switch
   instant and persisted; pane toggles and resizing persisted.

---

## Phase 5 — Screens (5 lanes, after 1–4 merged)

Each lane: `.slint` in `ui/panel/`, controller in `src/screens/`, typed API via `bridge/api.rs`,
logic via `conrod-view`, UI tests via `testing.rs`, snapshots both themes compared against React
(content) and greycard (look). Every React keyboard path works. Lanes add only their own files plus
one line in `app.slint` and one in `src/screens/mod.rs`.

### S1 — Review (DeepSeek; split into lanes L40–L44) — critical path
Sources: `screens/Review.tsx` (1121), `state/useReview.ts`, `components/Inspector.tsx`,
`DetectionsTable.tsx` (668), `Facets.tsx`, `Identifications.tsx`, `ExportSheet.tsx`,
`ShootSettingsModal.tsx`, `ShootStatsModal.tsx`, `GroupingFields.tsx`, `WorkflowSettings.tsx`,
`StageHolds.tsx`, `PresetPolicy.tsx`, `MenuDropdown.tsx`.
- Layout per §1.3. Top bar 28 px controls, 8 px gaps: page segmented, pipeline stepper (reads
  `job.total/done`; hides stages not in workflow mode; cull-only drops Identify/Accept all;
  identify-only drops Suggest culls + reviewed counter), Identify split (`Identify keepers (N)` /
  `Identify everything (N)`; counts from `rv.keepers` and unreviewed subjects), Manage shoot menu,
  help.
- Filter bar (chips with counts, §1.2) replacing Facets; search field 200 px; number facet shows
  `Car +N` for shared numbers.
- Grid/Stacks (Phase 3), keep/cull everywhere: P, X/Del, U, B, Shift+B, one undo step per bulk
  action, jump to next undecided stack, auto-advance toggle, cross-stacks toggle, reviewed counter,
  green/red cover edge, "No 4★+".
- Inspector sections (right pane): FRAME (name, shot block: camera, lens, focal, aperture,
  shutter, ISO, EV, focus distance, file size, taken — UTC/24 h/English months), CULL (stars,
  decision, Suggested accept, keeper reason, key hint line), SHARPNESS (rating, verdict, pan,
  "AF box 46% × 58%"), COMPOSITION (placement chip only ≥ 0.5; 0.5–0.75 ok, ≥ 0.75 good; clutter
  relative to stack), SUBJECTS (vehicle block: number, make/model, team, colour, plate,
  `OCR only` marker; action tags), TASTE.
- DetectionsTable: virtualized table (Cells), sortable columns, editable cells (`EditDetection`),
  crop thumbnails.
- Sheets: Identifications (400 newest unreviewed, number/plate rows first, 4 s refresh while
  identifying, per-row + bulk accept via `BulkEdit reviewed`), Shoot settings (grouping: stacks,
  sensitivity off/gentle/normal/eager, pause 0–10 s, keep pans, focus anchor; workflow mode;
  identify scope; strictness; patching regroups), Shoot statistics (hero tiles, gear, exposure,
  quality; "Reading shot data…" while cold), Export, rerun stages, Lightroom export.
- Data: `engine.review(job)` typed; filtering/sorting in Rust; model updates in place.

### S2 — Loupe + Compare (DeepSeek)
`screens/Viewer.tsx`, `screens/Compare.tsx`, `Media.tsx`, `ZoomImage.tsx`. Loupe page with
filmstrip and Inspector; Compare 2–4 tiles with synced zoom/pan (greycard tile math), per-tile
stars/decision, keyboard pick of the winner. Preview prefetch.

### S3 — Import / Scan / Identify / Decider (DeepSeek)
`screens/Ingest.tsx`, `Import.tsx`, `Scan.tsx`, `Identify.tsx`, `IngestLane.tsx`, `FlowNode.tsx`,
`WorkerPanel.tsx`, `DeciderLane.tsx`, `IdentifyParts.tsx`, `IdentifyConcurrency.tsx`,
`ShootTypeSelect.tsx`, `StrictnessSlider.tsx`, `LightroomImport.tsx`; hooks `useScanProgress`,
`useScanStatus`, `useIdentifyProgress`, `useDeciderProgress`.
- Import sheet (greycard Import sheet look): From (rfd + drop), shoot type, strictness, workflow
  mode, identify scope, advanced grouping; starts `Scan` with camelCase args (`groupingStacks`,
  `workflowMode`, `identifyScope`, `blurStrictness`, `burstGap`, ...).
- Scan page: live ingest lane (thumbs as read, `ing-box`/`ing-af` overlays, "Sharp · pan"/
  "Soft · pan"), overall done/total/eta, pipeline flowchart (node: model/device, busy/total
  workers, queue, rate; expandable per-worker lanes), worker-count controls (`WorkerLimits`),
  pause/resume/stop, stage holds/skip/rerun. Cancelled = amber/neutral, never "failed".
- Identify page: per-worker panels (image, ASKING, MODEL SAYS, result, collapsible trace),
  `current`, `active`, `recent` (16) opening detail sheet, model in VISION node, errors, action tags
  (airborne, dust, tyre_smoke, spray, flames, sparks, contact, wheel_lift).
- Decider lane.
- 4 Hz snapshots update rows in place by id (never replace models).

### S4 — Library + Known + Benchmark (DeepSeek)
`Library.tsx` + `library.mjs`, `GlobalStatsModal.tsx` (Library → Totals → View statistics…),
`Known.tsx` (`Known`, `ExportKnown`, `ImportKnown`, `SeedKnown`, `ImportEntries`, `SaveKnown`,
`DeleteKnown`, `DeleteAllKnown`), `Benchmark.tsx` (`BenchPick`, `BenchRun`). Album tiles (`Cover`),
rename, delete, queue/unqueue, watch status.

### S5 — Settings + AI + Wizard + Maintenance + Lightroom + Updater card (DeepSeek)
`Settings.tsx`, `AiSettingsCard.tsx`, `SettingsFields.tsx`, `SetupWizard.tsx`, `Maintenance.tsx`,
`LightroomBridge.tsx`, `WorkflowSettings.tsx`. Settings sheet (greycard settings-sheet layout:
category list left, Sections right, save bar). Cloud model pickers (OpenCode/OpenAI fetch
`ProviderModels` when a key is stored → Select with saved model, refresh, "Other…"; Anthropic/Gemini
text field), key redaction, `OpenRouterCheck`, `OpenCodeCheck`, `DecisionModels`, `OllamaModels`,
`InstallModels`, `ModelsStatus`, `InstallDecider`. Maintenance resets behind confirm sheets.
New: Display section (theme Charcoal/Grey/Light, colour-manage previews, scrollbar size, cell size),
Updates section (channel stable/beta, auto-check daily on/off, Check now, progress, Install and
restart), About (version, licences incl. greycard + Lucide credits, `AboutSlint`).

Merge order: S4, S5 → S2 → S3 → S1 (integrator resolves).

---

## Phase 7 — OS integration (DeepSeek `backend`, after Phase 4)
1. `shell/single_instance.rs`: named mutex `Local\Conrod-<hash(data_root)>`; second instance sends
   a focus/restore request over a named pipe, exits.
2. `shell/tray.rs`: Slint `SystemTrayIcon` (tooltip from `tray_tooltip(&worker)`, menu Show/Quit);
   `tray-icon` crate if tooltip updates are missing.
3. `shell/taskbar.rs`: `ITaskbarList3` progress/state on the HWND (raw-window-handle), logic from
   `taskbar(&worker)`; `FlashWindowEx` on finish.
4. `shell/drop.rs`: OS file/folder drop → Import sheet; Slint `DropArea` if Phase 0 proved it gets OS
   files, else winit `DroppedFile`/`HoveredFile` via `WinitWindowAccessor` (drop overlay on hover).
5. `shell/open.rs`: `opener::open` / `opener::reveal`.
6. `shell/dialogs.rs`: `rfd` folder/file pickers (replace `choose_folder` and every hidden
   `<input type=file>`; give each a filter).
7. Resources: replace Tauri resource dir with `exe_dir()/resources/` (Lightroom plugin at
   `resources/lightroom-plugin/ConrodBridge.lrplugin`); find the engine/app code that resolves it
   today and point it there.
8. Window hidden until first frame; `canvas` background (no white flash).

---

## Phase 8 — Updater, packaging, CI (DeepSeek)

Slint equivalent of Tauri's updater: **`cargo-packager` (bundler) + `cargo-packager-updater`**, by
the Tauri/CrabNebula team: same minisign signatures, same manifest shape (`platforms.windows-x86_64`
with `signature` + `url`, plus `format: "nsis"`), same NSIS install modes (Passive/BasicUi/Quiet).

1. **Installer** via `cargo-packager` NSIS, configured to match Tauri's identity exactly so the current Tauri install is
   replaced in place: `identifier com.kapsikkum.conrod`, `product-name Conrod`, `publisher kapsikkum`,
   `installMode currentUser`, same icon, licence `LICENSE`, resources (`resources/`,
   `lightroom-plugin/ConrodBridge.lrplugin`), ONNX Runtime/DirectML DLLs (copy the list from the
   current bundle), start-menu + desktop shortcuts as now, no WebView2 bootstrapper. Diff
   cargo-packager's NSIS template against Tauri v2's (`tauri-bundler` `installer.nsi`) for: install
   dir (`$LOCALAPPDATA\Conrod`), uninstall registry key, `Software\kapsikkum\Conrod` key, update
   flags (`/UPDATE`, `/P`, `/R`, `/NS`). Patch the template if any differ.
2. **Signing**: `cargo packager signer sign` (or minisign CLI) with the existing
   `TAURI_SIGNING_PRIVATE_KEY` + `_PASSWORD` secrets → `.sig` identical in format to Tauri's.
   Optional later: Authenticode via SignPath Foundation like greycard (removes SmartScreen warning).
3. **Manifest**: extend `scripts/latest-json.mjs` to add `format: "nsis"` to each platform entry
   (old Tauri clients ignore unknown fields — verify by running the current Tauri client's updater against it).
   Keep publishing `latest.json`/`beta.json` to the `updater` release with `make_latest:false`.
4. **In-app updater** `conrod-ui/src/update/`:
   - `UpdaterBuilder` with endpoints (stable `latest.json`, beta `beta.json` by channel setting),
     pubkey constant copied from `tauri.conf.json`, `WindowsConfig { install_mode: Passive }`.
   - Check at launch at most once a day (greycard rule; setting on by default, opt-out) + "Check now".
   - Download on a worker with progress → Settings Updates section + a left-pane notice like
     greycard's update link + toast.
   - Install: `update.install(bytes)` runs the NSIS installer passively and the app exits; the
     installer relaunches Conrod. Confirm sheet first if a scan/identify is running ("Stop the scan
     and update?").
   - Errors (offline, bad signature) shown, never silent; key/URLs never logged with secrets.
5. **Portable zip**: `Conrod.exe` + DLLs + `resources/` (updater disabled in portable mode: detect a
   `portable` marker file next to the exe, offer "Download" link instead).
6. **CI**: `check.yml` → `cargo test --workspace` on windows-latest (+ ubuntu for `conrod-view`),
   no node except the manifest script. `release.yml` → `cargo build -p conrod-ui --release`,
   `cargo packager --release -f nsis`, sign, zip, SHA256SUMS, manifest, publish. Keep the existing
   ort-sys/OUT_DIR workaround. Cache cargo + wgpu/femtovg deps.
7. **Upgrade test before tagging** (Windows laptop, clean user): install the current Tauri release → point it at a test
   manifest on the beta channel carrying the Slint installer → update → app launches, data root
   intact, old files removed (no stray WebView2 files needed), shortcuts work, uninstall clean.
   Then Slint→Slint update (slint-test1 → slint-test2) with progress and relaunch.

---

## Phase 9 — Parity QA, performance, cutover, release (1 day)

1. Parity checklist (DeepSeek reviewer, lane L70, builds it from React source + this plan): every screen/state from
   0B, every hotkey, every `api.ts` call has a caller in `bridge/api.rs` (list leftovers), every sheet.
   Side-by-side gallery `target/slint/compare/<page>-<theme>.png` (React | Slint | greycard ref).
2. Real data on the laptop (release): Bathurst job 108 review; small real folder scan → identify →
   review → export XMP; Neville slice with rodeo preset; theme switch; settings save; Lightroom bridge;
   updater check/install; colour management on a wide-gamut-tagged JPEG.
3. Metrics vs `baseline/metrics.md` (must win on all):
   | Metric | Must be |
   |---|---|
   | RAM idle | < WebView2 idle |
   | RAM after full grid scroll | < 50 % of WebView2 |
   | Review open job 108 | < 300 ms |
   | Grid fling | ≥ 55 fps |
   | Startup to interactive | < WebView2 |
   | Installer size | < current Tauri installer |
4. Accessibility: roles/labels on all controls and cells; keyboard-only import → scan → review → export.
5. HiDPI 100/125/150/200 %; two monitors with different profiles (colour transform follows the window).
6. Cutover commits on `feat/slint-ui`: remove `crates/conrod-app`, `frontend/`, npm files, tauri
   configs/capabilities; workspace members; README/docs (build on Windows + NixOS shell, architecture,
   `--mock`, `--snapshot`, greycard credit); bump the workspace version above 1.0.5.
7. Release: ask the user before pushing/tagging. Tag → CI → verify assets + manifest → upgrade test
   from the current Tauri release on a clean account.
8. Update project memory with the new architecture, commands and gotchas.

---

## Gotchas (from greycard's notes — put in every Slint brief)
1. Half-pixel text origins blur/drop glyph rows → vendored femtovg patch (`docs/notes/773`).
2. Menus don't scroll or stop at the window edge; huge menus can exceed the texture limit → cap rows
   (`MenuFit`).
3. A press outside a `ContextMenuArea` goes only to its parent; the release can click a `TouchArea`
   that never saw the press → `held` flag on receivers (`docs/notes/396`).
4. Picking from a sub-menu doesn't restore key focus → one-tick timer refocus.
5. Tab walks the whole window (no modal subtree) → two zero-size FocusScopes ringing each sheet, Tab
   handled in Rust (`docs/notes/664`).
6. Rounded clip layers don't track `if` children → toggle visibility by property, not `if`, under
   `clip: true` + `border-radius` (`docs/notes/054`).
7. Wrapping `Text` in a `HorizontalLayout` is measured at the row width (`docs/notes/418`).
8. Setting a new `Image` every frame keeps the window dirty forever → set only on change.
9. Slint 1.19 animates scroll-to-focus; distinguish user scrolls by counting inputs.
10. `Flickable` forwards a press immediately when it can't pan.
11. `SLINT_SCALE_FACTOR` conversions after window creation were buggy (fixed upstream; verify).
12. No loops or string functions in .slint → Rust `pure callback`s.
13. Slint 1.19 can't select a GPU twice in one process → re-exec on the next adapter rung.
14. Model updates at 4 Hz: `set_row_data` in place; never swap whole models.

## Risks
| Risk | Mitigation |
|---|---|
| Agents write invalid/awkward Slint | greycard files as worked examples in every brief; kit first; hard screens split into small lanes; compile + snapshot each step |
| Old Tauri updater won't run the new installer | identical identity + template diff (8.1) + real upgrade test (8.7) before tagging |
| Variable-height stacks layout bugs | greycard `Layout` already handles headings/variable rows; UI tests on cross-stack nav |
| Windows WCS profile edge cases (no profile, Advanced Color/HDR on) | sRGB passthrough fallback; detect HDR mode and skip transform |
| Claude quota | `python -I ~/.config/opencode/claude-usage.py` before Phases 1 and 5; DeepSeek takes P*, S4, S5, 7, 8 |
| Lost localStorage prefs | release note; sane defaults |
| Merge conflicts | lanes touch own files + one line each in `app.slint`/`mod.rs`; one integrator |

## Decisions (made by the user 2026-12-08)
- **D1 accent**: Conrod amber (palettes in §1.1).
- **D2 themes**: Charcoal + Grey + Light.
- **D3 Authenticode / SignPath**: later. Not part of this build.
- **D4 dev box**: squareeyes (Linux) for all lanes; Windows-only checks are WINDOWS GATES the
  user runs on the laptop (see runbook §R6).
- **D5 routing**: orchestrator = SubQ (`subq/subq-savant-1.4`); EVERY worker =
  DeepSeek via TokenRouter (`tokenrouter/deepseek/deepseek-v4.1-flash-1017-free`, free tier, as
  many calls as needed); every vision/image-comparison task = SubQ Savant. No Sonnet/Haiku.
  Wherever this plan says "Sonnet", "Haiku", `worker`, `reader` or "Sonnet fallback", read
  DeepSeek. The runbook below is authoritative for who does what.

---
---

# ORCHESTRATOR RUNBOOK (SubQ) — follow step by step

You are the orchestrator. You do NOT write product code. You: set up, spawn DeepSeek lanes with the
briefs below (copy them verbatim, fill `<…>`), merge, run the verify commands, send fix follow-ups,
keep the status file, and stop for the user at the marked STOP points. Everything a worker needs is
in its brief plus `docs/plans/slint-port.md` (this file, copied into the repo in R1).

## R0. Constants

| Name | Value |
|---|---|
| Repo (main checkout) | `/mnt/nvme-1tb/code/src/photo/conrod` (`<repo>` below) |
| Integration branch | `feat/slint-ui` |
| Plan in repo | `docs/plans/slint-port.md` |
| Status file | `docs/plans/slint-status.md` |
| greycard reference | `/tmp/opencode/greycard` (HEAD `0f3e037`) |
| greycard look refs | `/tmp/opencode/gc/{grid,cull,develop,import}.png` |
| Worker model | `tokenrouter/deepseek/deepseek-v4.1-flash-1017-free` (user override 2026-12-08: free TokenRouter DeepSeek, as many calls as needed) — pass as `model` on EVERY subagent call |
| Vision model | `subq/subq-savant-1.4` — use for every image/screenshot/visual comparison task |
| Worker agent type | `general` (edits + shell) |
| Reviewer | DeepSeek for text/diff review; SubQ Savant for PNG comparison — agent `explore`, read-only (snapshot/diff review, parity) |
| Logs | `target/logs/<lane>-*.txt` |
| Snapshots | `target/slint/shots/<lane>/<page>-<state>-<theme>.png` |
| Baselines | `target/slint/baseline/react/`, `target/slint/baseline/greycard/` |
| Build wrapper | every cargo command runs as `nix develop -c <cmd>` once L00 adds `flake.nix` |

Concurrency (squareeyes): at most **3 lanes running at once**, at most **2** of them touching
`crates/conrod-ui` (Slint/wgpu builds are heavy). `conrod-view`-only lanes are light.

## R1. Setup (orchestrator, inline, once)

One command per shell call, workdir `<repo>`:
1. `git status --porcelain` — must be empty. If not, STOP and ask the user.
2. `git switch main`, then `git pull --ff-only` (never push).
3. `git switch -c feat/slint-ui`
4. `mkdir -p docs/plans target/logs target/slint/shots target/slint/baseline/react target/slint/baseline/greycard`
5. `cp /home/kapsikkum/.opencode/plan/conrod-slint-port.md docs/plans/slint-port.md`
6. Write `docs/plans/slint-status.md`: a table `| lane | status | session | branch | commit | notes |`
   with one row per lane id in R3 (status `todo`).
7. `test -d /tmp/opencode/greycard || git clone --depth 1 https://github.com/jessolmstead/greycard /tmp/opencode/greycard`
8. `test -f /tmp/opencode/gc/grid.png || (mkdir -p /tmp/opencode/gc && for f in grid cull develop import; do curl -sSL -o /tmp/opencode/gc/$f.png https://greycard.org/images/$f.png; done)`
9. `git add docs/plans`, then `git commit -m "docs: Slint port plan and status"`
10. Add a "Slint port" section to project memory
    `/home/kapsikkum/.config/opencode/memory/-mnt-nvme-1tb-code-src-photo-conrod.md`: branch,
    plan path, status path, orchestrator SubQ, workers DeepSeek, "never push without asking".

## R2. Running a lane (same procedure for every lane)

1. Its dependencies must be `merged` in the status file.
2. `tools.opencode.worktree_create({ name: "slint-<lane>" })` → `<wt>`.
3. `subagent({ agent: "general", model: "opencode-go/deepseek-v4.1-flash",
   description: "Slint lane <lane>", prompt: COMMON HEADER + LANE BRIEF })`.
4. Status → `running` + session id. Commit the status file.
5. On the report: check every REPORT heading is present and `## Open` is empty → R4.
6. After a successful merge: `tools.opencode.worktree_remove({ directory: "<wt>" })`.

### COMMON HEADER (prepend to every lane brief; fill `<lane>`, `<wt>`, `<repo>`)

```
You are a DeepSeek worker on the Conrod Slint port. Lane: <lane>.
Work ONLY in this git worktree: <wt>. Never touch any other checkout.
FIRST, each as its own shell call with workdir <wt>:
  git switch -c slint/<lane> feat/slint-ui
Every cargo command: prefix with `nix develop <repo> -c env CARGO_TARGET_DIR=<repo>/target/wt-<lane> CARGO_BUILD_JOBS=4`
(conrod-view-only lanes use CARGO_TARGET_DIR=<repo>/target/wt-view). Before L00 has merged there is
no flake: use plain cargo.
Read before coding: the sections of docs/plans/slint-port.md named in your brief, and its §Gotchas.
If your brief names greycard files, read them in /tmp/opencode/greycard FIRST and follow their
pattern. Copied greycard code keeps its GPL-3.0-or-later header plus the line
"// Adapted from greycard <path> @0f3e037".
Slint: version 1.19.x. Check any API you are unsure of with context7 (library /slint-ui/slint) or
https://docs.slint.dev/latest/ before using it.
Rules:
- Stay inside the files your brief lists (plus the new files it asks for). If you must change
  another file, change the minimum and say so under Deviations.
- No placeholders, no TODO stubs, no fake data outside mock.rs. If something cannot be done, stop
  and explain in the report.
- Foreground commands, long timeouts. Redirect long build/test output to
  <repo>/target/logs/<lane>-<step>.txt and read the file.
- Visible strings in .slint go through @tr("...").
- Commit on slint/<lane> only when the done-criteria pass. Never push, never merge.
- Do not end your turn before writing the REPORT.
REPORT (exact headings):
## Done        what works, one line each
## Files       path — what changed
## Commands    each command run + result (pass/fail, counts)
## Tests       before/after counts
## Snapshots   commands used + PNG paths
## Deviations  differences from the brief and why
## Open        unfinished items (must be empty)
## Commit      hash(es) on slint/<lane>
```

## R3. Lane catalogue

Waves show what may run together. Respect R0 concurrency; start lanes in the listed order.

### Wave 0 — environment, baselines, spike

**L00-env** (deps: none)
```
Goal: the repo builds Slint apps on this NixOS host; the Windows target can be checked from Linux.
1. The engine already builds on this host (the user runs it here). Record `rustc -V` and
   `cargo -V` only.
2. Create flake.nix at the repo root (devShells.default only, no packages) with: the Rust toolchain
   (rust-toolchain.toml if present, else stable via rust-overlay or nixpkgs rustc/cargo), pkg-config,
   fontconfig, freetype, libxkbcommon, wayland, vulkan-loader, libGL, xorg.libX11, xorg.libXcursor,
   xorg.libXi, xorg.libXrandr, lcms2, clang, llvmPackages.libclang (export LIBCLANG_PATH),
   cargo-xwin, nodejs_22. Export LD_LIBRARY_PATH for vulkan-loader, libGL, wayland, libxkbcommon and
   the X11 libs. Search /tmp/opencode/greycard (README, docs/, .github/workflows/ci.yml) for its
   Linux packages and include anything missing.
3. In `nix develop -c`: create a throwaway crate target/hello (cargo new) using slint 1.19 with
   features renderer-femtovg-wgpu, unstable-wgpu-30, unstable-winit-030, backend-winit; a window
   that quits after 1 s via slint::Timer. Run it; record result.
4. `nix develop -c cargo xwin check --target x86_64-pc-windows-msvc -p conrod-core`, then the same
   for `-p conrod-engine`. Record pass/fail and the first error.
5. Write docs/dev/slint-env.md: entering the shell, the xwin check command, results of 1-4.
Done: flake.nix + docs/dev/slint-env.md committed; every result in the report.
```

**L01-baseline** (deps: L00 merged)
```
Goal: screenshots of the CURRENT React UI as the content reference.
Load the browser skill first (skill id "browser").
1. In <wt>/frontend: `npm ci`, then start `npm run dev` as a background shell (vite on
   http://localhost:1420).
2. Read frontend/src/lib/devMode.mjs and frontend/src/lib/api.ts for the mock/QA URL params
   (mock=1, dev=1, page, theme, tab, lightroom, splash=hold, wizard=1, empty, whatsnew=0, frames).
3. Viewport 1440x920. For theme in {dark, light} save to
   <repo>/target/slint/baseline/react/<page>-<state>-<theme>.png:
   library; review-grid; review-stacks; review-burst-expanded; review-inspector; viewer-fit;
   viewer-1to1-boxes; compare; scan-running; identify-workers; settings-<each tab>; ai-settings;
   known; benchmark; wizard; splash; empty; whatsnew; shoot-settings; shoot-stats; global-stats;
   export-sheet; identifications; lightroom-import; menu-open; toast.
   Reach click-only states by clicking; note how.
4. `cp /tmp/opencode/gc/*.png <repo>/target/slint/baseline/greycard/`
5. Write <repo>/target/slint/baseline/INDEX.md: every file + how it was reached.
6. Stop the dev server.
Done: files exist (list impossible ones with reasons). Nothing to commit (target/ is ignored);
put "none" under Commit.
```

**L02-spike** (deps: L00 merged; may run with L01)
```
Goal: prove the risky parts on a throwaway crate.
Read: docs/plans/slint-port.md §0, §2.4, §2.5, §2.6, Phase 0 §0C; greycard
crates/greycard-ui/src/cells.rs, grid.rs, panel/browser.rs lines 990-1020, ui/panel/grid.slint
lines 860-920, vendor/README.md, Cargo.toml lines 95-125, crates/greycard-ui/src/display.rs.
Build crates/conrod-ui-spike (add to workspace `members`, NOT `default-members`):
1. Slint 1.19 with greycard's features. Copy greycard's vendor/i-slint-renderer-femtovg into
   <wt>/vendor/ and add the same [patch.crates-io] entry to the root Cargo.toml.
2. Frameless 1440x920 window (no-frame: true), 36 px title strip: press → drag_window(),
   double-click → maximize toggle; 5 px edge TouchAreas → drag_resize_window(dir) via
   i_slint_backend_winit::WinitWindowAccessor, with matching mouse-cursor.
3. Engine: conrod_engine::desktop::Desktop::open(conrod_core::settings::data_root()). `--job <id>`:
   dispatch("review", json!({"job": id})), print frame count + ms. `--dir <folder>` fallback lists
   *.jpg/*.JPG as frames (use it if no album exists on this host).
4. Grid: minimal port of greycard cells.rs + grid.rs; Cells window over all frames; thumb pool
   (cores/2 clamp 2..8) decoding each frame's thumb JPEG (image crate), resized to the 176 px cell,
   SharedPixelBuffer<Rgb8Pixel> → Image::from_rgb8 → set_row_data via upgrade_in_event_loop; only
   window rows hold images; LRU of decoded buffers capped at 256 MB.
5. Enter opens a loupe: full JPEG, F = Fit, Z = 1:1, wheel zoom around the cursor, drag pan; two
   fake detection boxes (white solid 1.5 px) + one amber dashed AF box as Slint elements that
   follow zoom/pan.
6. lcms2: transform decoded pixels from the embedded ICC (or sRGB) to sRGB; time per thumb. Windows
   monitor profile read behind cfg(windows) (MonitorFromWindow → GetMonitorInfoW →
   WcsGetDefaultColorProfile). If L00 showed xwin works:
   `cargo xwin check --target x86_64-pc-windows-msvc -p conrod-ui-spike` must pass.
7. Folder drop: winit DroppedFile via WinitWindowAccessor (or Slint DropArea) → print path.
8. Metrics printed on exit: review ms; peak RSS (VmHWM from /proc/self/status, or
   GetProcessMemoryInfo on Windows); `--fling` scrolls end to end over 5 s and prints rendered
   frames/s; thumb decode ms p50/p95; lcms ms p50.
9. scripts/windows-gate.md: exact PowerShell steps to build + run the spike on the Windows laptop
   and a table for the Phase 0 §0C gates.
Done: runs on Linux (--dir or --job); metrics in the report; xwin result; commit.
```

**STOP R-GATE-0**: post L02's Linux metrics to the user and ask them to run `scripts/windows-gate.md`
on the laptop and paste the numbers. Compare with Phase 0 §0C. Grid or RAM gate fails → stop the
project and tell the user (Tauri fallback). Other fails → follow-up to L02 to fix, then re-gate.

### Wave 1 — foundations (after R-GATE-0)

**L10-core** (deps: gate)
```
Goal: real crates, engine bridge, typed review, capture + UI test harness.
Read: docs/plans/slint-port.md §2, Phase 1 §1A; crates/conrod-app/src/main.rs (all);
crates/conrod-engine/src/desktop.rs lines 330-460 and 890-1180; frontend/src/lib/api.ts;
crates/conrod-ui-spike (from L02); greycard crates/greycard-slint/build.rs,
crates/greycard-ui/src/capture.rs, testing.rs lines 1-140, main.rs lines 120-480.
1. Workspace: add crates/conrod-view (lib) and crates/conrod-ui (bin "Conrod") to members and
   default-members; keep the vendor/ femtovg patch; keep conrod-ui-spike in members (removed by
   L71).
2. Workspace deps per Phase 1 §1A item 1.
3. conrod-ui/build.rs: slint-build on a 256 MB stack thread, with_style("fluent-dark"), compile
   ui/app.slint; winresource icon ../conrod-app/icons/conrod.ico + version info (cfg windows).
4. ui/app.slint: minimal `export component App inherits Window` (no-frame, 1440x920, min 900x620,
   background #0f0f0f until L11's theme lands) with a splash area bound to the Startup global.
   ui/globals.slint: globals App (page id, title, dev flag), Startup, Status, ScanLive,
   IdentifyLive, DeciderLive — fields mirror the JSON the pump receives (read the engine structs that
   serialise them: grep "StartupStatus", "ScanProgress", "IdentifyLive", "DeciderLive" in
   crates/conrod-engine).
5. src/bridge/{mod,real,exec,api,pump}.rs per §2.1. api.rs: one fn per function in
   frontend/src/lib/api.ts (same action strings and camelCase arg names), Value replies for now.
6. Typed review per §2.2 incl. the JSON-equality test (fixture DB built in-test from the store
   schema with a few rows).
7. main.rs startup order per Phase 1 §1A item 3, incl. dev data root + "[DEV]" title copied from
   conrod-app/src/main.rs.
8. CLI flags + src/capture.rs + src/testing.rs per Phase 1 §1A items 5-6. Add
   src/images/mod.rs with `pub static PENDING: AtomicUsize` (L30 increments/decrements it);
   --snapshot waits for PENDING == 0 and 2 idle frames, then window().take_snapshot() → PNG.
9. Tests: `cargo test -p conrod-ui` (harness smoke: window builds, splash found by accessible
   label); `cargo test -p conrod-engine review` (JSON equality).
Done: `cargo run -p conrod-ui -- --mock` opens (empty data until L26);
`--snapshot <repo>/target/slint/shots/L10/splash.png` writes a PNG; tests green; xwin check of
conrod-ui passes (if xwin works). Commit.
```

**L11-theme** (deps: gate; parallel with L10; touches only ui/theme.slint, ui/controls.slint,
ui/icons/, crates/conrod-view/src/contrast.rs + a minimal crates/conrod-view if L10 has not merged —
if both create conrod-view, the merge keeps L10's Cargo.toml and adds `pub mod contrast;`)
```
Goal: theme tokens + first controls.
Read: docs/plans/slint-port.md §1.1, §1.2, Phase 1 §1B; greycard ui/theme.slint (all),
ui/controls.slint lines 1-300 and 2140-2520.
1. ui/theme.slint: Tones struct incl. on-accent, the three palettes from §1.1 verbatim, Theme
   global: in-out property <string> name ("charcoal"|"grey"|"light"), out property <Tones> tones,
   type/space/radius/control/icon/quick scale from §1.1, semantic colours from §1.1, ScrollBars
   and LabelColumn globals like greycard.
2. crates/conrod-view/src/contrast.rs: WCAG luminance + contrast ratio; tests per palette:
   on-accent/accent ≥ 4.5, accent-text/surface ≥ 4.5, text/surface ≥ 7, text-secondary/surface ≥ 4.5.
   If a pair fails, change only that colour in 2 % lightness steps in BOTH the test constants and
   theme.slint; list changes under Deviations.
3. ui/controls.slint part 1: Icon, Button (primary/secondary/ghost/danger, icon+text, 28 px),
   IconButton, SplitButton, Switch, Toggle, Checkbox, Radio, Segmented, TipArea + Tips global + a
   TipLayer component, KeyHint, Spinner, Pill (keep/cull/suggested/no-keeper/pan/soft/neutral/
   accent), Stars (hover preview, click), DecisionPill. Each: accessible-role + accessible-label,
   focus ring (focus-ring tone), Space/Enter activation, disabled state.
4. ui/icons/: Lucide SVGs from https://unpkg.com/lucide-static/icons/<name>.svg for every icon the
   React UI uses (grep frontend/src for "<svg" and icon components; map each to a Lucide name; write
   ui/icons/MAPPING.md); ui/icons/LICENSE with Lucide's ISC text; copy
   crates/conrod-app/icons/conrod-mark.svg to ui/icons/brand-mark.svg.
5. Compile check: scratch crate target/kitcheck (not in the workspace) whose build.rs compiles a
   tiny .slint importing <wt>/crates/conrod-ui/ui/theme.slint and controls.slint, showing one of
   each control. Build it.
Done: contrast tests green; kitcheck builds; commit.
```

**L12-kit** (deps: L10 + L11 merged)
```
Goal: the rest of the controls kit + gallery page.
Read: docs/plans/slint-port.md §1.1, §1.2, Phase 1 §1B, §Gotchas; greycard ui/controls.slint lines
260-1100, 1150-2000, 3320-3712; ui/panel/filter.slint (all); ui/panel/import-sheet.slint (all);
docs/notes/664*, 396*, 054*.
Add (ui/controls.slint or ui/controls/*.slint imported from it): TextField, NumberField/ValueField,
Select (popup list drawn in the sheet layer; up/down/enter/escape; optional "Other…" free-text
item), Slider with value label, RangeSlider, StrictnessSlider (strict/moderate/lenient), Chip
(count, dot, tone, dimmed at 0), ChipRun, FilterBar (wrapping chip rows + 200 px search + range
sliders), ProgressBar, StackedBar, HBar, Section (+ SectionStack; fold state via callback), Tabs,
MenuButton (ContextMenuArea + Menu, MenuFit row cap), Sheet (dim backdrop, closes only when the press
started on the backdrop, Escape closes, two-FocusScope focus ring per greycard §664, radius 10,
title, LabelColumn rows, footer), ConfirmSheet, Toast + ToastHost, Card, EmptyState, ScrollPane +
ScrollBand, DragEdge.
Gallery: ui/panel/kit.slint + src/screens/kit.rs (sample data). For t in charcoal grey light:
`Conrod --page kit --theme $t --snapshot <repo>/target/slint/shots/L12/kit-$t.png`.
Visual self-check: open your PNGs and target/slint/baseline/greycard/{import,grid}.png; list
concrete differences (control height, padding, header style, chip shape, colours) and fix them.
Tests: harness finds every control by accessible label; Sheet backdrop rule; Select keyboard.
Commit.
```

### Wave 2 — conrod-view logic (alongside Wave 1)

Shared P-lane brief (fill the file list from the Phase 2 table row):
```
Goal: port frontend logic to crates/conrod-view with its tests.
Files: <Phase 2 table row>.
For each frontend/src/lib/<name>: create crates/conrod-view/src/<snake_name>.rs, add `pub mod` to
lib.rs. Same functions (snake_case), same behaviour incl. edge cases; null/undefined → Option;
numbers → f64 unless ids/counts (i64/usize). Port every assertion of
frontend/tests/<name>.test.mjs into #[cfg(test)] mod tests in that file. Count test(/it( calls in
the JS and #[test] in Rust; the numbers must match (explain any gap under Deviations).
Use crate::types (lane P1) for payload structs; never redeclare them.
conrod-core may be used (preset policy, settings words, star bands). No slint, no engine.
Run: cargo test -p conrod-view > <repo>/target/logs/<lane>-test.txt 2>&1
Done: all ported tests pass; commit.
```
- **L20-P1** (deps: L10 merged). Row P1.
- **L21-P2, L22-P3, L23-P4** (deps: L20 merged). Rows P2, P3, P4.
- **L24-P5** (deps: L20 merged). Row P5, plus: "Port greycard crates/greycard-ui/src/grid.rs,
  strip.rs, panes.rs, selection.rs and the pure window math of cells.rs WITH their tests; keep the
  GPL headers."

**L26-mock** (deps: L10 + L20 merged)
```
Goal: Rust mock engine for --mock.
Read: frontend/src/lib/mock.ts, mockIngest.ts, mockSeeds.mjs, mockDecider.ts;
crates/conrod-ui/src/bridge/mod.rs.
src/bridge/mock.rs implements EngineApi: same seeds and behaviour as the TS mock for every action
it handles; review() returns the typed payload, --frames N (TS default otherwise); snapshots()
advances scan/identify/decider on a timer thread like mockIngest/mockDecider. Mock images: JPEGs
generated with the image crate into <tmp>/conrod-mock/: one colour per frame id plus its number in
big block digits; thumb 320 px, view 3000x2000; preview/crop paths point there.
Tests: for a fixed seed, 5 actions return the shapes/values the TS mock gives (compute them by
reading the TS code; write the expected values in the test with a comment saying where they come
from).
Done: tests pass; `Conrod --mock --frames 7000 --snapshot …/L26/shell.png` runs; commit.
```

### Wave 3 — images, views, shell (after L12, L20, L24 merged)

**L30-images**
```
Goal: image + colour services.
Read: docs/plans/slint-port.md §2.5, Phase 3 §3A; greycard
crates/greycard-engine/src/worker/thumbpool.rs lines 1-160, crates/greycard-ui/src/panel/browser.rs
lines 990-1040, crates/greycard-viewport/src/render/reduce.rs, crates/greycard-ui/src/display.rs.
Files: src/images/{mod,thumbs,preview,crops,lru}.rs, src/color/{mod,monitor,transform}.rs.
API (exact):
  ThumbService::request(id: i64, path: PathBuf, px: u32, priority: u8, generation: u64)
  ThumbService::cancel_below(generation: u64)
  PreviewService::open(id: i64, on_fit: impl Fn(Image), on_full: impl Fn(Image)); ::prefetch(&[i64])
  CropService::request(det_id: i64, path: PathBuf, px: u32)
  images::PENDING kept accurate.
Windows monitor profile behind cfg(windows) via WCS, re-read on window move / display change;
Linux: sRGB passthrough. Pref `color_manage_previews` (default true).
Tests: LRU eviction, generation cancel, sRGB identity skips the transform, AdobeRGB→sRGB pixel equals
lcms2 direct, reduce factor math. xwin check must pass. Commit.
```
**L31-grid** (deps: L30 merged)
```
Goal: ThumbCell + PhotoGrid.
Read: docs/plans/slint-port.md §2.4, Phase 3 §3B items 1-2; greycard ui/structs.slint lines 150-240,
ui/panel/grid.slint (all), crates/greycard-ui/src/cells.rs, panel/browser.rs lines 960-1100; React
frontend/src/components/PhotoGrid.tsx, FrameChips.tsx, DecisionPill.tsx, Stars.tsx.
Files: ui/panel/thumb-cell.slint, ui/panel/photo-grid.slint, src/models/{rows,cells}.rs,
src/screens/grid_ctl.rs. Layout via conrod_view::grid, selection via conrod_view::selection, thumbs
via ThumbService; keyboard nav (arrows, Home/End, PgUp/PgDn, Shift extends), reveal, Ctrl+wheel cell
size steps, hover affordances (stars + keep/cull on hover).
Demo: `--page grid-demo` on mock frames. Snapshots grid-demo in charcoal and light.
UI tests: arrows move focus; Shift range selects; reveal scrolls the focused cell into view.
Commit.
```
**L32-stacks** (deps: L31 merged)
```
Goal: StackGrid.
Read: Phase 3 §3B item 3 (implement every rule in it verbatim); React
frontend/src/components/StackGrid.tsx, lib/stacks.mjs; greycard crates/greycard-ui/src/grid.rs
lines 530-760 (Layout).
Files: ui/panel/stack-grid.slint, src/screens/stacks_ctl.rs (+ models as needed).
Demo `--page stacks-demo`; snapshots collapsed + expanded, charcoal and light; one UI test per
cross-stack rule. Commit.
```
**L33-strip-loupe** (deps: L30 merged; parallel with L31)
```
Goal: Filmstrip + Loupe.
Read: Phase 3 §3B items 4-5 (implement all of it); greycard crates/greycard-ui/src/strip.rs,
zoom.rs, ui/panel/strip.slint, ui/panel/viewport.slint lines 96-470 and 1290-1360; React
frontend/src/components/Media.tsx, ZoomImage.tsx, BurstFilmstrip.tsx, lib/zoom.mjs,
screens/Viewer.tsx lines 41-64.
Files: ui/panel/{filmstrip,loupe}.slint, src/screens/loupe_ctl.rs.
Demo `--page loupe-demo`; snapshots Fit and 1:1 with boxes (charcoal); tests: zoom-to-cursor keeps
the point under the cursor, pan clamp, Fit never enlarges. Commit.
```
**L34-shell** (deps: L12 merged; parallel with L30-L33)
```
Goal: app shell.
Read: Phase 4 items 1-9 (implement all), §1.2, §Gotchas; React frontend/src/App.tsx,
components/TitleBar.tsx, state/useHotkeys.ts, lib/hotkeyScope.mjs, state/toast.tsx,
state/useStartup.ts, state/useWizard.ts, state/useWhatsNew.ts, components/WhatsNewSheet.tsx,
components/DevStatus.tsx; greycard ui/app.slint lines 60-120, 3300-3460, 4280-4320, 6800-6845,
crates/greycard-ui/src/panes.rs, docs/notes/664*.
Files: ui/app.slint (structure), ui/panel/{titlebar,panes,splash,whats-new,dev-status}.slint,
src/{navigation,hotkeys,prefs}.rs, src/shell/chrome.rs, src/screens/sheets.rs (sheet stack), toasts.
In ui/app.slint leave one property-switched slot per page id, each with a single marker line
`// PAGE:<id>` (ids: library, review, loupe, compare, scan, identify, known, benchmark) and
one `// SHEET:<id>` marker per sheet id (import, export, shoot-settings, shoot-stats,
global-stats, identifications, lightroom-import, settings, wizard, whats-new, confirm). Later lanes
only replace their own marker line.
Snapshots: shell in charcoal/grey/light. UI tests: text field focused → P/X ignored; F6/F7/F8/Tab
pane toggles; Escape closes the top sheet. Commit.
```

### Wave 4 — screens (after Wave 3 merged; small lanes)

Shared S-lane brief (fill from the table):
```
Goal: implement <Items> from docs/plans/slint-port.md Phase 5 (<section>) exactly, incl. every
"must-have" bullet that belongs to these items.
Read first: React <React sources>; greycard <greycard refs>; plan §1.2, §1.3, §Gotchas.
Your files: <Files>. Replace only your own `// PAGE:<id>` or `// SHEET:<id>` marker line in
ui/app.slint and add one `mod` line to src/screens/mod.rs.
Use only kit controls (ui/controls.slint); add a kit control only if missing, in controls.slint,
and list it under Deviations.
For the engine calls you use, replace serde_json::Value replies with conrod_view::types structs.
Every keyboard path in your React sources must work: write one UI test per path.
Snapshots: <pages> in charcoal, grey, light with --mock, to <repo>/target/slint/shots/<lane>/.
Compare them with target/slint/baseline/react/ (content must match) and greycard refs (look);
fix differences before committing.
```

| Lane | Deps | Items | React sources | greycard refs | Files |
|---|---|---|---|---|---|
| L40-review-top | W3 | S1 top bar, pipeline stepper, Identify split, Manage shoot menu, filter bar (chips w/ counts, search 200 px, `Car +N`) | screens/Review.tsx (toolbar/stepper), components/Facets.tsx, MenuDropdown.tsx, lib/facets.mjs, workflow.mjs | ui/panel/filter.slint | ui/panel/review-top.slint, src/screens/review_top.rs |
| L41-review-body | L40 | S1 grid/stacks wiring, P X Del U B Shift+B, one undo step per bulk action, next undecided, auto-advance + cross-stacks toggles, reviewed counter, cover edges, "No 4★+" | screens/Review.tsx (body), state/useReview.ts, lib/undo.mjs, decisions.mjs, review.ts | — | ui/panel/review.slint, src/screens/review.rs |
| L42-inspector | L41 | S1 Inspector sections FRAME/CULL/SHARPNESS/COMPOSITION/SUBJECTS/TASTE | components/Inspector.tsx, lib/shot.mjs, composition.mjs, subjects.mjs, taste.mjs | ui/panel/meta*.slint, Section use in ui/panel/edit.slint | ui/panel/inspector.slint, src/screens/inspector.rs |
| L43-detections | L41 | S1 DetectionsTable: Cells-virtualized, sortable, editable via EditDetection, crop thumbs | components/DetectionsTable.tsx | cells.rs pattern | ui/panel/detections.slint, src/screens/detections.rs |
| L44-review-sheets | L41 | S1 sheets: Shoot settings (GroupingFields, WorkflowSettings, StageHolds, PresetPolicy), Shoot stats, Export, Identifications, rerun stages, Lightroom export | components/ShootSettingsModal.tsx, GroupingFields.tsx, WorkflowSettings.tsx, StageHolds.tsx, PresetPolicy.tsx, ShootStatsModal.tsx, ExportSheet.tsx, Identifications.tsx, lib/shotStats.mjs, rerun.mjs | ui/panel/import-sheet.slint, settings-sheet.slint | ui/panel/review-sheets/*.slint, src/screens/review_sheets.rs |
| L45-loupe-compare | W3 | S2 Loupe page + Compare | screens/Viewer.tsx, Compare.tsx | crates/greycard-ui/src/zoom.rs (tiles) | ui/panel/{loupe-page,compare}.slint, src/screens/{viewer,compare}.rs |
| L46-import | W3 | S3 Import sheet | screens/Import.tsx, Ingest.tsx (import parts), components/ShootTypeSelect.tsx, StrictnessSlider.tsx, LightroomImport.tsx, lib/ingest.mjs | ui/panel/import-sheet.slint | ui/panel/import.slint, src/screens/import.rs |
| L47-scan | L46 | S3 Scan page: ingest lane, flowchart, workers, holds, pause/resume/stop | screens/Scan.tsx, Ingest.tsx, components/IngestLane.tsx, FlowNode.tsx, WorkerPanel.tsx, StageHolds.tsx, state/useScanProgress.ts, useScanStatus.ts, lib/scan.mjs, runSnapshot.mjs, stageState.mjs | ui/panel/job-card.slint | ui/panel/scan.slint, src/screens/scan.rs |
| L48-identify | L47 | S3 Identify page + Decider lane | screens/Identify.tsx, components/IdentifyParts.tsx, IdentifyConcurrency.tsx, DeciderLane.tsx, state/useIdentifyProgress.ts, useDeciderProgress.ts, lib/identifyFlow.mjs, decider.mjs | — | ui/panel/identify.slint, src/screens/identify.rs |
| L49-library | W3 | S4 Library + Global stats | screens/Library.tsx, components/GlobalStatsModal.tsx, lib/library.mjs, globalStats.mjs | ui/panel/grid.slint (folder tiles) | ui/panel/library.slint, src/screens/library.rs |
| L50-known-bench | W3 | S4 Known + Benchmark | screens/Known.tsx, Benchmark.tsx | — | ui/panel/{known,benchmark}.slint, src/screens/{known,benchmark}.rs |
| L51-settings | W3 | S5 Settings sheet frame, general fields, Display section, Maintenance (confirm sheets) | screens/Settings.tsx, components/SettingsFields.tsx, Maintenance.tsx, lib/settings.mjs | ui/panel/settings-sheet.slint | ui/panel/settings/*.slint, src/screens/settings.rs |
| L52-ai-settings | L51 | S5 AI settings card | screens/AiSettingsCard.tsx, lib/aiCard.mjs, vision.mjs, vlm.ts | ui/panel/settings-sheet.slint | ui/panel/settings/ai.slint, src/screens/ai_settings.rs |
| L53-wizard-lr | L51 | S5 Setup wizard, Lightroom bridge, About | components/SetupWizard.tsx, LightroomBridge.tsx, lib/wizard.mjs, lightroom.mjs, lightroomPlugin.mjs | — | ui/panel/{wizard,lightroom,about}.slint, src/screens/{wizard,lightroom}.rs |

Order (max 3 at once, max 2 compiling): L49, L45, L40 → L51, L46, L41 → L50, L47, L42 →
L52, L48, L43 → L53, L44.

### Wave 5 — OS + updater (parallel with Wave 4)

**L60-os** (deps: L34 merged)
```
Goal: OS integration.
Read: Phase 7 items 1-8 (implement all); crates/conrod-app/src/main.rs (tray, taskbar,
single-instance parts).
Files: src/shell/{single_instance,tray,taskbar,drop,open,dialogs}.rs; resource path change (find
with `grep -rn "lightroom-plugin\|resource_dir\|ConrodBridge" crates/`).
Windows code behind cfg(windows); tray, drop and dialogs also work on Linux.
xwin check must pass. Append steps for single instance, tray tooltip during a scan, taskbar progress
and folder drop to scripts/windows-gate.md. Commit.
```
**L61-updater** (deps: L10 merged; UI part needs L51 merged — do the Rust/packaging part first, then
the UI part once L51 is merged)
```
Goal: Slint replacement for Tauri's updater + installer.
Read: Phase 8 items 1-7 (implement 1-6, document 7); crates/conrod-app/tauri.conf.json;
scripts/latest-json.mjs; .github/workflows/release.yml; .github/workflows/check.yml;
https://docs.rs/cargo-packager/latest/ ; https://docs.rs/cargo-packager-updater/latest/ .
1. [package.metadata.packager] in crates/conrod-ui/Cargo.toml: product-name "Conrod", identifier
   "com.kapsikkum.conrod", publisher "kapsikkum", icons ["../conrod-app/icons/conrod.ico"],
   license-file "../../LICENSE", resources = the same two entries as tauri.conf.json (resources/ and
   ../../lightroom-plugin/ConrodBridge.lrplugin → lightroom-plugin/ConrodBridge.lrplugin), formats
   ["nsis"], nsis install mode currentUser, binaries [Conrod].
2. Get Tauri's NSIS template for the tauri version in Cargo.lock (tauri-apps/tauri,
   crates/tauri-bundler/src/bundle/windows/nsis/installer.nsi at that tag) and cargo-packager's
   (crabnebula-dev/cargo-packager, crates/packager/src/package/nsis/installer.nsi). Diff: install dir,
   uninstall registry key, Software\<publisher>\<product> key, /UPDATE /P /R /NS handling, shortcut
   names, relaunch after update. Summary → docs/dev/installer-compat.md. Anything different → custom
   template packaging/windows/installer.nsi (start from cargo-packager's; change only those parts)
   referenced from the packager config.
3. Ship the same ONNX Runtime/DirectML DLLs as today (find them: grep release.yml and
   crates/conrod-app + build scripts for onnxruntime, DirectML, .dll).
4. scripts/latest-json.mjs: add "format": "nsis" to the platform object; keep both keys.
5. src/update/{mod,check,install}.rs with cargo-packager-updater: endpoints = the updater URLs in
   tauri.conf.json and release.yml (stable latest.json, beta beta.json), pubkey from
   tauri.conf.json, WindowsUpdateInstallMode::Passive. Daily check at launch (prefs `update_check`
   default true, `update_checked_at`), Check now, download progress → UpdateState global, confirm
   sheet when a scan/identify runs, `portable` marker file next to the exe disables install and
   shows a Download link instead.
6. UI (after L51 merged): ui/panel/settings/updates.slint (channel, auto-check, Check now, progress,
   Install and restart), left-pane notice, toast; replace the `// SHEET`/section hook L51 left.
7. Workflows: add Slint jobs to release.yml/check.yml behind `if: ${{ vars.SLINT_RELEASE == '1' }}`
   (build conrod-ui, `cargo packager --release -f nsis`, sign with the TAURI_SIGNING_* secrets via
   `cargo packager signer sign`, portable zip, SHA256SUMS, manifest, publish). Keep Tauri jobs; L71
   removes them. Keep the ort-sys OUT_DIR workaround.
8. Tests: manifest parse incl. format, version compare, portable detection.
9. scripts/windows-gate.md: add the upgrade test (current Tauri release → test build via beta channel; Slint →
   Slint update) as exact steps.
xwin check must pass. Commit.
```

### Wave 6 — QA + cutover

**L70-parity** (deps: all of Waves 4-5 merged; agent `explore`, read-only)
```
Build a parity checklist: for every React screen, component, hotkey and api.ts call, find the Slint
equivalent (file:line) or mark MISSING. Sources: frontend/src/**, crates/conrod-ui/**, plan Phase 5.
Then compare every PNG under target/slint/shots/** with the React baseline of the same page and the
greycard refs; list concrete content/visual differences per page.
Write no files. Return markdown tables: item | React file:line | Slint file:line |
status (OK/MISSING/DIFFERENT) | note.
```
Orchestrator: each MISSING/DIFFERENT → follow-up to the owning lane's session (or a new `<lane>b`
lane if that worktree is gone). Re-run L70 until clean.

**STOP R-GATE-1 (user, Windows)**: ask the user to run all of `scripts/windows-gate.md` (Phase 9
item 3 perf table, chrome, drop, tray, taskbar, colour, HiDPI, upgrade test). Paste results into
the status file. Fix through lanes; re-gate.

**L71-cutover** (deps: R-GATE-1 passed)
```
Phase 9 item 6 in full: remove crates/conrod-app, crates/conrod-ui-spike, frontend/, root npm files,
tauri configs/capabilities; update workspace members; delete the Tauri CI jobs and drop the
SLINT_RELEASE condition; README + docs (Windows build, NixOS shell, architecture, --mock,
--snapshot, greycard + Lucide credits); bump the workspace version to the next release above 1.0.5.
Run `cargo test --workspace > <repo>/target/logs/L71-test.txt 2>&1` and
`cargo build -p conrod-ui --release`. Commit.
```

**STOP R-GATE-2**: ask the user before any push or tag. On approval: push `feat/slint-ui`, open the
PR (use the repo's PR template if present), after merge tag the next release `v1.0.6`, check the release assets
and `latest.json`, update project memory.

## R4. Merge + verify (after each lane reports)

Main checkout on `feat/slint-ui`, one command per shell call:
1. `git merge --no-ff slint/<lane> -m "merge lane <lane>"`.
   Conflicts only in marker lines of `ui/app.slint`, `src/screens/mod.rs`, `Cargo.toml`
   members/deps, `crates/conrod-view/src/lib.rs` → keep both sides' lines. Any other conflict →
   `git merge --abort`, follow-up to the lane: "rebase slint/<lane> onto feat/slint-ui, resolve,
   re-run your tests, report".
2. `nix develop -c cargo test -p conrod-view > target/logs/merge-<lane>-view.txt 2>&1` (read the tail).
3. If conrod-ui changed: `nix develop -c cargo build -p conrod-ui --release > target/logs/merge-<lane>-build.txt 2>&1`,
   then `nix develop -c cargo test -p conrod-ui > target/logs/merge-<lane>-ui.txt 2>&1`.
4. If the lane made snapshots: re-run its snapshot commands (from its report) on the merged tree,
   then spawn the reviewer (`explore`, DeepSeek): "Compare <new PNGs> with <baseline PNGs>. List
   concrete differences: missing elements, wrong text, colours or density off vs the greycard refs.
   Give locations; no general opinions." Send real differences back to the lane.
5. If Windows code changed: `nix develop -c cargo xwin check --target x86_64-pc-windows-msvc -p conrod-ui`.
6. Any failure: `git log -1 --format=%s`; only if it reads `merge lane <lane>`, run
   `git reset --hard HEAD~1`; send the failing log tail to the lane session.
7. Status row → `merged` + commit hash; commit the status file.

## R5. Failure handling

- Missing REPORT headings → "Your REPORT is missing <headings>; complete it."
- A lane fails or loops twice on the same item → split it (one component or one function per brief)
  into a fresh lane `<lane>b` from `feat/slint-ui`. Partial work is merged only if its tests pass.
  Never hand work to a non-DeepSeek model (decision D5). Third failure → STOP and ask the user.
- Keep follow-ups under ~40 lines; point at paths instead of pasting code (DeepSeek stalls on huge
  prompts).
- opencode-go quota/balance errors → STOP, tell the user, record session ids to resume.
- Never run two conrod-ui builds in the main checkout at once. Never start a lane whose deps are not
  merged.
- Never push, tag, or delete branches other than merged `slint/*` branches without asking.

## R6. Windows gates (user runs on the laptop)

`scripts/windows-gate.md` (started by L02, extended by L60/L61) holds copy-paste PowerShell blocks:
fetch `feat/slint-ui`, `cargo build -p conrod-ui --release`, run against the real data root, and a
table to fill: grid fps, RAM (Task Manager private working set), review open ms, startup ms, chrome
drag/resize/snap/maximize, folder drop, single instance, tray tooltip during a scan, taskbar
progress, colour transform on/off on a wide-gamut JPEG, HiDPI 125/150 %, upgrade current Tauri release → test
build, Slint → Slint update. R-GATE-0 runs the spike part, R-GATE-1 everything.

## R7. Timeline target

Day 1: R1, L00, L01 + L02, R-GATE-0. Day 2: L10 + L11, L20, then L12, L21–L24, L26.
Day 3: L30, L34, L31 + L33, L32. Days 4–5: Wave 4, L60, L61. Day 6: L70 loop, R-GATE-1.
Day 7: L71, R-GATE-2.

## Addendum 2026-12-08: drift from the 1.0.5 tree (read-only audit)
The plan was written against beta.8; the tree is now 1.0.5. Apply these when running lanes:
- **P2**: `review.mjs` lives at `frontend/src/review.mjs` (not `lib/`); its test is
  `tests/burst-top3.test.mjs` (tests `burstTopRanks`).
- **New lib modules with no P row** - port them like their P row:
  - P1: `i18n.mjs` (`t/tx`; `types.ts` imports it)
  - P2: `entryCheck.mjs`
  - P3: `progressWords.mjs`, `engineText.mjs`
  - L26: `mockPaths.mjs`
  - L33: `filmstrip.mjs`
  - L34: `activityError.mjs`, `layout.mjs`, `prefetch.mjs`
  - L40/L41: `bulk.mjs`, `cullQueue.mjs`, `gridGuard.mjs`, `sideFilters.mjs`
  - L42: `inspector.mjs`
  - L45: `comparePanes.mjs`
  - L46: `importSheet.mjs`
  - L51: `updates.mjs`
  - L52: `modelSize.mjs`, `modelUpdates.mjs`
- **New components**: `ActivityBlock` -> L34; `DeveloperModels`, `ModelSizeChoice`,
  `ModelUpdates` -> L52; `Filmstrip` -> L33; `PanelResizer` -> L34. `ShellSlots`, `Sidebar`,
  `SideSection`, `ReviewSidebar` are superseded by the `// PAGE:`/`// SHEET:` marker scheme and
  §1.3 pane sections - no lane.
- **New state hooks**: `useIdle`, `useLayout`, `useLocale` -> L34; `usePresetPolicy` -> L44.
- **API surface**: `crates/conrod-engine/src/commands.rs` has 90 variants (was 85); `api.ts` has
  50 methods / 49 actions, and 35 more actions are called via raw `call()` in `frontend/src/**`.
  L10's `bridge/api.rs` must cover `api.ts` plus those raw call sites (grep `call(`); owning lanes
  replace `Value` replies with typed structs.
- **i18n**: the React app has 8 locales. The plan keeps English only via `@tr`. Do not port the
  locales now; every visible string still goes through `@tr` so a catalogue can be added later.
  Raise this at R-GATE-1.
- **presetPolicies.mjs** is still generated by `crates/conrod-core/src/profile.rs:2086` with the
  frontend path hardcoded: L71 cutover must update or remove that generator path.
