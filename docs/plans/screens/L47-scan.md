# L47-scan · Scan page: ingest lane, flowchart, workers, holds, pause/resume/stop

Status: planned. React is the content/behaviour reference; look follows `slint-port.md` §1.1–1.2.
Lane brief: `slint-port.md:1151` and S3 (566-583).

## 1. React sources

| Role | File | Lines |
|---|---|---|
| Scan page entry / notices | `frontend/src/screens/Scan.tsx` | 1-143 (`ScanNotice` 58-70, view switch 80-142) |
| Ingest screen (shared with Identify) | `frontend/src/screens/Ingest.tsx` | 1-736 (hero 401-459, steps 461-468, holds 470, queue 472-481, failures 483-496, summary 498-541, recent strip 543-587, details 589-732) |
| Scan worker lane + frame stage | `frontend/src/components/IngestLane.tsx` | 1-212 (`FrameStage` 20-60, `ScanLane` 91-149, `FrameDetail` 152-212) |
| Flowchart node | `frontend/src/components/FlowNode.tsx` | 1-131 |
| Worker count panel | `frontend/src/components/WorkerPanel.tsx` | 1-142 |
| Stage holds / skip button | `frontend/src/components/StageHolds.tsx` | 1-78 |
| Scan progress hook | `frontend/src/state/useScanProgress.ts` | 1-63 |
| Scan status hydration | `frontend/src/state/useScanStatus.ts` | 1-74 |
| Progress maths / ETA / pools | `frontend/src/lib/scan.mjs` | 1-290 |
| Run snapshot / workers | `frontend/src/lib/runSnapshot.mjs` | 1-239 |
| Stage names / parked / skipped | `frontend/src/lib/stageState.mjs` | 1-115 |
| Scan status view | `frontend/src/lib/scanStatus.mjs` | 1-74 |
| Failure words | `frontend/src/lib/scanError.mjs` | |
| Hero / step words | `frontend/src/lib/progressWords.mjs` | |
| Node builders | `frontend/src/lib/ingest.mjs` | 1-584+ |
| Surface model (nodes/controls) | `frontend/src/lib/surface.mjs` | |
| Decider lane words | `frontend/src/lib/decider.mjs` | 1-128 |
| Write promise | `frontend/src/lib/importSheet.mjs` | `writePromiseFor` |
| CSS | `frontend/src/styles/ingest.css` | 5-269, 280-290, 297-316, 332 |
| CSS | `frontend/src/styles/screens.css` | 2245-2246, 2256-2269, 2337-2350, 2394-2396, 2404-2446, 2557, 2566 |
| CSS | `frontend/src/styles/surface.css` | 6-7, 15-17, 39, 117-123 |

## 2. Element inventory (visual order)

**Notice states** (`Scan.tsx:58-136`):
- Queued: hourglass, `{album} is waiting its turn`, `Place {n} in line…` or `It starts as soon as…`, `Remove from queue`, `Library`.
- Stopped: `{album} stopped at {percent}%` or `{album} is indexed`, `{photos} left to read…`, `Resume scan`, `Review what is ready`, `Library`.
- Done: `{album} · {photos} read` (or `· {failed} could not be read`), write promise or error reason, `Retry failed photos`, `Review`, `Library`.
- Error: `ScanFailureBanner` with icon ×, title · label, message, `Resume`, `Library` (`Ingest.tsx:139-153`).

**Live page** (`Ingest.tsx:401-735`):
1. **Hero** (`:404-459`): eyebrow `Import`; `h2` album label; sentence (`stepName` + done/total + time left); notes (vision off, shared card, drive, `Review opens when the scan finishes…`); state chip (`Running`/`Paused`/…); actions `Pause`/`Resume`, `Stop` (title `Stop this run. Anything already read is kept and can be resumed.`) / `Stopping…`; overall bar `role=progressbar` + `%`.
2. **Found so far** (`Found` 99-111): subject count, `Keepers`, `Bursts`, `Soft`, `Numbers`, `Plates` (vision only).
3. **Step strip** (`:461-468`): numbered steps, state classes, off steps.
4. **Stage holds** (`StageHolds`): paused chips `{stage} is paused` + `Resume {stage}`; skipped chips + `stays skipped on later runs` + `Undo`.
5. **Queue lock** (`:472-481`): hourglass, `Next: {album}, {count} waiting`, `Remove {album}`.
6. **Failed stages** (`:483-496`): `These steps did not finish`, per-stage reason, `Try again`.
7. **Scan summary** (`:498-511`): check/×, summary line + subjects read + errors, detail, `Review`.
8. **Recent strip** (`:543-587`): `Just finished` / `Recent subjects`, newest first; frame cards (thumb with retry placeholder `Making the thumbnail`, verdict text, label, stars) and car cards (`#number`, make/model/plate, confidence, `Not in the entry list`); picking opens Details.
9. **Details fold** (`:589-732`):
   - **Flowchart** (`:592-630`): nodes in order with link lines; each node number, state icon (done check / failed × / active dot), label, sub, meta; filter buttons (title `Show only the {stage} workers`); per sub-node controls `Pause`/`Resume`, `Skip`, `Run again` with confirm dialog for skip (`Skip {stage}?`, consequence, `Cancel`, `Skip this step`); greyed node reason `flow-off` + shortcut `Open Manage shoot`; type suggestion `Suggested: {type}` + confidence + `Accept type`.
   - **Parallel note** (`:631-634`).
   - **Workers** (`:636-731`): section label `Workers` + `{n} live · {n} shown`; filter chip `Showing {stage}` + `Clear`; density `Auto`/`Cards`/`Tiles`; barrier note `Grouping`/`Picking` + explanation; `id-lanes` of `ScanLane`s (frame stage with boxes/AF, worker number, stage, state text, file, steps bar, stars, verdict, detections count, legend) and identify/decider lanes; `Show all {n} scan workers` / `Show the busiest only`; overflow pill `+N more workers below` / `More below`.
   - **Worker panel rail** (`:725-729`): `Workers` card, pools `Cull`, `Detect`, `Preview`, `Identify` (or `Decision`/`Vision` seats) with −/count/+ and hints, `{n} cores`.

## 3. Behaviour

| Input | Effect | Code |
|---|---|---|
| Pause/Resume | `onPause`/`onResume` → `api.rs::pause` / `resume_scan` | `Ingest.tsx:440` |
| Stop | `onCancel` → `stop` (or `cancel_operation` key) | `:435`, `:442` |
| Retry / Resume scan | `onRetryScan` / `onResumeJob` | `Scan.tsx:89,117,130` |
| Review / Library | page navigation | `Scan.tsx:118-132` |
| Remove from queue | `unqueue(job)` | `Scan.tsx:102`; `api.rs:85` |
| Stage pause/skip/rerun | `stage_control` with `{paused, skip, full}` | `api.rs:146-178` |
| Accept type | `accept_type_suggestion(jobId, type)` | `Ingest.tsx` suggestion; `api.rs:181` |
| Filter node | local filter; workers narrowed | `:596` |
| Density | local `auto/cards/tiles` | `:657-667` |
| Worker ± | `saveSettings({key: n})` | `WorkerPanel.tsx:61-84`; `api.rs::save_settings` |
| Pick recent card | opens Details (`IdentifyDetail`/`FrameDetail`) | `:398-399` |
| Details summary | fold | `:589` |

conrod-view: `scan.rs` (`order_stages`, `overall_count`, `estimate_eta`, `eta_label`, `summary_line`,
`clamp_workers`, `WORKER_POOLS`), `scan_status.rs` (`scan_view`), `run_snapshot.rs`
(`build_run_snapshot`, `active_workers`, `scan_seed_for`, `failed_stages`), `stage_state.rs`
(`parked_stage_ids`, `skipped_stage_ids`, `stage_name`, `skip_header_note`, `continue_reading_label`),
`ingest.rs` (`ingest_nodes`, `ingest_phase`, `lane_state`, `lane_text`, `step_progress`, `box_style`,
`box_role`, `main_vehicle`, `strip_items`, `identify_eta`), `surface.rs` (`flow_order`, `controls`,
`vram_view`, `concurrency_view`), `decider.rs`, `identify_flow.rs`, `vision.rs`,
`progress_words.rs`, `engine_text.rs`, `scan_error.rs`, `import_sheet.rs` (`write_promise_for`).

## 4. Navigation

Reached from Library (album row or primary button) when the album is queued/scanning/stopped/
errored (`navigation.mjs` `openJobPage`, `conrod-view::navigation::open_job_page`), from the
Import sheet after starting, from Review's `Watch scan`, and from queue links. Leaves to Review
(`Review`, `Review what is ready`), Library, or Identify (`Watch identification`). Crumbs:
`Library › album › Import` (`slint-nav-parity.md` §1.3). No right pane; sidebar stays visible.

## 5. Baseline PNGs

`target/slint/baseline/react/scan-running-dark.png` / `-light.png`; `scan-queued-*`,
`scan-stopped-*` and `scan-done-*` for the three notices (G3-baselines, 2026-12-08);
`menu-open-*.png` for the stepper menu; `toast-*.png` for scan toasts.

## 6. Lane split advice

Far more than ~600 Slint lines. Split:

- **L47a — notices, hero and progress**: `ui/panel/scan.slint` (notice cards, hero, found line,
  step strip, holds, queue, failed stages, summary), `src/screens/scan.rs` (`scan_view`, phase,
  sentence, ETA).
- **L47b — flowchart**: `ui/panel/scan-flow.slint` (nodes, links, controls, skip confirm,
  suggestion, filter), `src/screens/scan_flow.rs` (node model from `surface.rs`/`ingest.rs`).
- **L47c — workers grid + worker panel**: `ui/panel/scan-workers.slint` (lanes, frame stage boxes,
  density, overflow, barrier), `ui/panel/worker-panel.slint`; `src/screens/scan_workers.rs`.

Boundary: L47a owns everything above `Details`; L47b owns the flowchart column; L47c owns the
worker lanes and the worker-count rail.

## 7. Dependencies and gaps

Depends on: L34 (shell, pages, activity), L12 kit (`Section`, `ProgressBar`, `Chip`, `Segmented`,
`ScrollPane`), L30 (thumbs for lanes), L42/L48 (identify lanes and detail card shared), L24
(`scan.rs`, `run_snapshot.rs`, `stage_state.rs`, `surface.rs`).

Gaps:
- `useScanProgress` / `useScanStatus` hooks have no Rust counterpart; the bridge pump (`pump.rs`)
  provides snapshots, but the hydration/ordering logic in `scan_status.rs` must be wired by hand.
- `FrameStage` uses `asset(thumb_url)`; L30 `ThumbService` is the replacement.
- `ScanLane`'s `Steps` uses `stepProgress` (ported) but the CSS-driven layout has no Slint port.
- `surface?: any` in React (`Ingest.tsx:84`); `surface.rs` is the typed replacement.
- The decider lane is shared with L48; the worker density enum (`identifyFlow.mjs`) is ported in
  `identify_flow.rs`.
