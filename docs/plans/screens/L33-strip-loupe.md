# L33-strip-loupe · Filmstrip + Loupe

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Zoom/pan stage | `frontend/src/components/Media.tsx` | `ZoomPanRef` 38-47, props 49-71, `ZoomPanImage` 74-401 |
| Detection overlay + stage controls | `frontend/src/components/ZoomImage.tsx` | 1-164 |
| Burst strip (in stack drawer) | `frontend/src/components/BurstFilmstrip.tsx` | 1-76 |
| Shell filmstrip | `frontend/src/components/Filmstrip.tsx` | 1-75 |
| Filmstrip model | `frontend/src/lib/filmstrip.mjs` | 1-23 |
| Zoom geometry | `frontend/src/lib/zoom.mjs` | 1-93 |
| Viewer keys/host | `frontend/src/screens/Viewer.tsx` | 41-64 (keys), 76-110 (stage) |
| Idle chrome hiding | `frontend/src/state/useIdle.ts` | used `Viewer.tsx:32,77` |
| CSS | `frontend/src/styles/screens.css` | loupe/stage 426-427, 439-485, 494, 508, 519-523, 546-547, 1082-1097 |
| CSS | `frontend/src/styles/base.css` | 391-397, 416-430, 447-458 |

## 2. Element inventory (visual order)

**Loupe** (`Viewer.tsx:76-109`):
1. `.loupe` root, classes `idle`, `rejected`, `keeper`; pointer move/down wakes the chrome.
2. `.frame-stage-big` → `ZoomImage`:
   - `.stage-inner` with `--ar` = photo ratio (natural ratio when known, else frame ratio, else 3:2).
   - `ZoomPanImage` root `.zoom-pan` (`zoomed`, `dragging`), wheel/pointer handlers.
   - `.zoom-content` transformed `translate(x,y) scale(s)`, transition 0.16 s unless dragging/wheeling; contains the image and the box overlay.
   - `.overlay`: AF box `.box.box-af` + label `AF` (amber dashed); detection boxes `.box.box-{cat}` (+`pan`, `active-box`, `hovered`), label `{cls} {sharpness.toFixed(2)}` unless labels off, hidden for landmarks unless selected/hovered.
   - `.zoom-tools` (Fit / 1:1 / 2:1 active states, divider, − / percent / +), titles `Fit to view (Space / Z)`, `100% 1:1 Native Resolution (Space / Z)`, `200% 2:1 Critical Focus Check`, `Zoom out (−)`, `Current zoom relative to 100% native resolution (Click to toggle Fit / 1:1)`, `Zoom in (+)`.
   - `.viewer-stage-controls`: `Outlines` + `O`, `Labels` + `L` (only when boxes on).
3. `Grid` + `G` close button (`:93-95`, title `Back to the grid (G)`).
4. State pill `.loupe-state` `Keeper` / `Rejected` (title includes cull detail) (`:96-100`).
5. Prev/next `.frame-step.previous`/`.following` (`←`/`→`, titles `Previous frame (←)` / `Next frame (→)`) (`:101-106`).
6. Caption `.loupe-caption.mono` = `filename · position` (`:107`).

**Filmstrip** (`Filmstrip.tsx:44-73`):
- `.film` section `aria-label="Burst filmstrip"`, height from layout.
- Top `PanelResizer` (`Resize the filmstrip`), `.film-collapse` chevron (`Hide the filmstrip (F6)`), reopen `.film-reopen` (`Show the filmstrip (F6)`) when hidden.
- Head: `burstHead` line `Burst N · M frames · K keepers` and `Burst N ›`.
- `.film-scroll` of `.film-burst` groups; `.film-item` buttons with thumbnail, keep tick or cull × mark, selected/culled classes; item width `max(56, round((stripH − 34) * 1.5))`.
- `BurstFilmstrip` (stack drawer): see L32 §2.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Wheel | zoom to cursor, factor `exp(-deltaY*0.0025)`, clamped 1..max(16, 1:1×4) | `Media.tsx:265-272`, `131-160` |
| Drag | pan after 5 px; clamped to photo edges | `:212-247` |
| Click (not drag) | toggle Fit ↔ 1:1 at the point; on a box first selects the detection | `:249-263`, `ZoomImage.tsx:96-102` |
| Double-click | not handled in React (single click toggles) | — |
| Fit / 1:1 / 2:1 / − / % / + | preset zoom | `ZoomImage.tsx` refs; `Media.tsx:318-398` |
| `L` | toggle labels | `Viewer.tsx:40-42` |
| `O` | toggle boxes | `:43-45` |
| `Z` / `Space` | toggle 1:1 | `:46-48` |
| `+` / `=` / `-` / `_` | zoom in/out | `:49-54` |
| `F` | cycle box focus vehicle → plate → face → fit | `:55-57`; `ZoomImage.tsx:65-89` |
| `Home` / `End` | first/last frame of burst | `:58-63` |
| Filmstrip item click | `onSelect(id)` | `Filmstrip.tsx:63` |
| Filmstrip F6 / resizer / collapse | pane layout (L34) | `Filmstrip.tsx:45-49` |

IPC: preview image via `api.preview(imageId)` → `PreviewService` (L30); no engine call in the
loupe itself. conrod-view: `conrod_view::zoom` (`fit_scale_and_size`, `stage_ratio`, `clamp_pan`,
`zoom_to_point`, `focus_view`, `tile_grid`, `tile_rects`, `offset_in_tile`, `effective`,
`wheel_pan`), `conrod_view::strip` (`photo_width`, `cell_width`, `Layout`, `held`),
`conrod_view::viewer` (`af_box`, `af_label`).

## 4. Navigation

Entered from Review grid with `Enter`/double-click/`E`/`Space` (`Review.tsx:481,615-620`); leaves
with `Grid G`, `Esc` (Review escape), `G`. Crumbs stay `Library › album [› filename]`. In loupe the
sidebar is hidden by default and the filmstrip shows (`slint-nav-parity.md` §1.4). Focus: the zoom
stage; keys suppressed in typing fields and on focused pressables (`hotkeyScope.mjs:30-33`).

## 5. Baseline PNGs

`target/slint/baseline/react/viewer-fit-dark.png`, `viewer-fit-light.png`,
`viewer-1to1-boxes-dark.png`, `viewer-1to1-boxes-light.png`, `compare-*.png` (filmstrip under),
`review-burst-expanded-*.png` (BurstFilmstrip).

## 6. Lane split advice

The lane covers two independent surfaces and will exceed ~600 Slint lines. Split:

- **L33a — Filmstrip**: `ui/panel/filmstrip.slint` (shell strip + burst strip item), controller
  `src/screens/filmstrip_ctl.rs`: `burstWindow`, `burstHead`, `scrollToShow`, `held` scroll.
- **L33b — Loupe viewport**: `ui/panel/loupe.slint` (image clip, transform, AF/detection boxes,
  zoom tools, stage controls, close/state/arrows/caption), controller `src/screens/loupe_ctl.rs`
  (zoom/pan state, box focus, label toggles).

Boundary: filmstrip owns only strip layout and item visuals; loupe owns the transformed image and
overlay.

## 7. Dependencies and gaps

Depends on: L30 (`PreviewService`, `CropService`), L12 kit (`ScrollPane`, `DragEdge`, `Segmented`),
L24 (`zoom.rs`, `strip.rs` math), L34 (panes/filmstrip shell), L43 for `getCategory` (ZoomImage
imports it from `DetectionsTable.tsx:6`).

Gaps:
- `useIdle` (idle chrome hiding) is a shell hook (addendum assigns `useIdle` to L34); L33 needs it
  from L34.
- `filmstrip.mjs` (`burstWindow`, `burstHead`, `scrollToShow`) is only partly ported: `strip.rs`
  has `Layout`/`held`, not these three text/window helpers.
- `asset()` preview URL → `PreviewService`; no `api.rs` fn exposes a preview path.
- `Media.tsx`'s `LoadableImage` loading/error states have no Slint equivalent in the kit yet.
