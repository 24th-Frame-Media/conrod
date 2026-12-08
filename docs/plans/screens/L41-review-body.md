# L41-review-body · Review grid/stacks wiring, decisions, undo, multi-select

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Review screen body, verbs, bulk, banners | `frontend/src/screens/Review.tsx` | 205-1055, 1311-1401 |
| Review model (payload, selection, filters, undo) | `frontend/src/state/useReview.ts` | 1-238 |
| Undo history | `frontend/src/lib/undo.mjs` | 1-51 |
| Decision values / counts / stack decisions | `frontend/src/lib/decisions.mjs` | 1-56 |
| Keeper / rank / exclusion | `frontend/src/review.mjs` | 1-39 |
| Selection helpers | `frontend/src/lib/selection.mjs` | via `Review.tsx:51` |
| Bulk change builder | `frontend/src/lib/bulk.mjs` | 1-16 |
| Save queue | `frontend/src/lib/cullQueue.mjs` | 1-33 |
| Grid guard | `frontend/src/lib/gridGuard.mjs` | 1-11 |
| Hotkeys | `frontend/src/state/useHotkeys.ts` | 47-105 |
| CSS | `frontend/src/styles/screens.css` | 138-148, 276-279, 421-425, 1124-1168, 2795-2815 |

## 2. Element inventory (visual order)

1. **Scan banner** (`Review.tsx:1312-1325`): eye icon 16, `Scan in progress` + `· {percent}% of this step`, explanation `Review is showing the frames already measured…` + `About {eta} left in this stage.`, `Watch scan` button.
2. **Identify banner** (`IdentificationBanner` 83-117): spinner, title, `{percent}%`, `·`, current file, `({done} of {total})`, `Using {models}` (plate reader · OCR · VLM label · visual matcher), `Skip` button (title `Stop reading, keep what is read, and go to the album.`), 2 px progress bar.
3. **Bulk bar** (`:1327-1344`), when a selection exists: count, `Keep`, `Reject`, `Clear marks`, `Stars` + `StarControl`, `Clear selection`.
4. **Grid area** `.review-main` (`:1345-1362`): `StackGrid` or `PhotoGrid` (see L31/L32); loading overlay spinner + `Loading this album…`.
5. **Grid hint** (`:1363-1365`): `P keep · X reject · 1–5 stars · Tab next burst · ? all keys`.
6. **Empty / failed states** (`:681-702`): `No album open` + `Open library`; `Nothing matches these filters` + `Clear filters`; `Loading this album…`; `Waiting for the first frames…`; `No photos yet`; `No photos could be read` + `{count} files could not be read` + per-file name/reason + `Open library`.
7. **Review stage** (`:1384-1400`): loupe or compare + filmstrip (L33/L45).

The payload content (frames, facts, chips, pills) is in L31/L32; this lane owns what surrounds and drives it.

## 3. Behaviour

**Verbs object** (`Review.tsx:557-652`), one function per key:
- `stepFrame(delta, repeat)` `:560-606`: flat → `stepFlat`; grid stacks → within stack, open strip on entering, close on ← from first, cross-stack arrows when `crossStacks`; loupe same; compare moves the right pane.
- `stepBurst(delta)` `:607-612`: flat → `stepRow(cols)`; else `stepStack`.
- `nextBurst` / `nextUndecided` `:613-614`, `jumpStack` `:498-502`, `jumpUndecided` `:503-511`.
- `enter` `:615-620`: expand a closed multi-frame stack, else open loupe.
- `escape` `:621-625`: clear multi-select → leave loupe/compare → collapse stack.
- `mark(values)` `:626-636`: target = compare frame or current; records `settled`; auto-advance `advanceFrom` (X → next undecided in burst, P → next burst); `decide`; flash; `goTo`.
- `stackAction(mode)` `:534-555`: whole group via `stackDecision`, one `markMany` (one undo step), then next undecided stack.
- `toggleSelection` / `selectAll` `:341-345`, `:334-338`.
- `undo` / `redo` `:642-651`: `rv.undo()` returns frame; toast `Undone · {photo}` / `Redone · {photo}`, go + flash.

**Multi-select** `:279-345`: `picked: Set<number>`, `picking`, anchor; click toggles or Shift range (`selection.addRange`); scope string resets on album/filter/order/group change; prune when frames change; `bulkApply` `:347-358` → `rv.markBatch(bulkChanges(ids, values))` (optimistic, one undo step, failures restored + toast).

**Decisions** (`useReview.ts:146-225`): `applyMany` patches locally then queues `engine.mark` (`cullQueue` one at a time); `markMany` records undo entries (`capture`), clears redo, at 500 entries raises `undoLimitHit` (toast `Undo limit reached…`, `Review.tsx:290-296`); `markBatch` uses `Promise.allSettled` and restores failures; `undo`/`redo` replay `applyMany`.

**Refresh**: on album open `refresh()` + `filling` (`useReview.ts:92-94`); rerun completion effect toasts and refreshes (`Review.tsx:243-258`).

Bridge: `api.rs::mark`, `review` (typed `EngineApi::review`), `filling`, `edit_detection`, `write`.
conrod-view: `review.rs` (`build_facts`, `why_note`, `cull_detail`, `parse_attributes`, `frame_excluded`, `burst_top_ranks`), `decisions.rs` (`apply_decision`, `stack_decision`, `reviewed_stacks`, `decision_counts`, `low_star_badge`), `undo.rs` (`capture`, `at_limit`, `record_batch`, `undo`, `redo`), `stacks.rs`, `selection.rs`, `navigation.rs`, `moments.rs`, `taste.rs`.

Keys (`useHotkeys.ts`): `Tab` 80, arrows/J/K 81-84, `0–5` 88, `X/Del` 89, `P` 90, `U` 91, `B`/`Shift+B` 92, `S` 93, `N` 94, `Enter` 95, `Space` 96, `G/E/C` 97-99, `Ctrl+A` 58, `Ctrl+Z` 60-65, `Esc` 71. Suppressed in typing fields/Alt (`:55`), Enter/Space on chrome (`:70`), decisions while a dialog is open (`:87`).

## 4. Navigation

Review page body. `G/E/C` switch view (grid/loupe/compare); `Esc` ladder as above. Crumbs stay on
the album crumb; frame crumb appears when selected (`App.tsx:468-475`). Focus: selection ring is the
focus; on view change focus leaves sidebar/inspector (`Review.tsx:437-442`).

## 5. Baseline PNGs

`review-grid-*.png`, `review-stacks-*.png`, `review-burst-expanded-*.png`,
`review-inspector-*.png`, `toast-*.png` (decision toasts), `menu-open-*.png`.

## 6. Lane split advice

Far more than ~600 Slint lines. Split:

- **L41a — review model and command loop**: `src/screens/review.rs` (payload load, selection,
  filters, undo/redo, multi-select, bulk apply, auto-advance), `ui/panel/review.slint` (banners,
  bulk bar, hint, empty/failed states). No grid/cell visuals.
- **L41b — grid wiring and view switching**: `src/screens/review_view.rs` (grid vs stacks, expanded
  stack, loupe/compare switch, filmstrip hookup), `ui/panel/review-stage.slint` (grid host,
  stage overlay, loading).

Boundary: L41a owns state and key verbs; L41b owns which L31/L32/L33/L45 component is mounted.

## 7. Dependencies and gaps

Depends on: L31, L32, L40 (toolbar), L42 (inspector), L44 (sheets), L45 (loupe/compare), L12 kit,
L24 selection/undo math.

Gaps:
- `bulk.mjs`, `cullQueue.mjs`, `gridGuard.mjs`, `sideFilters.mjs` have no `conrod-view` modules
  (addendum says L40/L41 port them; the modules are not in `crates/conrod-view/src/lib.rs`).
- `useReview` is a React hook with optimistic patching; Slint needs the same state in
  `src/screens/review.rs` (no direct port).
- `engine.mark` is one call per frame; no batch endpoint exists (comment `useReview.ts:155-158`),
  so the Slint controller must keep the same queue semantics.
- `window.prompt` for rename and `window.confirm` in sheets have no Slint counterpart.
