# L40-review-top · Review toolbar, pipeline stepper, Identify split, Manage shoot menu, filter bar

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.
Lane brief: `slint-port.md` L40 row (1144) and S1 (531-559).

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Toolbar (title, stepper, search, group/order, size, actions) | `frontend/src/screens/Review.tsx` | 1059-1132 |
| Decide strip | `frontend/src/screens/Review.tsx` | 1133-1154 |
| Pipeline stepper / steps menu | `frontend/src/screens/Review.tsx` | 950-969 (items), 1077-1100 (render) |
| Primary action + workflow actions menu | `frontend/src/screens/Review.tsx` | 833-864 (primary), 866-927 (items), 1116-1123 |
| View menu (group/order) | `frontend/src/screens/Review.tsx` | 929-947, 1110 |
| Manage shoot menu | `frontend/src/screens/Review.tsx` | 971-1054, 1124-1130 |
| Identify labels/counts | `frontend/src/lib/identify.mjs` | via `conrod-view/src/identify.rs` |
| Facets sidebar | `frontend/src/components/Facets.tsx` | 1-70 |
| Menu dropdown | `frontend/src/components/MenuDropdown.tsx` | 1-202 (placement 70-80, outside/Esc 82-99, items 141-199) |
| Workflow model | `frontend/src/lib/workflow.mjs` | 1-60 |
| Facet kinds | `frontend/src/lib/facets.mjs` | 1-21 |
| Side filters / counts | `frontend/src/lib/sideFilters.mjs` | 1-60 |
| Apply line | `frontend/src/lib/apply.mjs` | via `conrod-view/src/apply.rs` |
| Rerun stage words | `frontend/src/lib/rerun.mjs` | 1-78 |
| CSS | `frontend/src/styles/screens.css` | 102-131 (toolbar), 151-170, 420-424 |
| CSS | `frontend/src/styles/base.css` | 259-270 (screen bar) |

## 2. Element inventory (visual order)

**Toolbar** (`Review.tsx:1059-1132`):
1. **Title block** (`:1060-1076`): `h1` album label (title = album root); sub line: shoot-type link `bar-link` (title `Shoot type: {type}. Click to change it or the detection options.`), reviewed counter `Bursts reviewed: {reviewed} of {total}` (title `Bursts where every frame is kept or culled, over the whole album`), selection counter ` · N selected` (`selectionCountLabel`).
2. **Pipeline stepper** = `MenuDropdown` `.steps-pill`, ghost, left-aligned (`:1077-1100`). Segments: done (`check` 12), active (`work-spinner` + label), open dot; rerun running shows `{stage}…`; a `N new {subject} to read` segment when readings exist. Menu items (`:950-969`): apply-line note; `Watch identification`; header `N new subjects to read · reader settings changed`; `Identify new only`; `Skip`; divider; `Workflow` header + one radio per `WORKFLOW_OPTIONS`; `Run one step again` header + rerun items.
3. **Search** (`:1102-1103`): `input#search[type=search]`, `aria-label="Search photos"`, placeholder `Search`.
4. **Group select** `.bar-wide` (`:1104-1106`): `Burst stacks`, `By vehicle` (only when vehicle browse), `Duplicates`, `Individual photos`.
5. **Order select** `.bar-wide` (`:1107-1109`): `Filename order`, `Highest rated first`, `Lowest rated first`, `Keepers first`, `Your taste` (only when taste head exists).
6. **View menu** `.view-menu.bar-narrow` (`:1110`): Group radios + Order radios (`:941-947`).
7. **Size slider** `.size-slider` (`:1111-1115`): images icon 14 + range 0..4, `aria-label="Thumbnail size"`, title `Thumbnail size (+ and -)`.
8. **Toolbar actions** (`:1116-1131`):
   - **Primary split** (`:1117-1123`): main label is one of `Suggest culls ({count})` (title `Check sharpness and suggest keepers for the photos not yet decided`), `Identifying…` (disabled), `Identify {count}` (title identifyTitle / N new subjects hint), `Accept all`, `Export` (title `Write stars, labels and {subject} details to XMP sidecars`). Menu (`:866-927`): `Suggest culls` (+ badge), `Identify keepers`-style identify labels with badges, `Skip identify`, `Identifications…`, `Accept all identifications`, `Export…`, `Preview what would be written`.
   - **Shoot menu** (`:1124-1130`): `Shoot type and settings…` (hint `Shoot type: {type}`), Culling header, `Auto-advance after P and X` checkbox, `Arrow keys continue into the next stack` checkbox, Album resets header: `Remove all ratings…`, `Remove all identifications…`, `Reset detections & crops…`, `Reset all…` (danger), `Rename album…`, `Album statistics…`, `Import from Lightroom…`.

**Decide strip** (`:1133-1154`, `role=group` `aria-label="Decide the current photo"`):
1. File name mono (title path) or `No photo selected`.
2. `Keeper` button (icon check 13, `aria-pressed`, title `Keeper (P)`).
3. `Reject` / `Undo reject` button (icon x, title `Reject (X)` / `Undo reject (X)`).
4. `StarControl` 1–5 (`aria-label="Star rating"`).
5. `Select` + `S` (disabled when stacked; title explains).
6. Spacer, `Details` / `Hide details` + `F8` (when inspector can toggle; title `Open the inspector (F8)` / `Hide the inspector (F8)`).

**Filter / facets** (`Facets.tsx:1-70`): one sidebar section per facet kind with data (`Numbers`, `Plates`, `Makes`, `Teams`, `People`, `Subjects`, `Moments`), count in header, `Clear` action when active, rows `aria-pressed` with value, who/note, `Not listed`, count; empty line per kind (`No race numbers read yet`, …). Review's sidebar also shows Show / Stars / Colour label sections (`ReviewSidebar.tsx:37-72`).

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Shoot-type link / Shoot settings item | open Shoot settings sheet (L44) | `Review.tsx:1064`, `:976` |
| Stepper segment / menu | filter stages, watch identify, identify new, skip, pick workflow, rerun stage | `:950-969` |
| Group select / radio | `rv.setGrouping` | `:943`, `:1104` |
| Order select / radio | `patchFilters({sort})` | `:946`, `:1107` |
| Search | `patchFilters({search})` | `:1103` |
| Size slider / `+` `-` | `onCell(CELL_STEPS[i])` | `:1114`; `useHotkeys.ts:73` |
| Primary split | cull, identify (scope + onlyNew), accept all, export | `:833-864` |
| Shoot menu toggles | `setAutoAdvance`, `setCrossStacks` (`useLocalFlag`, prefs `conrod.autoAdvance`, `conrod.crossStacks`) | `Review.tsx:215-216`, `:982-995` |
| Resets | confirm dialogs → `call('reset_ratings'/'reset_identifications'/'reset_detections'/'reset_album'/'rescan')` | `:1229-1310` |
| Facet row | `patchFilters({facet})` or clear | `Facets.tsx:45` |

Bridge fns (`crates/conrod-ui/src/bridge/api.rs`): `update_job_settings`, `set_feature`,
`regroup`, `rescore`, `rerun_stage`, `stage_control`, `identify`, `skip_identify`, `write`,
`accept_identifications`, `cancel_operation`, `group`, `preset_policy`.
conrod-view: `workflow.rs` (`workflow_mode_of`, `workflow_label`, `pipeline_steps`,
`workflow_includes_cull/identify`), `identify.rs` (`identify_action_label`, `keeper_count`,
`everything_count`, `identify_scope_of`, `has_readings`), `facets.rs` (`facets_for`,
`tabs_with_data`), `rerun.rs` (`running_rerun`, `rerun_label`, `rerun_hint`, `rerun_done_text`),
`apply.rs` (`apply_line`), `preset_policy.rs` (`default_summary`, `overrides_of`, `is_on`).

Keyboard: `G/E/C` view, `Tab` burst, `Ctrl+A`, `Ctrl+Z/Shift+Z`, `+/-`, all in `useHotkeys.ts:57-99`.
Menus close on outside press and `Escape` (`MenuDropdown.tsx:82-99`); anchored placement
(`:70-80`) is `anchoredMenu.mjs`, not ported.

## 4. Navigation

Review page header. Entered with an album (Library card/sidebar). Crumbs `Library › album [›
filename]`; the album crumb opens Review from Scan/Identify too (`slint-nav-parity.md` §1.3).
The toolbar is not focusable as a page; its buttons are. Focus is dropped from sidebar/inspector on
a view change (`Review.tsx:437-442`).

## 5. Baseline PNGs

`target/slint/baseline/react/review-grid-dark.png` / `-light.png`,
`review-inspector-*.png`, `menu-open-*.png`, `review-stacks-*.png`.

## 6. Lane split advice

Definitely >600 Slint lines (stepper + 4 menus + decide strip + filter sections). Split:

- **L40a — toolbar and stepper**: `ui/panel/review-top.slint` (title, `steps-pill` stepper,
  search, group/order, size slider, primary split, Shoot menu) + `src/screens/review_top.rs`
  menu item models.
- **L40b — decide strip + filter/facets**: `ui/panel/review-filters.slint` (decide strip,
  facet sections, show/star/label) + `src/screens/review_filters.rs` (counts, current facet,
  apply/clear).

Boundary: `review-top.slint` ends above `.decide-strip`; `review-filters.slint` owns the strip
and the sidebar filter sections.

## 7. Dependencies and gaps

Depends on: L41 (the verbs the strip calls), L44 (shoot settings/stats sheets), L34 (shell sidebar),
L12 (`MenuButton`, `Segmented`, `Chip`, `Slider`, `TextField`, `Select`).

Gaps / conflicts:
- **Plan vs React structure**: L40's brief says a chip filter bar replaces Facets
  (`slint-port.md:154-157`), while `slint-nav-parity.md` §8 says navigation/structure follow React
  (Facets stays a sidebar section). Decide before building; this doc keeps Facets.
- `sideFilters.mjs` (Show options, star steps, label counts, `facetText`) has no `conrod-view`
  module.
- `MenuDropdown`'s anchored placement comes from `anchoredMenu.mjs`, explicitly not ported; Slint
  `ContextMenuArea`/`MenuFit` must reproduce edge clamping.
- `api.rs` has no `cover`/`preset_policy`-adjacent issue here, but `set_feature` exists; the
  Shoot-settings save path also needs `regroup`/`rescore` (present).
- `Review.tsx` uses `window.prompt` for rename (`:1032`); Slint needs a small rename sheet.
