# L49-library · Library + Global statistics

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2
(§1.3: centre album tiles, left LIBRARY/TOTALS/WATCH sections, right pane hidden).

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Library page | `frontend/src/screens/Library.tsx` | 1-288 (`JobCard` 39-138, page 142-288) |
| Library logic | `frontend/src/lib/library.mjs` | 1-289 |
| Global statistics sheet | `frontend/src/components/GlobalStatsModal.tsx` | 1-225 |
| Global stats logic | `frontend/src/lib/globalStats.mjs` | 1-118 |
| Stats rows shared with shoot stats | `frontend/src/lib/shotStats.mjs` | 1-291 |
| Cover / ETA / percent | `frontend/src/lib/format.ts` | `coverTint`, `etaText`, `pct` |
| Scan progress words | `frontend/src/lib/scan.mjs` | `estimateEta`, `overallCount` |
| CSS | `frontend/src/styles/library.css` | 6-18, 26-84 |
| CSS | `frontend/src/styles/screens.css` | 106-107 |
| CSS | `frontend/src/styles/base.css` | 258-262 |

## 2. Element inventory (visual order)

**Library page** (`Library.tsx:191-287`):
1. **Screen bar** (48 px, `:193-215`): `h1 Albums`; sub `{N albums} · {N photos}`; spacer; search `Search albums` (only with albums); sort `select` (`SORT_OPTIONS`: newest/oldest/name…); size slider (5 steps); `Statistics` ghost button (title `Totals across every album`); primary `Import photos` + plus icon.
2. **Alert line** (`:217`) when work is bad: `role=alert`.
3. **Status sidebar section** (`:219-231`, via `InSide`): `Status` title, rows All / Scanning / Queued / Needs attention / Ready … with counts, `aria-pressed`, title `{n} albums`.
4. **Scroll area** (`:233-270`):
   - Empty library: folder icon, `No albums yet`, drop/import text, `Import photos`, `Set up Conrod`.
   - No match: `No albums match these filters` + `Clear filters`.
   - Groups `Needs attention` and `Ready to review`, heading `Label · {n}`, responsive card grid sized by the cell slider.
5. **Album card** (`JobCard` `:105-136`): `article.lib-card` tabindex 0; 3:2 cover or `No preview yet` placeholder; status chip (unless the group label is the same); `⋯` overflow (`Album options`, menu items from `albumMenu`: Open, Rename, Rescan, Forget…); badge; progress bar; name (title = root); meta line; one primary action button (`Open`/`Resume`/`Identify`/`Unqueue`…) with hint.
6. **Forget confirm** (`:272-284`): `Forget this album?`, `Forget album`, warning when active/queued.
7. **Global statistics sheet** (`GlobalStatsModal.tsx:74-223`): `Library statistics` title + X; lede `Across {albums}`; loading `Reading library data…`; error `Library statistics could not be read.`; tiles (totals/hit rate), complete note, `Gear` (cameras, lenses, `Most used`), `Exposure` (tiles, `f-stops`/`Shutters`, chips), `Quality` (stacked bar, legend, mini, AF chips); `No library statistics yet.` / `No album has complete shot data yet.`

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Card click / Enter | `onOpen(job)` → `openJob` → page by `openJobPage` | `Library.tsx:106-107`; `App.tsx:409-416` |
| Primary button | `unqueue` / `resume` / `identify` / `open` | `Library.tsx:97-102` |
| `⋯` menu | open / rename (`window.prompt`) / rescan / forget | `:86-95` |
| Rename | `call('rename_job', {jobId,label})` then `onJobsChanged`, toast `Album renamed.` | `:178-183` |
| Rescan | `call('rescan', {jobId})`, toast `Rescan started. Progress in Activity.` | `:184-189` |
| Forget | confirm → `onDelete(job)` → `delete_job` | `:272-284` |
| Search / status / sort | `visibleJobs`, `groupAlbums`, `statusCounts` | `:174-177` |
| Size slider | `onCell(CELL_STEPS[i])`; `conrod.layout` pref | `:206-210` |
| Statistics | open sheet → `call('global_stats')` once while open | `GlobalStatsModal.tsx:32-51` |
| Cover | `call('cover', {jobId, full:true})`, retry without `full`, then placeholder | `Library.tsx:61-75` |

Bridge: `api.rs::jobs`, `unqueue`, `delete_job`, `rename_job`, `rescan`, `global_stats`.
`cover` is **not** in `api.rs` (raw call today).
conrod-view: `library.rs` (`visible_jobs`, `group_albums`, `status_counts`, `card_view`,
`album_menu`, `strip_work`, `group_title`, `album_count`, `pct`, `status_bucket`, `is_attention`,
`grid_columns`, `grid_card_width`, `lone_card_width`), `global_stats.rs` (`global_tiles`,
`complete_note`, `global_camera_rows`, `global_lens_rows`, `global_gear`), `shot_stats.rs`,
`format.rs`, `scan.rs` (`estimate_eta`, `overall_count`).

## 4. Navigation

The Library page is the start page (`App.tsx:59`). A card/album row opens Review or Scan per
`openJobPage`; `Import photos` opens the Import sheet; `Statistics` opens the global stats sheet;
`Settings`/`Known` are reached from the sidebar/Settings. Crumbs: `Library` only. Right pane hidden;
filmstrip absent.

## 5. Baseline PNGs

`target/slint/baseline/react/library-dark.png` / `-light.png`, `empty-dark.png` / `empty-light.png`,
`global-stats-dark.png` / `global-stats-light.png`, `toast-*.png`.

## 6. Lane split advice

Likely near the limit (cards + sheet). If >600 Slint lines, split:

- **L49a — Library page**: `ui/panel/library.slint` (screen bar, status section, groups, album card,
  forget confirm), `src/screens/library.rs` (filters, groups, card view, cover).
- **L49b — Global statistics**: `ui/panel/global-stats.slint` (sheet body reused from shoot stats),
  `src/screens/global_stats.rs`.

Boundary: `library.slint` owns the page and card; `global-stats.slint` is a sheet component.

## 7. Dependencies and gaps

Depends on: L34 (shell, sidebar, sheet layer), L12 kit (`Sheet`, `Card`, `Chip`, `ProgressBar`,
`Segmented`, `Slider`), L24 (`library.rs`, `global_stats.rs`), L30 for cover images.

Gaps:
- `cover` has no `api.rs` function (`Library.tsx:64,72`); it is a raw engine call.
- Cover images come through `asset()`; L30 has no album-cover service.
- `library.mjs` is ported, but the card grid CSS widths are CSS-only (`gridTemplate`,
  `gridColumns` exist in `library.rs`; good).
- `window.prompt` for rename has no Slint equivalent.
- `GlobalStatsModal` reuses `Distribution` exported from `ShootStatsModal.tsx:22` (L44); the two
  lanes must share one component.
