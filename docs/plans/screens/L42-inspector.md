# L42-inspector · Inspector sections FRAME / CULL / SHARPNESS / COMPOSITION / SUBJECTS / TASTE

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Inspector | `frontend/src/components/Inspector.tsx` | 1-266 (`filterByKind` 54-61, head 116-125, decide 127-142, tabs 144-148, Photo 151-193, Subjects 195-225, Burst 227-262) |
| Head words (car title/detail, position, shot lines, star source) | `frontend/src/lib/inspector.mjs` | 1-40 |
| Shot rows and formats | `frontend/src/lib/shot.mjs` | 1-117 |
| Framing labels | `frontend/src/lib/composition.mjs` | `compositionLabels` |
| Subject words | `frontend/src/lib/subjects.mjs` | `SUBJECT_WORDS` 10-26, `subjectWords` 123 |
| Taste score | `frontend/src/lib/taste.mjs` | `tasteOf` 9-15 |
| Moments (tags, lift note) | `frontend/src/lib/moments.mjs` | `momentsOf`, `liftNote`, `describe` |
| AF label | `frontend/src/lib/viewer.mjs` | `af_label` |
| Detections table | `frontend/src/components/DetectionsTable.tsx` | L43 |
| CSS | `frontend/src/styles/screens.css` | 356-401 |
| CSS | `frontend/src/styles/base.css` | 479-481 |

## 2. Element inventory (visual order)

Empty (`Inspector.tsx:88-94`): `.inspector` `aria-label="Selected photograph"` + `Select a photo`
or `Results appear here while the scan runs`.

Filled:
1. **Head** `.insp-head` (`:118-125`): `h2.insp-title` (car title or file name, title = path), sub line (car detail), `.insp-file.mono` = file + `· {position}` (`Frame 3 of 12 · burst 2 of 40`), camera · settings line, taken line, status tag when not done.
2. **Decide** `.insp-decide` (`:127-136`): `Keeper` + `P` (aria-pressed), `Reject`/`Undo reject` + `X`.
3. **Stars** `.insp-stars` (`:137-141`): `StarControl`, measured source text (`starSource`), `Clear` + `U` link (title `Back to the measured rating (U)`).
4. **Why note** `.inspector-why` (`:142`) when the album has a plain-words verdict.
5. **Tabs** `.insp-tabs` `role=tablist` (`:144-148`): `Photo`, `Subjects` + count badge, `Burst`.
6. **Photo tab** (`:151-193`):
   - `Framing` section: composition chips (`tag` / tone class), title `Composition: measured framing, balance, background and leading lines. Nothing is culled.`
   - `Moments` section: sure tags, `Maybe: {moment}`, `Peak of burst`, lift note.
   - `Details` section `dl.meta`: `Size` (W × H or `None`), `Focus` (rating 3 dp or `None`), `Burst` (key or `None`), `AF box` (af label, title `Camera's autofocus area`), then shot rows minus Camera/Lens/Focal/Aperture/Shutter/ISO/Taken, then path mono, error text.
   - Taste line `Taste {score}` (title `Learned taste: ranks this frame against its burst. A sort signal, not a keeper.`).
7. **Subjects tab** (`:195-225`): `Identify` button (title `Ask about this photo. Nothing is saved.`) + guess text; people note `People boxes are shown but people reading is off for this album`; `DetectionsTable` with empty messages `No {subjects} found in this photo` / `No subjects found in this photo`.
8. **Burst tab** (`:227-262`): head `N frames · K keepers` + low-star tag; `Keep this, cull the rest` `B` and `Cull burst` `Shift B`; frame list rows (thumb, file, keeper tick, stars) or `This photo is not in a burst.`.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Tab click | local tab state | `Inspector.tsx:145-147` |
| Keeper / Reject / star / Clear | `onMark(values)` → `Review.decide` → `rv.mark` → `api.rs::mark` | `:129-140`; `Review.tsx:302-309` |
| `Identify` | `call('describe_image', {path})`; shows `Asking…`, joined make/model/colour/#number or `Nothing recognised`; error `Could not ask: {error}` | `:78-86` |
| Detections edit | `onEdit` → `api.rs::edit_detection` | L43 |
| Burst actions | `onStackAction('keep'|'cull')` → one `markMany` | `Review.tsx:534-555` |
| Burst frame click | `onSelectFrame(id)` | `:247` |

conrod-view: `shot.rs` (`shot_rows`, `format_shutter/aperture/focal/bytes/ev/distance/taken`),
`composition.rs` (`composition_labels`), `subjects.rs` (`subject_words`), `taste.rs` (`taste_of`),
`moments.rs` (`moments_of`, `lift_note`, `describe`), `viewer.rs` (`af_label`), `review.rs`
(`cull_words`, `why_note`, `frame_excluded`).

## 4. Navigation

Right pane of the Review page only (`App.tsx:577`), toggled by `F8` or the decide strip's
`Details` button; resizer + edge chevron (L34). It follows the selected frame, or the focused
compare pane (`Review.tsx:473-474`). Focus order: head → decide → stars → tabs → tab body.

## 5. Baseline PNGs

`target/slint/baseline/react/review-inspector-dark.png` / `-light.png` (Photo tab),
`compare-*.png` (inspector with compare), `identify-workers-*.png` (identify side panels).

## 6. Lane split advice

Likely >600 Slint lines with three tabs. Split:

- **L42a — head, decide, stars and Photo tab**: `ui/panel/inspector.slint` (head/decide/stars/tabs
  frame) + Photo section (Framing, Moments, Details, taste); `src/screens/inspector.rs` head words.
- **L42b — Subjects and Burst tabs**: `ui/panel/inspector-subjects.slint` (Identify button,
  DetectionsTable host, people note), `ui/panel/inspector-burst.slint` (burst actions + frame list).

Boundary: `inspector.slint` owns the head/tabs; each tab is its own component file.

## 7. Dependencies and gaps

Depends on: L41 (selection, mark), L43 (`DetectionsTable`), L12 kit (`Stars`, `Pill`, `Section`,
`Tabs`), L24 (`shot.rs`, `composition.rs`, `taste.rs`, `moments.rs`).

Gaps:
- `frontend/src/lib/inspector.mjs` has **no** `conrod-view` module (`carTitle`, `carDetail`,
  `positionLine`, `shotLines`, `starSource` missing). Add `conrod-view/src/inspector.rs`.
- `describe_image` is not in `bridge/api.rs` yet (raw call in React).
- Inspector reuses `DetectionsTable`'s `getCategory`, which is L43's.
- `asset()` crop/thumb URLs → L30 image services.
