# L43-detections · DetectionsTable

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.
Plan wants a Cells-virtualized table; React today renders the filtered list directly.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Detections table | `frontend/src/components/DetectionsTable.tsx` | 1-684 (labels 18-31, categories 33-59, props 61-75, counts/filter 92-127, evidence 129-205, header/tabs 207-267, list 269-681) |
| Editable attributes | `frontend/src/lib/types.ts` | `ATTRIBUTE_KEYS`, `Detection` |
| Entry-list checks | `frontend/src/lib/entryCheck.mjs` | `entryNote`, `numberCars`, `numberKey`, `readAlternative`, `sharedNumberNote`, `vehicleName` |
| Attribute parsing | `frontend/src/lib/review.mjs` | `parseAttributes` |
| CSS | `frontend/src/styles/screens.css` | 464-465, 556, 567, 574-586, 595, 604, 620-630, 637-640, 649, 659-669, 677, 691-699, 707, 715, 722-724, 736, 744, 752, 759, 767-777, 784-793, 801-814, 823-842, 849-853, 863, 874-886, 894, 907- |

## 2. Element inventory (visual order)

1. **Header** `.detections-header` (`DetectionsTable.tsx:210-267`): `Detections` heading + total badge.
2. **Category tabs** `role=tablist` `aria-label="Detection categories"` (`:217-266`): `All {n}`, `Vehicles {n}`, `Animals {n}`, `People {n}`, `Eyes {n}` (each only when count > 0; titles `Show all detections`, `Show vehicle detections`, `Show animal detections`, `Show person & face detections`, `Show eye landmarks`).
3. **List** `.detections-list` (`:270-681`). Empty: `No detections in this frame` / `No detections in this category` / the caller's `emptyMessage`.
4. **Detection card** `.det-card.det-card-{cat}` (`:324-677`), `selected`/`hovered`/`background` classes:
   - Avatar `.det-avatar.cat-{cat}`: crop image (lazy) or category icon (`car`, `paw`, `person`, `plate`, `eye`), 20 px.
   - Title row: `span.det-pill.pill-{cat}` = `d.cls`; plate chip; entry badge (`badge-entry` / `badge-unlisted`, title = note); `OCR` badge (title `Only OCR read this number; the vision model has not confirmed it.`); `Best` badge with keeper tick; `panned`; `Background subject: not checked` (title explains never rated/picked/read); cull reason badge.
   - Sub line: primary title (`make model`, person name, `Face #{n}`, `Person #{n}`, `Eye #{n}`, `{kind} #{n}`) + `· {team · driver · body · colour · country · #number}` or `· {w}×{h}px`.
   - Metrics: sharpness 3 dp, tone class `sharp`/`fair`/`soft` (≥.75 / ≥.5 / else), meter bar; title `Focus score: {score}`.
5. **Selected drawer** `.det-drawer` (`:383-676`, stops card click):
   - Shared-number note (`role=note`).
   - **Seen before** box: badge `Seen before · {n}% match`, plate + make/model, `Fill known` button → `onEdit` with plate/make/model/colour/team/race_number/driver/country.
   - **Group suggestions** box: head `Group suggestions`, `{n} sightings`, `{n}% agreement`; per field label + value chips with counts (`Seen in {n} photos`), click → `onEdit({key: value})`.
   - **Known person match** box: `Seen before?`, name · country · `{n}% match`, `Use name` → `onEdit({person_name, country})`.
   - **Editable form** (`onEdit` present): vehicle → `Sponsors` comma input (placeholder `Comma-separated names`) + grid of `ATTRIBUTE_KEYS` inputs labelled Plate/No./Make/Model/Colour/Team/Driver/Country/State/Body; model may carry `suggested` tag (title `Judged from the subject's shape only. Check before relying on it`); person → `Name`, `Country`; landmark → read-only `Type`, `Dimensions`, `Sharpness`. Inputs save on blur when changed, Enter blurs, placeholder `-`.
   - **Read-only grid** (no `onEdit`): Make, Model, Team, Driver, Person, Country, Dimensions, Sharpness, Sponsors tags.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Tab click | `onFilterChange(cat)` | `:221` etc. |
| Card click | `onSelect(selected ? null : id)` | `:328` |
| Hover enter/leave | `onHover(id)` / `onHover(null)` | `:329-330` |
| Field blur (changed) | `onEdit(id, {key: value})` → `Review.onEdit` → `api.rs::edit_detection` | `:532-537` |
| Sponsors blur | `onEdit(id, {sponsors: string[]})` | `:498-503` |
| Evidence chip | `onEdit(id, {key: value})` | `:440` |
| Fill known / Use name | `onEdit(id, {...})` | `:401-412`, `:469-474` |
| Enter in input | blur (commits) | `:495-497`, `:529-531` |

Evidence computation (`:129-205`): peers by `group_key` or same burst + same identity; suggestions
are the most common values per evidence field; `seen` = `known_match` or a plate/race-number/make+
model+colour match against `known`. conrod-view: `review.rs::parse_attributes`, `entry_check.rs`
(`entry_note`, `number_cars`, `number_key`, `read_alternative`, `shared_number_note`, `vehicle_name`),
`cells.rs` for the virtual window.

## 4. Navigation

It lives inside the Inspector's `Subjects` tab (L42) and in the Review sidebar's detection state
(selected/hovered shared with the loupe overlay via `Review.tsx:475-479`). Focus: tabs, then cards;
the drawer is inline, not a sheet.

## 5. Baseline PNGs

`target/slint/baseline/react/review-inspector-dark.png` / `-light.png` (Photo tab open by default;
the Subjects tab must be reached by a click), `viewer-1to1-boxes-*.png` (box selection shared).

## 6. Lane split advice

Likely >600 Slint lines. Split:

- **L43a — table header, tabs and cards**: `ui/panel/detections.slint` (header/tabs/list/card
  summary/metrics); `src/screens/detections.rs` (counts, filter, selected/hovered).
- **L43b — selected drawer and editing**: `ui/panel/detection-edit.slint` (seen-before, group
  suggestions, person match, edit fields, read-only meta); `src/screens/detection_edit.rs` (edit
  dispatch, suggestions).

Boundary: the card component ends at the metrics row; the drawer is a sibling component.

## 7. Dependencies and gaps

Depends on: L41 (detection state, `onEdit`), L42 (host tab), L12 kit (`TextField`, `Chip`,
`Select`), L24 (`review.rs`, `entry_check.rs`, `cells.rs`).

Gaps:
- Plan says "Cells-virtualized" (`slint-port.md:1147`), but React maps every filtered detection
  (`DetectionsTable.tsx:276`). Decide: parity (plain list) or the plan's virtualization.
- No `api.rs::describe_image` (used by L42), but `edit_detection` exists.
- Crop images use `asset(crop_path)`; `CropService` (L30) is the replacement.
- `ATTRIBUTE_KEYS` and Labels live in `types.ts` / this file; no `conrod-view` constants module.
