# Slint port screen lanes · index

Docs for Phase 5 screen lanes (L31–L53). Each file has: React sources with line ranges, element
inventory, behaviour + IPC, navigation, baseline PNGs, lane split advice, dependencies and gaps.
Reference: `docs/plans/slint-port.md` (lane table 1142-1160), `docs/plans/slint-nav-parity.md`.

| Lane | Doc | Baseline PNGs | Proposed split | Main gaps |
|---|---|---|---|---|
| L31-grid | `L31-grid.md` | review-grid, review-inspector | L31a grid shell (models/rows+cells, ScrollPane, controller) / L31b ThumbCell | Thumb path has no api fn; CELL_STEPS not ported; no grid key handler (keys in useHotkeys) |
| L32-stacks | `L32-stacks.md` | review-stacks, review-burst-expanded | L32a stack grid/cards / L32b expanded drawer + burst strip | BurstFilmstrip owned by L33 but imported here; expanded height measured from DOM; title tooltips need TipArea |
| L33-strip-loupe | `L33-strip-loupe.md` | viewer-fit, viewer-1to1-boxes, compare | L33a Filmstrip / L33b Loupe viewport | filmstrip.mjs partly unported; useIdle is L34's; preview path no api fn; LoadableImage states missing; getCategory comes from L43 |
| L40-review-top | `L40-review-top.md` | review-grid, review-inspector, menu-open | L40a toolbar + stepper / L40b decide strip + filter sections | sideFilters.mjs unported; anchoredMenu not ported; plan's filter bar conflicts with React Facets; rename uses window.prompt |
| L41-review-body | `L41-review-body.md` | review-grid, review-stacks, review-burst-expanded, toast | L41a model/command loop / L41b grid wiring + view switch | bulk, cullQueue, gridGuard, sideFilters unported; useReview is a hook with optimistic state; mark is per-frame (no batch endpoint) |
| L42-inspector | `L42-inspector.md` | review-inspector | L42a head/decide/Photo / L42b Subjects + Burst | inspector.mjs has no conrod-view module; describe_image missing from api.rs; depends on L43 getCategory |
| L43-detections | `L43-detections.md` | review-inspector (Subjects tab) | L43a header/tabs/cards / L43b drawer + edit | Plan says Cells-virtualized but React renders all; crop via asset(); ATTRIBUTE_KEYS has no shared constant |
| L44-review-sheets | `L44-review-sheets.md` | shoot-settings, shoot-stats, export-sheet, identifications, lightroom-import | L44a Shoot settings / L44b stats + export + identifications + Lightroom import | shoot_stats, lightroom_export/pending/import missing in api.rs; WorkflowSettings shared with L51; usePresetPolicy hook unported |
| L45-loupe-compare | `L45-loupe-compare.md` | viewer-fit, viewer-1to1-boxes, compare | L45a Loupe page / L45b Compare | comparePanes.mjs unported; useIdle is L34's; preview hooks unported; pane count in localStorage |
| L46-import | `L46-import.md` | import-sheet, import-sheet-advanced | L46a frame + main fields / L46b advanced block | import_entries missing in api.rs; importSheet.mjs unported; FilePick needs rfd; drop is L34/L60 |
| L47-scan | `L47-scan.md` | scan-running, scan-queued, scan-stopped, scan-done, menu-open, toast | L47a notices/hero/progress / L47b flowchart / L47c workers + worker panel | useScanProgress/useScanStatus unported; frame thumbs via asset(); surface was `any`; decider lane shared with L48 |
| L48-identify | `L48-identify.md` | identify-workers, ai-settings, menu-open | L48a hero + lanes / L48b detail + decider + concurrency | useIdentifyProgress/useDeciderProgress unported; preview path no api fn; detail card shared with L47; vision action spans L34/L52 |
| L49-library | `L49-library.md` | library, empty, global-stats, confirm-dialog | L49a Library page / L49b Global stats | cover missing in api.rs; cover images need an image service; window.prompt rename; Distribution shared with L44 |
| L50-known-bench | `L50-known-bench.md` | known, benchmark | L50a Known / L50b Benchmark | No conrod-view port for either page; import_known, export_known, bench_pick, bench_run, describe_image missing; truth in localStorage; CSV dialogs |
| L51-settings | `L51-settings.md` | settings-culling/new-imports/photo-reading/files/lightroom/maintenance/about/advanced | L51a frame/nav/rows/save bar / L51b Maintenance + About/updates + Advanced hosts | updates.mjs unported; cache_info/cache_clear missing; Tauri updater/opener/version APIs; Display section is new; overlaps L52/L53/L50 |
| L52-ai-settings | `L52-ai-settings.md` | ai-settings, settings-photo-reading, settings-advanced | L52a plain view + built-in card / L52b advanced services + concurrency | Controller (polling/install tracking) unported; modelSize/modelUpdates unported; describe_image missing; anchoredMenu not ported |
| L53-wizard-lr | `L53-wizard-lr.md` | wizard, settings-lightroom, settings-about, lightroom-import | L53a Setup wizard / L53b Lightroom bridge + About | lightroom plugin commands missing in api.rs; updater card is Tauri-only; window.confirm; About owned by L51 and L53; lightroom.mjs shared with L44/L46 |

## Cross-lane blocks

- **Shared components with two owners**: BurstFilmstrip (L32/L33), IdentifyDetail + FrameDetail
  (L47/L48), WorkflowSettings (L44/L51), Distribution (L44/L49), About (L51/L53), `getCategory`
  (L43 consumed by L33/L42/L45), `ZoomImage` (L33/L45).
- **No baseline PNG**: none for L31–L53 after G3-baselines (2026-12-08) captured the Import sheet
  (`import-sheet-*`, `import-sheet-advanced-*`), the queued/stopped/done Scan notices
  (`scan-queued-*`, `scan-stopped-*`, `scan-done-*`) and `confirm-dialog-*`.
- **Asset URLs**: React `asset()` (Tauri asset protocol) everywhere → L30 image services; no
  `api.rs` function exposes thumb/preview/crop paths.
- **Tauri-only APIs**: updater/relaunch, openPath/openUrl, getVersion, window.prompt/confirm,
  hidden file inputs, CSV downloads.
- **Structure conflicts with the plan** (React is the parity bar per nav-parity §8): filter bar vs
  Facets, Settings sheet vs page, Loupe/Compare pages vs ReviewView, F6/F7/F8 assignment, page
  segmented in title bar, pane widths/heights. Each lane doc repeats the one that touches it.

## Orchestrator decisions (2026-12-08)

Ownership of shared pieces (one owner builds it, the other lane imports it):
- BurstFilmstrip, ZoomImage-equivalent, idle timer (`useIdle` -> `crates/conrod-ui/src/idle.rs`): **L33**.
- IdentifyDetail + FrameDetail: **L47** (L48 imports).
- WorkflowSettings: **L44** (L51 imports). Distribution: **L44** (L49 imports).
- About page: **L51** (L53 owns only the Lightroom bridge + wizard).
- `getCategory` and every other missing pure module: ported into conrod-view by **G1a/G1b** before
  the screen lanes start.
Foundation lanes added before Wave 4:
- **G1a-view-ports** / **G1b-view-ports**: the missing frontend/src/lib/*.mjs modules (list in the gap
  table) into crates/conrod-view with their tests.
- **G2-bridge**: every command any React file calls via `call()`/`invoke()` (not only api.ts),
  in api.rs + real.rs + mock.rs, plus thumb/preview/crop path accessors; an inventory test.
- **G3-baselines**: missing React baselines (Import sheet, Scan queued/stopped/done notices, others
  the lane docs flag).
- Tauri-only APIs (open path/url, version, prompt/confirm -> ConfirmSheet/Prompt sheet, file
  dialogs via rfd, CSV save, updater) go to **L60-os** (updater core already in L61).
Every Wave 4 lane uses its split advice (a/b/c sub-lanes) by default.

## Engine handoff (2026-12-08, from the backend/classifier agent's memory note)

`feat/scan-focus-106` is merged into feat/slint-ui at 665558e (vehicle classifier, 1.0.6/1.0.7, the
React min-window fixes). Re-merge it whenever it moves (the capability registry is still in
progress there). The backend agent does no UI work; these are UI requirements for the lanes:

- **Min window**: 900x620 (tauri.conf.json). Every screen must stay usable and readable at the
  minimum; the engine agent tested 1411x793 and 862x594. React min-window fixes on that branch
  (3c7a98e, 697d342, 9cc2062, 039594f, 31e7e4f, a2596b7, faf3a13, c39e43b) are spec: wrapped hint
  bar keeps its bottom row in the window; loupe zoom tools and stage toggles do not collide. Each
  screen lane adds a `--size 900x620` snapshot to its done-criteria.
- **L42-inspector**: the `Classifier: <label> · <pct>%` line (Inspector.tsx:176-180, with its
  tooltip) above the Details block, only when `facts.classifier` is present (engine sends it only
  when the classifier's make agrees). Readable at the min window.
- **Presets (L44, L51, L53 wizard, any preset picker)**: list ONLY enabled presets from the backend
  (planned `capabilities::enabled_presets(&Settings)`, `Settings.preset_overrides`), never
  `ShootPreset::ALL` or a hardcoded list; keep an `enabled` flag per entry. 13 vehicle presets
  enabled by default; albums with a now-disabled preset still open and show their preset.
- **Number fields** (race numbers anywhere: inspector edit, detections edit, filters): accept letters
  too (C151, 103F), not digits-only.
- **Model status/sizes (L52, L51 maintenance)**: read model names/sizes from the head JSON / the
  models_status rows; never hardcode ONNX file names.
- **Per-read availability**: show which reads (make/model, number, colour, plate, sponsor) are
  available from the capability table when it lands, not assumed.
