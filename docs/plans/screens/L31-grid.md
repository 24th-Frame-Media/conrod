# L31-grid · ThumbCell + PhotoGrid

Status: planned. Content and behaviour follow React; look follows `slint-port.md` §1.1–1.2
(amber accent, Charcoal/Grey/Light, tighter greycard sizing, 28 px controls).

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Grid + card | `frontend/src/components/PhotoGrid.tsx` | `Card` 31-81, `PhotoGrid` 107-172 |
| Chips under a photo | `frontend/src/components/FrameChips.tsx` | 1-16 |
| Keep/cull pill (shared with stacks) | `frontend/src/components/DecisionPill.tsx` | 1-34 |
| Stars / keeper tick / rank | `frontend/src/components/Stars.tsx` | `StarPill` 6-11, `KeeperMark` 14-24, `RankBadge` 27-29, `StarControl` 32-41 |
| Image loading/error wrapper | `frontend/src/components/Media.tsx` | `ImagePayload` 19-32, `LoadableImage` 34-36 |
| Facts for a frame | `frontend/src/state/useReview.ts` | `buildFacts` via `lib/review` 96-101 |
| Filtering / keepers | `frontend/src/review.mjs` | 1-39 |
| Selection | `frontend/src/lib/selection.mjs` | exported via Review.tsx:51 |
| CSS | `frontend/src/styles/screens.css` | grid/cards 294-354; also 131, 145, 337-339, 348-354, 422, 1055-1056, 1197 |
| CSS | `frontend/src/styles/base.css` | 541-544 |

## 2. Element inventory (visual order, one card)

`Card` (`PhotoGrid.tsx:31-81`), root `div.card` `role="option"` `aria-selected`:

1. **Selection checkbox** `.select-box` (`:45-50`), only when `onToggle` is passed. `aria-label` `Select {file}`. Checked class `on`.
2. **Thumbnail** `.thumb` (`:51`): `LoadableImage`, `loading="lazy"`, `decoding="async"`, `draggable=false`, `alt` = file name. While loading: spinner `role=status` `aria-label` `Loading {name}` (`Media.tsx:28`). On error: `Image unavailable` `role=img` `aria-label` `{name} unavailable` (`Media.tsx:29`).
3. **Star pill** `.focus.stars` (`Stars.tsx:6-11`, inserted `:52`): text `★` repeated or `-`; class = verdict (`good`/`ok`/`low`) plus `by-hand` when `manual_stars != null`. Title: `{stars} stars, given by you. This is what Write XMP will use` / `{stars} stars, measured on the subject` / `Not rated yet`.
4. **Pan chip** `.focus.panning` text `panned` (`:53`), title `Subject sharp against a blurred background. Kept, never auto-culled`.
5. **Sharp-end chip** `.focus.panning` (`:54`), text `{end} end sharp`, title `Sharp at the {end} end, softer at the other: the subject turning through the pan. A look, not a fault`.
6. **Suggested keeper button** `.suggest` (`:55-61`) when `!single && keeper && !picked && !rejected && !cull`: green-outlined pill with `KeeperMark inline` + `Suggested`. `aria-label` `Keep this frame, the suggested keeper of its burst`; title `Suggested keeper: the engine ranks this frame best of {frames} frames in its burst. Click to keep it (or press P).`
7. **Keeper tick** `KeeperMark` (`:62-64`) when keeper and not single/picked/out: label `Keeper, picked by you` or `Keeper, the engine's best of the burst`.
8. **Rank badge** `#N` (`:65`) when ranked and not keeper/single. Title/aria `Burst candidate #{rank}` / `Burst candidate number {rank}`.
9. **Rejected/Culled mark** `.state-mark` (`:66-70`): icon `x` or `eye` + `Rejected` / `Culled`; title = cull detail or reason.
10. **Reject icon button** `.icon-btn` (`:71-72`): `aria-label` `Reject` / `Undo reject`, title `Reject (X)` / `Undo reject (U)`, icon 14.
11. **Status tag** `.stack-count` (`:73`) when `frame.status !== 'done'` (e.g. `error`, `pending`).
12. **Body** (`:75-78`): file caption `.cap.selectable` (title = full path) then `FrameChips`:
    - plate `.fact.plate`
    - number `.fact.number` `#{number}`
    - vehicle `.tag`
    - colour `.tag` with colour swatch `i.swatch`
    - team `.fact.team`
    - keep note `.tag` with title.

Grid container (`:157-171`): `.grid-wrap` (`selecting` class), inner `.grid-inner` `role="listbox"` `aria-label="Photographs"`, fixed inner height `rows*rowH-GAP`, `empty` node when no frames.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Click card | `onSelect(id)`; also `onToggle(id, mods)` when selecting or Shift/Ctrl/Cmd | `PhotoGrid.tsx:39-43` |
| Double-click card | `onOpen()` → `Review.openViewer` → `setView('loupe')` | `:43`, `Review.tsx:481` |
| Checkbox | `onToggle(id, native mods)`; stops card click | `:45-50` |
| Suggested pill | `onPick(id)` = `rv.mark({picked:true})`; stops click | `:59`; `Review.tsx:386` |
| Reject button | `onReject(id, !cull)` → `Review.decide({rejected})` → `rv.mark` | `:72`; `Review.tsx:302-309` |
| Wheel / scroll | rAF-throttled `scrollTop`; window recomputed | `:113-124`, `:140-141` |
| Resize | `ResizeObserver` → cols, card width, row height | `:126-132`, `:134-138` |
| Selection moves | scroll the selected card into view (smooth unless reduced motion) | `:143-155` |

IPC: the grid itself calls none. Decisions go `rv.mark` → `useReview.markMany` → `engine.mark` →
`crates/conrod-ui/src/bridge/api.rs::mark` (`mark` action); thumbs go through `asset(thumb_path)` (Tauri
asset protocol) → Slint `ThumbService` (`L30`).

conrod-view logic: `conrod_view::grid` (`columns`, `rows`, `at`, `step`, `end`, `visible`, `window`,
`reveal`, `max_scroll`, `zoom`, `clamp_cell`, `laid`, `slider_at`, `slider_cell`) and
`conrod_view::selection` (`click`, `toggle`, `range`, `add_range`, `prune_selection`, `select_all`).

Keys are owned above the grid (`useHotkeys.ts`): arrows 81-84, 0–5 88, X/P/U/B 89-92, S/Ctrl+A 93,
N 94, Enter 95, Space 96, G/E/C 97-99, +/− cell size 73. The React grid has no own key handler; focus
moves the selection.

## 4. Navigation

Entered as the Review page's grid view (`App.tsx:495-575`); left from Library or via an album crumb.
Leaves to Loupe (`Enter`, double-click, `E`, `Space`) or Compare (`C`); the Inspector (F8) and
Filmstrip (F6) are shell panes around it. Crumbs: `Library › <album> [› filename]`
(`slint-nav-parity.md` §1.3). Focus: `.card` is not tabbable in React; the selection ring is the
focus. Slint should keep one focus scope on the grid and expose `accessible-role: listitem` per cell.

## 5. Baseline PNGs

`target/slint/baseline/react/review-grid-dark.png`, `review-grid-light.png`,
`review-inspector-dark.png`, `review-inspector-light.png` (grid behind the inspector),
`menu-open-*.png` (grid with View menu), `toast-*.png` (decision toast over the grid).

## 6. Lane split advice

The plan's L31 is more than ~600 lines of Slint once the cell states are complete. Split:

- **L31a — virtualized grid shell**: `src/models/rows.rs`, `src/models/cells.rs`,
  `ui/panel/photo-grid.scroll` part of `photo-grid.slint` (`ScrollPane` + `ScrollBand` + cell
  placement + reveal), `src/screens/grid_ctl.rs` (window/scroll/selection/keyboard).
- **L31b — ThumbCell**: `ui/panel/thumb-cell.slint` (picture, caption, chips, star pill,
  keeper/suggested/rank/state marks, reject button, hover stars + keep/cull), plus the
  hover-affordance callbacks in `grid_ctl.rs`.

Boundary: `photo-grid.slint` owns layout and scrolling only; every per-frame visual lives in
`thumb-cell.slint` and takes plain properties (`frame`, `facts`, `selected`, `flash`, `hovered`).

## 7. Dependencies and gaps

Depends on: L12 kit (`Stars`, `Pill`, `Chip`, `ScrollPane`, `DragEdge`), L24 layout/selection
math, L30 `ThumbService` + `PreviewService`, L34 shell panes, L43 for the detection category filter
(only if the cell shows box counts).

Gaps:
- React `asset()` URLs (Tauri asset protocol) have no bridge equivalent; L30's image services are
  the replacement, but no `api.rs` function returns a thumb path for a frame.
- `CELL_STEPS` (5 sizes) exists only in `frontend/src/lib/layout.mjs:122`; `conrod-view::grid` has
  `zoom`/`clamp_cell` but no ported step table.
- `PhotoGrid` has no keyboard handler of its own; all nav keys live in `useHotkeys`. `hotkeys.rs`
  must keep the same suppression rules (`hotkeyScope.mjs`).
