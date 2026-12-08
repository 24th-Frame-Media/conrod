# L46-import · Import sheet (+ Lightroom import dialog)

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2
(greycard Import sheet look).

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Import sheet | `frontend/src/screens/Import.tsx` | 1-178 (state 44-72, start 87-93, body 96-176) |
| Scan start / drop / queue | `frontend/src/App.tsx` | 312-316 (drop), 321-370 (startScan), 589-591 |
| shoot type | `frontend/src/components/ShootTypeSelect.tsx` | 1-31 |
| Strictness | `frontend/src/components/StrictnessSlider.tsx` | 1-28 |
| Grouping fields | `frontend/src/components/GroupingFields.tsx` | 53-108 |
| Shoot policy | `frontend/src/components/PresetPolicy.tsx` | 1-75 |
| Lightroom import sheet | `frontend/src/components/LightroomImport.tsx` | 1-150 |
| Import words / blocked reason / write promise | `frontend/src/lib/importSheet.mjs` | 1-98 |
| Scan args and defaults | `frontend/src/lib/ingest.mjs` | 1-584; `ScanArgs` in `lib/types.ts` |
| Write promise words | `frontend/src/lib/importSheet.mjs` | `writePromise`, `writesOnImport` |
| CSS | `frontend/src/styles/screens.css` | 2127-2188, 2226-2233 |

## 2. Element inventory (visual order)

**Import sheet** (`Import.tsx:96-176`):
1. Sheet frame, title `Import photos`, close X (`Close`).
2. `h2 Import photos`; lede `Choose a folder and what you shot. Conrod reads, sorts and picks keepers in one go.`
3. Write promise line (`writePromise`): what will be written (ratings/label/pick keyword, colour).
4. Checkbox `Write ratings and picks to XMP as it scans`.
5. `Folder` field + `Browse…` (calls `chooseFolder`) + hint `Or drop a folder anywhere on the window.`
6. `Album name` input, placeholder `Taken from the folder name`.
7. `Shoot type` → `ShootTypeSelect` (grouped options + hint) and `Checking what this shoot type does…` / policy sentence + `Change`/`Hide` toggle; expanded `PresetPolicy` body.
8. `Workflow` select (Both / Cull only / Identify only) + `workflowHint`.
9. `Read` scope select (keepers / everything) + hint.
10. `Strictness` → `StrictnessSlider` (Critical / Strict / Moderate / Lenient + hint).
11. `Advanced` fold: `Include subfolders`; `Burst gap` number seconds + hint; `GroupingFields`;
    `Entry list (CSV or JSON)…` file pick (only when the policy reads numbers) + `{count} entries loaded`.
12. Footer: blocked reason line; queue note `This album joins the queue ({count} already waiting) and starts when this import finishes.`; `Cancel`; primary `importActionLabel` (`Import …`).

**Lightroom import dialog** (`LightroomImport.tsx:86-148`): see L44 §2; it is the same sheet family
and shares the `Sheet` control.

**Drop overlay** (`App.tsx:591`): dashed 2 px frame, drop icon 34, `Drop a folder to scan it`,
`Photos, or a folder of them`.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| `Browse…` | `chooseFolder()` → `api.rs::choose_folder` (rfd) | `Import.tsx:86`; `api.rs:415-420` |
| Folder typed | label follows folder name until edited | `:81-85` |
| Drop folder | sets draft root/label, opens sheet, toast `Ready to import {folder}. Check the options and press Import.` | `App.tsx:312-316` |
| Shoot type change | `setProfile`, clears overrides | `Import.tsx:76` |
| Policy summary | `PresetPolicy.onSummary`; `readsNumbers` gates the entry list | `:74-75`, `:132` |
| Start | `onStart(scanArgs, defaults)` → `startScan` → `engine.scan(scan)` | `:87-93`; `App.tsx:321-370` |
| Entry file | `call('import_entries', {csv})` | `:165` |
| Close | `onClose`; `Esc` from shell |

Scan args passed by `startScan` (`App.tsx:325-341`): `root`, `label`, `profile`, `recursive`,
`stage:'all'`, `overrides` + defaults `scanProfile`, `blurStrictness`, `burstGap`,
`groupingStacks`, `groupingSensitivity`, `groupingPause`, `groupingKeepPans`,
`groupingFocusAnchor`, `groupingMerge`, `workflowMode`, `identifyScope`, `writeRating`,
`writeLabel`, `markBurstPicks`, `autoApply`.
A failed scan start classifies into `ScanFailure` and opens the Scan page with the banner
(`App.tsx:343-353`); success sets the job, closes the sheet and refreshes jobs.

conrod-view: `ingest.rs` (scan args/normalisation helpers), `import_sheet` has **no** module
(`import_action_label`, `import_blocked_reason`, `policy_sentence`, `write_promise`,
`writes_on_import`); `settings.rs` (field definitions), `preset_policy.rs` (policy summary),
`identify.rs` (`identify_scope_of`), `wizard.rs` (`profile_of`), `album.rs` (defaults).

## 4. Navigation

Sheet over any page, opened by `Import photos` (Library bar, sidebar footer), `Ctrl+I`
(`useHotkeys.ts:57`), or a folder drop. Closes on Cancel/X/backdrop/Esc or on starting the scan,
which navigates to the Scan page for the new album (`App.tsx:589`).

## 5. Baseline PNGs

**`import-sheet-*.png`** (default sheet, folder typed, label follows) and
**`import-sheet-advanced-*.png`** (the **Advanced** block expanded, body scrolled to its end), each
dark and light. Captured by lane G3-baselines on 2026-12-08 from the browser mock. Use
`lightroom-import-*.png` for the sibling dialog and the greycard import reference for look.

## 6. Lane split advice

Borderline; the sheet is long but one form. If it exceeds ~600 Slint lines, split:

- **L46a — sheet frame and main fields**: `ui/panel/import.slint` (folder, album name, shoot type,
  workflow, read, strictness, footer).
- **L46b — advanced block**: `ui/panel/import-advanced.slint` (subfolders, burst gap, grouping,
  entry list) + `src/screens/import.rs` state.

Boundary: `import.slint` owns the footer/start action; `import-advanced.slint` is a fold inside it.

## 7. Dependencies and gaps

Depends on: L34 (sheet/drop overlay), L47 (Scan page the start lands on), L12 kit (`Sheet`,
`TextField`, `Select`, `Slider`, `Checkbox`, `FilePick`-equivalent), L24 (`ingest.rs`,
`preset_policy.rs`).

Gaps:
- `api.rs` has `scan(args)` and `choose_folder`, but **no** `import_entries` (raw call in
  `Import.tsx:165`).
- `importSheet.mjs` has no `conrod-view` module (addendum says L46 ports it).
- `FilePick` (hidden `<input type=file>`) must become `rfd` file pickers (`shell/dialogs.rs`, L60).
- `useFolderDrop` / drop overlay is a shell concern (L34/L60), not in this lane.
- `Settings`/`Status` types are needed before the sheet can render; they come from `types.rs`.
