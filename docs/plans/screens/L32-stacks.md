# L32-stacks · StackGrid

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Stack grid + card + expanded drawer | `frontend/src/components/StackGrid.tsx` | `StackCard` 45-126, `StackGrid` 132-270 |
| Pure stack logic, layout, nav targets | `frontend/src/lib/stacks.mjs` | 1-250 |
| Expanded burst strip | `frontend/src/components/BurstFilmstrip.tsx` | 1-76 |
| Keep/cull pill | `frontend/src/components/DecisionPill.tsx` | 1-34 |
| Stars / keeper tick | `frontend/src/components/Stars.tsx` | 6-24 |
| Chips | `frontend/src/components/FrameChips.tsx` | 1-16 |
| Shot facts | `frontend/src/lib/review.mjs` | `filename`, `frameStars` |
| Low-star badge | `frontend/src/lib/decisions.mjs` | `lowStarBadge` |
| Composition labels in strip | `frontend/src/lib/composition.mjs` | `compositionLabels`, `stackClutter`, `panComparison`, `relativeCleaner` |
| Wiring / callbacks | `frontend/src/screens/Review.tsx` | 409-433, 660-668, 1346-1352 |
| CSS | `frontend/src/styles/screens.css` | 318-320, 331-347, 1044-1077 |

## 2. Element inventory (visual order)

`StackCard` root `article.burst-stack` (`StackGrid.tsx:66-67`), `role="listitem"`,
`aria-current` when selected, `title` = path (singleton) or the tone sentence. Classes:
`singleton`, `open`, `selected`, `suggested`, `tone-kept|tone-culled|tone-mixed`, `flash`, and
`rejected`/`culled` for a singleton.

1. **Layered cover** `.burst-layers` (`:68-110`), `--layers` = `min(count,4)`; thumbnail of the lead.
2. **Singleton variant** (`:70-84`): `DecisionPill` (✓ keep / × cull), `StarPill`, pan chip
   `panned`, sharp-end chip `{end} end sharp`, reject `.icon-btn` (`Reject`/`Undo reject`), state
   mark `Rejected`/`Culled`, status tag.
3. **Stack variant** (`:85-109`):
   - `StarPill` on the lead.
   - **Low stars** `.low-stars` `#N` when best < 4; title `No highly rated frame in this burst (best is {best}★)`.
   - **Culled count** `.culled-count` `Culled {culled}/{count}`; title `{culled} of {count} frames in this burst are culled. The rest are still in play.`
   - **Count badge** `.stack-count` = `count` or `count/total` (filtered); title `{count} frames` / `{count} of {total} frames match the filter`.
   - **Suggested keeper** `.suggest` (green pill, `KeeperMark inline` + `Suggested`); `aria-label` `Keep {stack}, the suggested keeper of its burst`.
   - **No keeper** `.no-keeper` text `No keeper`; title `All {count} frames in this burst are soft (best {best} of 5). Nothing here is worth keeping, so no keeper is proposed.`
   - **Keeper tick** `KeeperMark` label `Keeper, picked by you` / `Keeper, the engine's best of the burst`.
4. **Caption** `.burst-caption` (`:111-123`): singleton = file name + `FrameChips`; stack = `<b>{title}</b><span>{subtitle}</span>`.
5. **Expanded drawer** `.burst-expanded` (`:235-265`), only when the open stack is in view:
   - Head: `{title} · {N} frames[ of {total}]`, optional `· No keeper: all {N} frames are soft`, hint `In shooting order · ← → to move, Esc to close`.
   - Actions: `kept {kept} / {frames}`, low-stars badge, `Keep this, cull rest` (title `…(B)`), `Cull stack` (title `…(Shift+B)`).
   - `BurstFilmstrip` with composition chips (Cleanest background / Cleaner background / up to 3 labels), keeper tick, rank badge, `Culled` tag, star pill, file name, `DecisionPill`.

Empty: `empty` ReactNode (`:267`), from Review's empty/failed states (`Review.tsx:681-702`).

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Click card | `onToggle(stack)`: select lead (or current member); singleton opens loupe; else open/close drawer | `Review.tsx:660-668` |
| Suggested pill | `onPick(lead.id)` → `mark({picked:true})` | `StackGrid.tsx:95-101` |
| Reject (singleton) | `onReject(lead.id, !cull)` | `:76-77` |
| DecisionPill | `onDecide(id, values)` → `Review.decide` → `rv.mark` | `:72`, `:70` |
| Strip item click / dbl click | `onSelect(id)` / `onOpen()` | `BurstFilmstrip.tsx:51-52` |
| Strip pill | `onDecide(id, values)` | `BurstFilmstrip.tsx:70` |
| `Keep this, cull rest` / `Cull stack` | `onStackAction(stack, 'keep'|'cull')` → `Review.stackAction` → `rv.markMany` (one undo step) | `StackGrid.tsx:247-250`; `Review.tsx:534-555` |
| Scroll | rAF-throttled; visible rows recomputed | `StackGrid.tsx:161-169`, `191` |
| Selection / expansion changes | scroll into view via `scrollTopFor` | `:204-214` |

conrod-view: `conrod_view::stacks` (`build_stacks`, `make_stack`, `keepers_of`, `is_singleton`,
`suggestion_sizes`, `soft_bursts`, `keeper_ids`, `step_in_stack`, `step_stack`, `next_undecided`,
`stack_layout`, `visible_rows`, `scroll_top_for`, `review_order`) and `conrod_view::navigation`
(`step_in_stack`, `edge_frame_id`). IPC only through `api.rs::mark` (decisions).

Keys: `Tab`/`Shift+Tab` burst step, arrows, `B`/`Shift+B` stack actions, `Enter` expands a closed
stack (`useHotkeys.ts:80-95`; `Review.tsx:615-620`).

## 4. Navigation

It is the Review page's stacks view (`grouping != 'flat'`); entered by the Group select
(`Burst stacks`, `By vehicle`, `Duplicates`) on L40, or by `G` from loupe/compare. Leaving: `Enter`
on a singleton/inside strip → loupe, `G/E/C` view switch. Crumb is the album (filename crumb when a
frame is selected). The drawer belongs to the grid, not a sheet.

## 5. Baseline PNGs

`target/slint/baseline/react/review-stacks-dark.png` / `-light.png`,
`review-burst-expanded-dark.png` / `-light.png`, and `review-grid-*` for the flat variant.

## 6. Lane split advice

Likely >600 Slint lines (card states + drawer + strip). Split:

- **L32a — stack grid and cards**: `ui/panel/stack-grid.slint` up to the card; `src/screens/stacks_ctl.rs`
  layout/selection/scroll; card visual states (tone, suggested, no keeper, count, low stars).
- **L32b — expanded drawer + burst strip**: `ui/panel/stack-expanded.slint` (head, kept line,
  two bulk buttons), reusing L33's `filmstrip.slint` item; controller part for `expanded_h`
  measurement and strip scroll.

Boundary: `stack-grid.slint` renders cards only; `stack-expanded.slint` is a separate component
placed by the controller at `layout.expandedTop`.

## 7. Dependencies and gaps

Depends on: L31 (cell/image patterns, `LoadableImage` equivalent), L33 (`BurstFilmstrip` is in
L33's source list, but `StackGrid` imports it), L24 (`stacks.rs` layout), L12 kit
(`Pill`, `Stars`, `Chip`).

Gaps:
- `BurstFilmstrip` belongs to L33 by the lane table yet is required here. Either move it into a
  shared file (`ui/controls/film-item.slint`) or make L32 depend on L33's merge.
- `stackLayout`/`visibleRows`/`scrollTopFor` are ported (`stacks.rs`), but `expandedH` is measured
  from the DOM in React (`StackGrid.tsx:193-202`); Slint needs the drawer's `preferred-height`
  fed back through a property (no `ResizeObserver`).
- `StackCard` uses `title` tooltips; the kit's `TipArea` must be applied to every truncated caption.
