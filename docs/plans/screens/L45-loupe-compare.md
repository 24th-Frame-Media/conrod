# L45-loupe-compare · Loupe page + Compare

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.
L33 builds the loupe viewport/filmstrip primitives; L45 owns the page wiring and Compare.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Viewer page | `frontend/src/screens/Viewer.tsx` | 1-111 (keys 35-68, stage 76-110) |
| Compare page | `frontend/src/screens/Compare.tsx` | 1-129 (`Pane` 27-59, page 62-129) |
| Shared zoom stage | `frontend/src/components/Media.tsx` | 74-401 (L33) |
| Box overlay | `frontend/src/components/ZoomImage.tsx` | 1-164 (L33) |
| Compare panes | `frontend/src/lib/comparePanes.mjs` | `PANE_COUNTS`, `DEFAULT_PANES`, `parsePanes`, `paneIds`, `clampFocus`, `keeperState`, `paneState` |
| Tile math | `frontend/src/lib/zoom.mjs` | `stageRatio` 35-39 |
| Idle chrome | `frontend/src/state/useIdle.ts` | |
| Preview hooks | `frontend/src/state/hooks.ts` | `usePreview`, `usePrefetchPreviews` |
| CSS | `frontend/src/styles/screens.css` | 426, 483-484, 494, 508, 519-553, 1093 |
| CSS | `frontend/src/styles/base.css` | 105 |

## 2. Element inventory (visual order)

**Loupe** (`Viewer.tsx:76-109`), see L33 §2 for the viewport internals. Page-level:
1. `.loupe` (idle/rejected/keeper) → `.frame-stage-big` → `ZoomImage`.
2. `Grid G` close button.
3. `.loupe-state` pill `Keeper` / `Rejected`.
4. Prev/next frame arrows.
5. Caption `filename · Frame i of n · burst b of B`.

**Compare** (`Compare.tsx:99-127`):
1. `.compare` → `.compare-view.panes-{n}`: 1, 2 or 4 panes (`paneIds`), each `.compare-pane`
   (`active`, `keeper`, `rejected`), click focuses.
2. Pane (`:27-59`): `.frame-stage-big` with compact `ZoomImage` (no own zoom bar, linked); empty
   slot text `No other frame in this view to compare with.`; foot: filename mono, `.pane-state` words
   (`paneState`: kept/rejected/suggested/…), spacer, `StarControl` (marks `{stars}` on that frame).
3. Short-burst note: `This burst has one frame; four-up needs four.` / `This burst has {frames}
   frames; four-up needs four.`
4. Compare tools `aria-label="Compare zoom"`: `Fit`, `1:1`, divider, `−`, `+`, `Linked` (title
   `Zoom and pan move every photo together`), pane-count buttons `1`, `2`, `4`
   (`aria-pressed`, titles `One photo` / `{n} photos side by side`).
5. `Close` + `Esc` button.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Pane click | `onFocus(i)`; the inspector and keys follow it | `Compare.tsx:40,103` |
| Pane zoom/pan | reports view; other panes follow when changed | `:64-66` |
| Pane count | `onCount(n)` persisted to `conrod.comparePanes` (localStorage) | `Review.tsx:446-447` |
| Star control | `rv.mark({stars:n}, frame.id)` | `Compare.tsx:51` |
| `Z` / `Space` | toggle zoom on the focused pane | `:81` |
| `+` `=` `-` `_` | zoom focused pane | `:82-83` |
| `L` | toggle labels on every pane | `:84` |
| `O` | toggle boxes | `:85` |
| `F` | cycle box focus on every pane | `:86` |
| Viewer `L/O/Z/Space/+/−/F/Home/End` | see L33 §3 | `Viewer.tsx:35-68` |
| Filmstrip click | select / move compare right pane | `Review.tsx:1395-1398` |

Bridge: `api.rs::mark`; preview via `api.rs::preview` → `PreviewService`.
conrod-view: `zoom.rs` (`tile_grid`, `tile_rects`, `offset_in_tile`, `effective`, `wheel_pan`),
`viewer.rs` (`af_box`, `af_label`), `stacks.rs` (`step_in_stack`, `step_stack`), `navigation.rs`.
`comparePanes.mjs` has **no** conrod-view module.

## 4. Navigation

Review page's `loupe` / `compare` views (`ReviewView`), entered from the grid (`E`/`C`, double-click,
Space; sidebar mode tabs), left by `G`/`Esc`/Close. Crumbs: album + selected filename. In both views
the sidebar is hidden by default and the filmstrip shows (`slint-nav-parity.md` §1.4). Focus: compare
pane is the focus unit; loupe stage is.

## 5. Baseline PNGs

`target/slint/baseline/react/viewer-fit-dark.png` / `-light.png`,
`viewer-1to1-boxes-dark.png` / `-light.png`, `compare-dark.png` / `compare-light.png`.

## 6. Lane split advice

Likely >600 Slint lines with four-pane layouts. Split:

- **L45a — Loupe page**: `ui/panel/loupe-page.slint` (stage host, close, state pill, arrows,
  caption), `src/screens/viewer.rs` (position line, step, boxes toggles, prefetch).
- **L45b — Compare**: `ui/panel/compare.slint` (pane grid, pane foot, short-burst note, compare
  tools), `src/screens/compare.rs` (linked zoom, focus pane, pane count persistence).

Boundary: L45a consumes L33's `loupe.slint`; L45b consumes L33's `ZoomImage` overlay compact mode.

## 7. Dependencies and gaps

Depends on: L33 (zoom stage, overlay, filmstrip), L41 (selection, mark), L42 (inspector follows
focused pane), L43 (`getCategory` for boxes), L30 (previews), L12 kit.

Gaps:
- `comparePanes.mjs` has no `conrod-view` port (pane ids, keeper/pane state words).
- `useIdle` (chrome fade) is assigned to L34, not here.
- `usePreview`/`usePrefetchPreviews` are React hooks over `api.preview` + `asset()`; no Slint
  equivalent beyond L30's `PreviewService`.
- Compare pane count persists through localStorage; Slint prefs (`ui-prefs.json`) must take it.
