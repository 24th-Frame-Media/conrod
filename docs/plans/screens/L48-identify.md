# L48-identify · Identify page + Decider lane

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.
Lane brief: `slint-port.md:1152`.

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Identify page | `frontend/src/screens/Identify.tsx` | 1-35 |
| Identify worker card + detail | `frontend/src/components/IdentifyParts.tsx` | `Chips` 33-46, `FieldCell` 48-64, `IdentifyLane` 71-193, `IdentifyDetail` 196-278 |
| Two-local-model concurrency UI | `frontend/src/components/IdentifyConcurrency.tsx` | 1-68 |
| Decision model lane | `frontend/src/components/DeciderLane.tsx` | 1-156 (`Answer` 12-27) |
| Ingest page host (identify mode) | `frontend/src/screens/Ingest.tsx` | 160-736 |
| Identify progress hook | `frontend/src/state/useIdentifyProgress.ts` | 1-32 |
| Decider progress hook | `frontend/src/state/useDeciderProgress.ts` | 1-20 |
| Identify flow model | `frontend/src/lib/identifyFlow.mjs` | 1-276 |
| Decider words | `frontend/src/lib/decider.mjs` | 1-128 |
| Vision off reasons | `frontend/src/lib/vision.mjs` | 1-90 |
| CSS | `frontend/src/styles/screens.css` | 2373-2448, 2457-2566 |
| CSS | `frontend/src/styles/ingest.css` | 5-31, 137, 148-154, 167-170, 211-234, 275-290, 297-375 |
| CSS | `frontend/src/styles/surface.css` | 6-7, 15-17, 39, 76-91, 123 |

## 2. Element inventory (visual order)

**Idle** (`Ingest.tsx:255-262`): eye icon, `No identification is running`, `Start one from an album
with Identify, or watch a finished one from Review.`, skipped stage holds, `Back to review`.

**Running** (same hero as L47, eyebrow `Identify`):
1. Hero: album label, sentence (`All {subjects} named` / step), vision-off reason, shared-card note, state chip, actions `Pause`/`Resume` (title `Pause after the photos in hand.` / `Continue where it stopped.`), `Skip {stage}` button, `Stop reading` / `Stopping…`; overall bar `Identification progress` + `%`.
2. Found line: `{subject} read`, `Still to read` (or run-level counts).
3. Step strip, stage holds.
4. Failed stages / identify summary (`:518-541`): `{n} {subjects} read in {time}` or `{n} frames judged…`, stopped `Stopped at {percent}% · …`, error `Reading did not finish`; actions `Continue reading …`, `Back to review`.
5. Recent strip (`Recent {subjects}`, newest first).
6. Details fold → flowchart → workers:
   - **Identify lane** (`IdentifyParts.tsx:142-191`): header `Worker NN`, stage chip, source chip, confidence (entry words or `%`), live dot; viewfinder (image or `Opening the RAW…` / `This worker has no {subject} yet.`); file caption; number `#N`; title make/model or OCR/vision-off/`Reading…`; colour · plate; fields `Make & model`, `Plate`, `Colour`, `Team` (values, `reading…`, `None`, `Waiting for vision`, `Vision off`); action tags; failures; vision-off action button; click opens detail.
   - **Identify detail** (`:196-278`): left big view, file, number + source, facts, confidence bar; right `Asking` (prompt mono), `Model says` (pretty reply), action tags, `Chips` (`no/make/model/team/colour/plate`), `Trace` numbered lines or `No trace yet`.
   - **Decider lane** (`DeciderLane.tsx:110-155`): header `Decider` + state (`paused`, `loading`, `deciding`, `ready`, word); row model/device, `{time} / frame`, last answer; viewfinder; `Frames`, `Failed`, `Per frame`, `GPU slots` counters; `Moments` panel with each answered question (`dec-q`, pick + `%`, bars) and pending `deciding…`; foot model · time · tokens. Layouts `hero`, `card`, `tile`.
7. Worker panel rail: Decision/Vision seats when both models are local (`IdentifyConcurrency` also shows the VRAM warning `Card {card} · Decision {d} · Vision {v} · together {sum}` / `both fit`, seat inputs).

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Pause/Resume identify | `onPauseIdentify` / `onResumeIdentify` | `Ingest.tsx:421-429` |
| Stop reading | `cancel_operation('Identifying:{job}')` | `:435`; `api.rs:200` |
| Skip stage | `stage_skip` via `SkipStageButton` | `:430-434`; `api.rs:172` |
| Continue reading | `onContinueIdentify` (resume stage) | `:536-537` |
| Back to review | `onReview` | `:538` |
| Pick car card | open detail (`displayItem`) | `:398`; `IdentifyParts.tsx:146` |
| Vision action | `onVisionAction(id)` → settings or album vision | `Ingest.tsx:673`; `vision.rs` |
| Worker seats | `saveSettings({identify_decision_workers / identify_vision_workers})` | `WorkerPanel.tsx:77-84` |
| Decider lane | read-only from snapshots | `decider.rs` |
| Detail trace/reply | read-only | `IdentifyParts.tsx:254-273` |

conrod-view: `identify_flow.rs` (`worker_lanes`, `visible_worker_lanes`, `worker_grid_mode`,
`display_item`, `display_path`, `pretty_reply`, `source_label`, `confidence_percent`,
`confidence_tone`, `progress_percent`, `elapsed`, `rate_label`), `decider.rs` (`decider_for_job`,
`decider_word`, `percent`, `bar_tone`, `ms_words`), `identify.rs`, `surface.rs`
(`concurrency_view`), `vision.rs` (`vision_off_reason`, `vision_lane_words`, `vision_header`),
`stage_state.rs`, `engine_text.rs`.

## 4. Navigation

Reached from Review's stepper `Watch identification`, from an album row whose scan finished but
reading stopped, and from the Identify action. Leaves to Review (`Back to review`), Library, or
Settings (vision setup). Crumb tail `Identify` (`slint-nav-parity.md` §1.3). No right pane;
sidebar stays.

## 5. Baseline PNGs

`target/slint/baseline/react/identify-workers-dark.png` / `-light.png`, `ai-settings-*.png`
(vision services), `menu-open-*.png`.

## 6. Lane split advice

Likely >600 Slint lines. Split:

- **L48a — hero, lanes grid**: `ui/panel/identify.slint` (hero/summary/strip, worker grid, density,
  filter, overflow), `src/screens/identify.rs` (phase, lanes, counts).
- **L48b — detail + decider + concurrency**: `ui/panel/identify-detail.slint` (Asking / Model says /
  Chips / Trace), `ui/panel/decider-lane.slint`, `ui/panel/identify-concurrency.slint`;
  `src/screens/identify_detail.rs`.

Boundary: L48a renders the grid of lanes; L48b renders one lane's detail and the two-local-model controls.

## 7. Dependencies and gaps

Depends on: L47 (IngestScreen host, hero primitives), L30 (previews/crops), L12 kit
(`Section`, `ProgressBar`, `Segmented`, `TextField`), L24 (`identify_flow.rs`, `decider.rs`,
`surface.rs`).

Gaps:
- `useIdentifyProgress` / `useDeciderProgress` hooks have no Rust port; `pump.rs` snapshots are
  the source, but the per-album settling (`settle_decider`, `decider_for_job`) must be wired.
- `IdentifyConcurrency` reads `concurrencyView` (ported) but its seat inputs save through
  `save_settings`; the exact keys come from the snapshot (`decisionKey`/`visionKey`).
- `asset(displayPath(item))` → L30 image service.
- The detail card and frame detail are shared with L47; one of the two lanes must own the file.
- Vision action routing (album vision vs open Settings) spans L48, L52 and L34.
