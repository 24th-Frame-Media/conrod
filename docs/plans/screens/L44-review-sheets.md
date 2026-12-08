# L44-review-sheets · Shoot settings, Shoot stats, Export, Identifications, Lightroom import, rerun stages

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Shoot settings sheet | `frontend/src/components/ShootSettingsModal.tsx` | 1-284 (fields 158-282) |
| Grouping controls | `frontend/src/components/GroupingFields.tsx` | 1-127 (`GroupingFields` 53-108, `PauseInput` 110-127) |
| Identify workflow order/parallel | `frontend/src/components/WorkflowSettings.tsx` | 1-204 |
| Parked/skipped stages | `frontend/src/components/StageHolds.tsx` | 1-78 |
| Shoot policy checklist | `frontend/src/components/PresetPolicy.tsx` | 1-75 |
| Shoot statistics sheet | `frontend/src/components/ShootStatsModal.tsx` | 1-241 (`Distribution` 22-37) |
| Export sheet | `frontend/src/components/ExportSheet.tsx` | 1-130 |
| Identifications sheet | `frontend/src/components/Identifications.tsx` | 1-122 |
| Lightroom import sheet | `frontend/src/components/LightroomImport.tsx` | 1-150 |
| Save sequence / rerun menu | `frontend/src/screens/Review.tsx` | 713-816, 1156-1228 |
| Stats words | `frontend/src/lib/shotStats.mjs` | 1-291 |
| Rerun words | `frontend/src/lib/rerun.mjs` | 1-78 |
| Policy hook | `frontend/src/state/usePresetPolicy.ts` | |
| CSS | `frontend/src/styles/screens.css` | 2182-2225, 2236-2241, 2723-2736, 2743 |
| CSS | `frontend/src/styles/workflow.css` | 3-53 |

## 2. Element inventory (visual order)

**Shoot settings** (`ShootSettingsModal.tsx:158-282`): close X (`Close`), `h2 Shoot Settings`,
lede `Customize processing for “{album}”`. Body:
1. `Type of shoot` → `ShootTypeSelect`; `PresetPolicy` (`For {type}, Conrod will`; `Look for`, `Read`
   lists; `Moments` detect/rank switches; `More ({count})` fold for blocked rows; notes line).
2. `Blur strictness` select (Critical/Strict/Moderate/Lenient, `(shoot type default)` suffix) + hint.
3. `Identify` scope select + hint.
4. `Moment confidence` number 0.5–1 step .05 + hint.
5. `Identify steps`: OCR checkbox `Read plates, numbers and text (OCR)`, vision checkbox `Read each
   subject with the vision model` + album vision hint.
6. `Action and grouping`: `Read action and atmosphere`, `Group vehicles` (subject words).
7. `GroupingFields`: `Stacking` title; `Stack photos`; note when off; `Sensitivity` select (Off,
   Gentle, Normal, Eager + hint), `Pause` number seconds (0–10), `Keep pans together`,
   `Join look-alike bursts`, `Anchor on the focus area`.
8. Error line (`role=alert`), footer `Cancel` / `Save Shoot Settings` (`Saving…`).

**Shoot statistics** (`ShootStatsModal.tsx:93-239`): X, `h2 Shoot statistics`, lede `For “{album}”`
or `This shoot`; loading `Reading shot data…`; error `Shot statistics could not be read.`; hero
tiles; `Gear` (cameras, `Lenses` with `Most used`), `Exposure` (tiles, `f-stops` / `Shutters`
distributions, chips), `Quality` (stacked bar `aria-label="Subject sharpness"`, legend, mini stats,
AF chips); empty `No shot data in this shoot yet.`; backfill `Read shot data for N frames.`

**Export** (`ExportSheet.tsx:69-128`): X, `h2 Export`, lede `Write what you decided about “{album}”
next to the files, so Lightroom reads it.`; counts line (`exportLine`), rule (`exportRule`),
destination block `XMP sidecars next to the originals` + explanation; `Dry run` checkbox; Lightroom
hint; `Lightroom` subhead; `Send verdicts to Lightroom` / `Sending…` / `Send again`, result line or
error; footer `Cancel` + `Check what would be written` / `Export`.

**Identifications** (`Identifications.tsx:74-120`): X, `h2 Identifications`, lede `What Conrod read
on “{album}”` + `· still identifying, this list updates itself`; bar counts `{unreviewed} to review
· {accepted} accepted · {read} read` (+ `· showing {n}`), `Needs a look` checkbox, `Refresh`,
`Accept N selected`; list rows (checkbox `Select {photo}`, crop/frame thumb, file name + summary,
confidence %, `Accepted`/`New`, `Accept`); empty states.

**Lightroom import** (`LightroomImport.tsx:86-148`): X, `h2 Import from Lightroom`, lede; `Waiting in
the bridge` (`Looking for packages…`, package rows name + line, `In Lightroom: Library → Plug-in
Extras → Send flags to Conrod`, pending line); `Read my Lightroom catalog (.lrcat)` input +
`Read catalog`; result counts + percent; error; footer `Cancel`/`Done` + `Import N packages` /
`Reading…`.

**Rerun stages**: in the stepper menu (L40) and the Shoot menu: `Run one step again` header +
`Detect`, `Rate`, `Identify`, `Moments`, `Pick` (labels/hints from `rerun.mjs`, only stages the
album ran); `Regroup {subjects}`, `Re-rate sharpness`, `Rescan from pixels…`.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Shoot save | `update_job_settings(rest)` → per changed feature `set_feature` → `regroup` → if strictness changed `rescore`; stop at first failure, toast partial result | `Review.tsx:1166-1191` |
| Shoot open | `openShootSettings` nonce opens the sheet | `Review.tsx:209-211` |
| Stats open | `call('shoot_stats', {jobId})`; a first read with `backfilled > 0` refreshes Review | `ShootStatsModal.tsx:51-74` |
| Export write | `onWrite(dryRun)` → `api.rs::write(jobId, dryRun)` | `ExportSheet.tsx:124-126` |
| Send to Lightroom | `call('lightroom_export', {jobId})` | `ExportSheet.tsx:42-53` |
| Identifications load | `engine.identified(jobId)`, every 4 s while identifying | `Identifications.tsx:32-44` |
| Accept rows | `engine.acceptIdentifications(ids)` → `bulk_edit reviewed` | `:54-66`; `api.rs:192-194` |
| Lightroom pending | `call('lightroom_pending', {dir:'in'})` | `LightroomImport.tsx:44`
| Lightroom import | `call('lightroom_import', {jobId[, catalog]})` | `:56-69` |
| Rerun stage | `engine.rerunStage(jobId, stage)` | `Review.tsx:717-724` |
| Stage pause/skip/rerun | `stage_control(action, jobId, stage, extra)` | `api.rs:146-178` |

conrod-view: `shot_stats.rs` (`shoot_tiles`, `camera_rows`, `lens_rows`, `exposure_tiles`,
`bucket_rows`, `exposure_chips`, `quality_parts`, `af_parts`, `shoot_mini_stats`), `rerun.rs`,
`preset_policy.rs` (`default_summary`, `overrides_of`, `apply_overrides`, `next_overrides`,
`is_on`, `needs_label`, `note_list`), `export.rs` (`export_summary`, `export_line`, `export_rule`),
`lightroom.rs` (`lightroom_export_line`, `lightroom_import_line`, `pending_packages`,
`pending_line`, `lightroom_error`), `identified.rs`, `shot.rs`, `shoot_save.rs`, `stage_state.rs`.

## 4. Navigation

All are sheets over Review (sheet layer in `app.slint`, L34). Opened from the Shoot menu, the
stepper, and the primary menu; closed by X, `Cancel`, backdrop press, or `Esc` (top sheet only).
Focus ring: two `FocusScope`s per sheet (greycard §664); `Tab` handled in Rust.

## 5. Baseline PNGs

`target/slint/baseline/react/shoot-settings-dark.png` / `-light.png`, `shoot-stats-*.png`,
`export-sheet-*.png`, `identifications-*.png`, `lightroom-import-*.png`, `menu-open-*.png`
(rerun/stage menu entries).

## 6. Lane split advice

Definitely >600 Slint lines (six sheets). Split:

- **L44a — Shoot settings sheet**: `ui/panel/review-sheets/shoot-settings.slint` (shoot type,
  policy, blur, scope, moments, identify steps, action/grouping), reusing kit `GroupingFields`
  component (`shoot-settings-grouping.slint`); `src/screens/shoot_settings.rs`.
- **L44b — read-only/report sheets**: `shoot-stats.slint`, `export.slint`, `identifications.slint`,
  `lightroom-import.slint`; `src/screens/review_sheets.rs`.

Boundary: L44a owns the one sheet that writes settings; L44b owns the four data/report sheets.

## 7. Dependencies and gaps

Depends on: L40 (menus), L41 (album state, refresh), L34 (sheet layer, focus ring), L12 kit
(`Sheet`, `Select`, `Slider`, `Toggle`, `Checkbox`, `ProgressBar`, `Tabs`), L24 (`shot_stats.rs`,
`preset_policy.rs`, `rerun.rs`).

Gaps:
- `bridge/api.rs` is missing `shoot_stats`, `lightroom_export`, `lightroom_pending`,
  `lightroom_import` (all raw `call()` in React today).
- `WorkflowSettings` is shared between this sheet set and Settings (L51); it must be built once as
  a kit component or owned by one lane.
- `usePresetPolicy` hook (addendum → L44) is not ported as a hook; `preset_policy.rs` covers the logic.
- `window.prompt`-style rename is not here; but stats' `onStatsLoaded` refresh coupling is non-obvious.
