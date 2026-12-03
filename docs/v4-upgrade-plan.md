# Conrod v4 upgrade plan

Goal: Conrod speaks the v4 vocabulary exactly, so the Decider v4 and Spotter v4 models can ship.

Written 2026-12-03 against `wt/linux` @ `2ff66e3` (race-number class letters already in).

## What "accept v4" means

1. The Decider's request for a frame is **byte-identical** to the v4 request the model was
   trained on: same context sentence, same moment questions in the same order, same
   strength question, same 24 shoot-type choices.
2. Every v4 preset exists in Conrod, with a policy (blur, faces, min box), a UI label and a
   VLM prompt where the preset reads subjects.
3. Reading still works: the VLM reply fields v4 asks for are stored and shown.

## The baseline it started from (verified at `2ff66e3`)

- **Contexts**: 28 of the 40 presets were shared with v4, and their `prompt_context()`
  strings are character-identical to `data/v4_moment_vocab.json`. The 12 v4-only
  presets were missing.
- **Constants**: `FRAME_EDGE 1280`, `PEAK_EDGE 640`, `PEAK_FRAMES 8`, `TYPE_SAMPLE 8`,
  `TYPE_FRAMES_PER_BURST 3` all match v4.
- **Request shape**: `decision::moment_request` emits one `noul` per vocabulary item, in order,
  then the `strength` score question; `type_request` emits one `choice` question. Same shape as
  the v4 export.
- **VLM reply fields**: `colour`, `description`, `is_competition`, `confidence` (as
  `vlm_conf`), `number(s)`, `plate`, `visible_text`, `make/model/evidence` were already parsed
  and stored. v4 adds no new vehicle field beyond these.
- **Gaps in the reply parser**: `action` was restricted to Conrod's 11 tags; v4 lists ~25.

## Gaps

Each row is what the baseline lacked; the last column is the phase that closed it.

| Area | Baseline | v4 | Where | Phase |
|---|---|---|---|---|
| Presets | 28 | 40 (v4 exactly) | `conrod-core/src/profile.rs`: enum, `ALL`, `name`, `label`, `policy`, `from_name` | 1 |
| Moment vocabulary | 98 entries | 342 v4 entries (221 unique keys) | `conrod-core/src/moments.rs` | 1 |
| Shoot types | 10 | 24 | `conrod-engine/src/moments.rs` `TYPE_CHOICES` | 2 |
| VLM prompts | 4 files, chosen by subject class | 12 files, one per subject group | `conrod-io/src/prompts/`, `vlm::vehicle_prompt_fit` | 3 |
| Action tags | 11 | ~25 in the prompt text, 38 accepted | `conrod-io/src/vlm.rs` `VEHICLE_ACTION_TAGS` | 3 |
| Detector subject mapping | road/aircraft/bicycle/player | + train, ship, heavy vehicle, wildlife | `vlm::SubjectKind::from_class` | 3 (heavy vehicle only; train, ship and wildlife are still open) |

## Phases

Each phase ends with `cargo test -p conrod-core -p conrod-io -p conrod-engine` green and is a
separate commit on `wt/linux`. Nothing ships to `main` until the user says so.

### Phase 1 — Presets and vocabulary (the decider's contract)

1. `scripts/gen_v4_vocab.py` (repo `scripts/`, not the models repo): read
   `data/v4_moment_vocab.json`, write `crates/conrod-core/src/vocab_v4.rs`:
   - one `const` per preset slice, entries in JSON order (`key`, `label`, `ask`, `weight`),
   - shared moments deduplicated by key, so one constant per key,
   - `pub fn vocabulary(preset) -> &'static [Moment]` and `pub fn v4_context(preset)`.
   Generated file carries a "generated, do not edit" header and the JSON's version + baseline
   commit.
2. Add the 12 v4 variants to `ShootPreset` (`MotorsportDrift`, `MotorsportDrag`, `Rail`,
   `Maritime`, `HeavyVehicle`, `WildlifeMammals`, `Street`, `NatureMacro`,
   `MotorsportBikeRoad`, `MotorsportBikeDirt`, `MotorsportBikeStunt`, `MotorsportBikeMeet`),
   plus `ALL` (40), `name`, `label`, `from_name`, and a `policy` arm copied from the nearest
   relative (drift → motorsport, drag → burnouts, bike road → motorsport with bike targets,
   heavy → track, rail/maritime/street → mix, nature-macro → wildlife, wildlife-mammals →
   wildlife, meets/stunts → motorsport-meet style policy with cars and bikes on).
3. Point `moments::vocabulary` at the generated slices; delete the hand-written constants.
4. Routing presets: `ShootPreset::resolve(self, vehicle: VehicleKind) -> ShootPreset`, with
   `VehicleKind::{Car, Motorcycle, Unknown}`. Called by the moment judge
   (`conrod-io/src/moments.rs`), which at the baseline only knew a preset and a crop. The
   detector class reaches it from `conrod-engine/src/moments.rs` (it already picks the crops);
   `Unknown` resolves to `self` (the user's majority choice), never to an extra model call.
   `motorsport-meet` and `motorsport-bike-meet` route the same way; no other preset routes.
5. Tests: every preset has a name/label/policy; `name()` round-trips through `from_name`;
   vocabulary order matches `vocab_v4` (a test that reads the generated table, not the JSON);
   no preset has more than 24 questions; `resolve` maps car/motorcycle/unknown correctly and a
   routing preset never reaches `vocabulary()` unresolved.

**Acceptance:** a parity script (Phase 5 step 1) shows the request text equal to the export's
for every preset.

**Done** (commit `cd3bdb0`): 40 presets with a name, label and policy; `vocab_v4.rs` generated
from `data/v4_moment_vocab.json` and `moments::vocabulary` reads it; `ShootPreset::resolve`
routes the two meets, wired at the Decision stage in `51ccfbc`; the question cap is 24. Request
parity was closed in Phase 5.

### Phase 2 — Shoot types

`TYPE_CHOICES` → the 24 v4 **group** names `(name, description)` from the JSON, in JSON order,
and the suggestion validator updated (it already rejects names not in the list). A suggested
group maps to the preset the album opens with:

| Group | Preset |
|---|---|
| motorsport-car | `motorsport` |
| motorsport-bike | `motorsport-bike-road` |
| motorsport-meet | `meets` (routing) |
| others | the preset of the same name |

Tests: every v4 group name is accepted, an unknown one is rejected, the option order matches,
and each group maps to a preset that exists.

**Done** (commit `b252633`): `TYPE_CHOICES` is the 24 v4 groups in JSON order; a suggestion
stores the preset its group opens, and an unknown name is rejected.

### Phase 3 — Prompts and subject kinds (vehicles pack only)

The vehicles pack (cars, bikes, trucks and buses) is the only v4 pack that exists, so only its
reads change now. Rail, maritime, wildlife, street, astro, macro and cyclist get their own packs
and prompts later; until then those presets run on the generic models and no VLM read is
promised for them.

1. Adopt the v4 `car.txt`, `bike.txt` and `heavy_vehicle.txt` prompts verbatim (the spotter was
   trained on that text; the wording of "competition" does not matter, the tokens do).
2. Extend `SubjectKind` with `HeavyVehicle`; map detector classes `truck` and `bus` to it when
   the album's preset is `heavy-vehicle` (at the baseline every non-aircraft class was `Road`).
3. Widen `BIKE_ACTION_TAGS` to the v4 action set; unknown tags are still dropped. The union the
   three prompts can emit is 38 tags.
4. Keep the v4 aircraft and player prompts out of this phase (other packs).

**Acceptance:** a smoke run over one car, one bike and one truck crop returns a parseable reply,
and every v4 action tag survives the parser.

**Done** (commit `c56643c`): the car, bike and heavy-vehicle prompts are the v4 files verbatim;
`SubjectKind::HeavyVehicle` exists and is chosen for a truck or bus only in the heavy-vehicle
preset; the action set is the 38-tag union the prompts can emit. Aircraft and player prompts
stay with their own packs.

### Phase 4 — Surface

- Preset picker: the 12 new names/labels appear; existing saved albums keep their names.
- Old albums with `shoot_type = "motorsport"` still resolve (no rename).
- Developer override unchanged; `decider_quant=2b` still points at M2 until the v4 GGUF exists.

**Done** (commit `673bf36`): the picker and wizard show the five groups (Motorsport, Vehicles,
Portraits, Events & sport, Mixed) with the relabelled Meet (Cars) and Meet (Bikes); saved albums
keep their stored type names.

### Phase 5 — Verification before shipping

1. **Request parity**: a script that builds the request for one frame of each preset with
   Conrod's own code and diffs it against the matching row in
   `data/decider_v4_train.jsonl` (context, question order, ids, instructions, strength
   question, image count). Any diff is a bug in Phases 1-2.
2. **Model swap**: run the v4 GGUF in llama-server and compare its moment answers on the v4
   test split against the teacher's (the existing `eval_decider_m2.py` style harness).
3. **App smoke**: open a real album per group, run Decision, accept the suggestion, check the
   moment tags and the caption.

**Done so far** (commit `0d7b1d3`): `examples/request_dump.rs` and
`scripts/compare_v4_requests.py` diff Conrod's request against `data/decider_v4_train.jsonl` —
36 presets with 0 differences in state text, question ids, order, types, instructions or
options; Mix has no rows in the export. The model swap and the app smoke are still open.

## Categories screen (decided)

The Import sheet's `PROFILE_GROUPS` (`frontend/src/lib/types.ts`) and the first-run wizard
(`frontend/src/lib/wizard.mjs`) share one list. The old shape was 4 groups, each group header
being a preset itself; the header is the catch-all for that group. The new shape keeps exactly
that, with five groups and 40 presets:

| # | Group (header preset) | Hint | Presets |
|---|---|---|---|
| 1 | **Motorsport** (`motorsport`) | Numbers, plates, pans, moments | Track days, Rallies, Bike racing, Motocross, Drifting, Drag racing, Burnouts, Bike stunts |
| 2 | **Vehicles** (`heavy-vehicle`) | Parked cars, stock, trucks, boats, planes | Meet (Cars), Meet (Bikes), Dealership stock, Trains, Boats, Aviation |
| 3 | **Portraits** (`portrait`) | People and pets, faces on | Group photos, Couple photos, Pets |
| 4 | **Events & sport** (`event`) | Crowds, action, stage and arenas | Live shows (performers), Parties, Weddings, Concerts, Field sports, Court sports, Cycling, Action sports, Rodeo, Equestrian |
| 5 | **Mixed** (`mix`) | Street, landscape, wildlife, property | Street, Landscape, Macro, Birds, Mammals, Astro, Property listing, Condition report |

**Motorsport order by shoot format, not by vehicle:** track and race first (Track days, Rallies,
Bike racing, Motocross), then the action types (Drifting, Drag racing, Burnouts, Bike stunts).
Grouping the bike types together would separate bike racing from the track days it is shot like.
The stationary vehicle types moved to Vehicles.

**No filter row.** Eight rows fit without filtering, and a filter bar costs a click and a glance
during import. Each bike-only row carries a small `Bikes` tag instead.

**Vehicles sits second** and holds every vehicle type that is **not** motorsport: the two Meet
presets (parked and posed, routing car/bike per frame), Dealership stock (clean still car, one at a
time), and the other vehicles (heavy vehicles, trains, boats, planes). The Meet pair sits first in
the group because it is the most used of the six. That is what the word means
to the app's user, it keeps all stationary-vehicle work in one place, and it leaves Motorsport to
mean what it says: track, race, rally, drift, drag, burnouts and bike action. Group sizes after the
header: 8, 6, 3, 10, 8.

**Mixed is the group header, not an item.** That is today's pattern for the catch-all group and it
solves the "Mixed is not a place" problem: its hint and its header preset carry the catch-all, and
the list under it is places and nature.

**Hints stay about the shoot, not the implementation.** "Generic models for now" is not a hint a
photographer needs at import time; the app can show that on the album screen once a generic-model
preset is chosen.

## Risks

- **Question count**: presets go up to 22 moments + strength. The decider's prompt budget and
  its 255-choice readout are built for this (the teacher saw the same), but Conrod's local
  context trimming (`fit_hints`) must not cut vocabulary lines. Verify in Phase 5.
- **Vocabulary reuse**: keys shared across presets must share one constant, or weights drift
  apart. The generator deduplicates by key and fails on conflicting weight/ask text.
- **Preset policy is product behaviour**: a wrong `min_box`/blur for a new preset will cull
  real keepers. Copy from relatives, then tune on real albums.
- **Type choices**: the 24 names must match the JSON exactly or the decider's answer never
  validates (the suggestion is silently dropped).

## Decisions (user, 2026-12-03)

1. Labels follow the existing house style: one or two short Title-case words, plural common
   nouns where the preset is a kind of thing ("Track days", "Meet (Cars)", "Birds").

   | Preset | Label |
   |---|---|
   | motorsport-drift | Drifting |
   | motorsport-drag | Drag racing |
   | motorsport-bike-road | Bike racing |
   | motorsport-bike-dirt | Motocross |
   | motorsport-bike-stunt | Bike stunts |
   | heavy-vehicle | Heavy vehicles |
   | rail | Trains |
   | maritime | Boats |
   | street | Street |
   | nature-macro | Macro |
   | wildlife-mammals | Mammals |
   | motorsport-meet | Meet (Cars) |
   | motorsport-bike-meet | Meet (Bikes) |

2. Non-motorsport presets (trains, boats, street, macro, mammals) get their own models later;
   for now they use the generic models and the decider only. No VLM read is promised for them,
   and their prompts are deferred with their packs.
3. "Competition" carries no meaning in Conrod; adopt the v4 car, bike and heavy-vehicle prompts
   verbatim because the spotter was trained on that exact text.
4. Two Conrod-only presets mix cars and bikes, because one album usually has both:
   - **Meet (Cars)** (`motorsport-meet`, relabelled from "Car meets") and **Meet (Bikes)**
     (`motorsport-bike-meet`, relabelled from "Bike meets"). Both route, both state their
     majority in the label.

   Both meet presets are **routing presets**: they own no vocabulary. Each frame asks the
   questions of the v4 preset that matches the vehicle in it, so every request stays exactly in
   distribution.

   | Chosen preset (majority) | Frame shows a car | Frame shows a motorcycle |
   |---|---|---|
   | Meet (Cars) (`motorsport-meet`) | `motorsport-meet` | `motorsport-bike-meet` |
   | Meet (Bikes) (`motorsport-bike-meet`) | `motorsport-meet` | `motorsport-bike-meet` |

   **Routing is symmetric.** A car meet that turns up with bikes in it asks the bike questions for
   those frames, and a bike meet asks the car questions for the cars. The preset the user picks
   states the **majority**: it decides the album's label, policy and defaults, and it is the
   fallback when the vehicle is unclear.

   **How the vehicle is decided:**
   1. The detector's class, when it is trustworthy: `car`, `truck`, `bus` → car; `motorcycle` →
      motorcycle. No extra model call.
   2. Otherwise (`bicycle`, no vehicle box) the frame takes the chosen preset's own branch — the
      majority the user picked. No decider call, and a bike album whose bikes YOLO calls bicycles
      still routes to the bike questions.

   The context sentence sent with the request is the resolved preset's own v4 context, so the
   request is byte-identical to training on either branch.

   **Drifting is its own type.** A car stunt is not routed into `motorsport-drift`: drifting,
   burnouts and drag racing are already separate presets the user picks deliberately. The
   Conrod-only Stunts preset is therefore dropped, and `Bike stunts` stays the bike-stunt type.

   The user picks one preset and never chooses per frame. The auto suggestion keeps offering
   only the 24 group names the decider was trained to choose between.
   There are no Conrod-only presets in this phase.
