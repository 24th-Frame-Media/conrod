import { useEffect, useRef, useState } from 'react';
import { IdentifyDetail, IdentifyLane, hash } from '../components/IdentifyParts';
import { FrameDetail, ScanLane } from '../components/IngestLane';
import { FlowNode } from '../components/FlowNode';
import { WorkerPanel } from '../components/WorkerPanel';
import { DeciderLane } from '../components/DeciderLane';
import { SkipStageButton, StageHolds } from '../components/StageHolds';
import { deciderActive, deciderForJob } from '../lib/decider.mjs';
import { parkedStageIds, skippedStageIds, continueReadingLabel } from '../lib/stageState.mjs';
import { useDeciderProgress } from '../state/useDeciderProgress';
import { Empty, Icon } from '../components/basics';
import { asset } from '../lib/api';
import { albumSetting } from '../lib/album.mjs';
import { applyOverrides, defaultSummary, overridesOf } from '../lib/presetPolicy.mjs';
import { readsSubjects, subjectWords } from '../lib/subjects.mjs';
import {
  confidencePercent, confidenceTone, displayItem, elapsed, fileName, progressPercent, visibleWorkerLanes, workerLanes,
} from '../lib/identifyFlow.mjs';
import {
  identifyEta, identifyNodes, ingestIdentify, ingestNodes, ingestPhase, laneFrame, laneKey, laneNumber, laneState, laneText, stepProgress,
  phaseRunning, phaseTone, starsText, stripItems, verdictText, visionExpected,
} from '../lib/ingest.mjs';
import { driveNote, heroSentence, leftWords, photoSteps, statusWord, stepName, stepStripStates, waitingLine } from '../lib/progressWords.mjs';
import { activeWorkers, scanSeedFor } from '../lib/runSnapshot.mjs';
import { visionHeader, visionOffReason, type VisionAction } from '../lib/vision.mjs';
import { estimateEta, etaLabel, orderStages, overallCount, summaryLine } from '../lib/scan.mjs';
import type { IdentifyItem, IdentifyLive, Job, PipelineWorker, RunSnapshot, ScanRecentFrame, Settings, Status } from '../lib/types';
import { scanFailureFor, type ScanFailure } from '../lib/scanError.mjs';
import type { Runner } from '../state/hooks';
import type { ScanLive } from '../state/useScanProgress';
import { t, tn, tx } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';
import { writePromiseFor } from '../lib/importSheet.mjs';
import { entryConfidence, vehicleName } from '../lib/entryCheck.mjs';

export type IngestProps = {
  /** `ingest` is a scan and everything after it; `identify` is a standalone identification run (only the vision stages). */
  mode: 'ingest' | 'identify';
  job: Job | undefined;
  scan?: ScanLive;
  identify?: IdentifyLive;
  status: Status;
  /** The vision model this album would call, for the VISION node's subline. */
  model?: string;
  /** The cloud decision service actually serving moments (e.g. "jev-1.13 via OpenCode"), or null
   *  for the local path. Names the serving service on the DECIDER node and lane. */
  decisionService?: string | null;
  /** Configured execution order for Identify stages: permutation of ['ocr', 'decision', 'vision']. */
  identifyOrder?: readonly string[];
  /** The Vision off card's button: turn vision on for this album, or open Settings to set up a service. */
  onVisionAction?: (id: VisionAction['id']) => void;
  /** The album's scan is running right now (the engine says so; the last snapshot can lag). */
  running?: boolean;
  /** The global settings; an album's own `settings_json` wins for the write promise. */
  settings?: Settings;
  /** Albums waiting their turn, first to start first. */
  queue?: Job[];
  paused: boolean;
  identifyPaused: boolean;
  run?: Runner;
  onSettingsSaved?: (s: Settings) => void;
  onPause?: () => void;
  onResume?: () => void;
  onPauseIdentify?: () => void;
  onResumeIdentify?: () => void;
  onCancel?: () => void;
  onCancelOperation: (key: string) => void;
  onReview: () => void;
  onLibrary: () => void;
  /** Take a waiting album out of the queue; nothing already imported is lost. */
  onUnqueue?: (job: Job) => void;
  /** A scan that failed before or during the run; shown as a persistent banner with Resume. */
  scanError?: ScanFailure | null;
  /** Normalized run snapshot: stages, workers, counters, and failed stages. */
  runSnapshot?: RunSnapshot;
  /** Retry the failed scan; the banner's Resume. */
  onRetryScan?: () => void;
  /** A stopped or failed identification: continue it where it stopped, asking only
   *  the frames nobody decided and the subjects nobody read. Never fired by itself. */
  onContinueIdentify?: () => void;
  /** Derived surface model from the run snapshot (flowchart sub-nodes,
   *  disabled steps, controls, VRAM warning, and type suggestion). */
  surface?: any;
  /** Per-stage controls matching the engine wire command shape. */
  onStageControl?: (
    action: 'stage_pause' | 'stage_skip' | 'stage_rerun',
    stage: string,
    extra?: { paused?: boolean; skip?: boolean; full?: boolean },
  ) => void;
  /** Accept the engine's shoot-type suggestion (explicit user action). */
  onAcceptTypeSuggestion?: (type: string) => void;
  /** Shortcut from a disabled node to open this album's shoot settings. */
  onOpenShootSettings?: () => void;
};

type Pick = { kind: 'car' | 'frame'; id: number };

/** One row in the scan focus view's live queue. Built from either a scan worker or an identify lane. */
type FocusEntry = {
  key: string;
  kind: 'scan' | 'vision';
  worker: PipelineWorker | null;
  lane: { worker: number; item: IdentifyItem | null; live: boolean } | null;
  label: string;
  stage: string;
  file: string;
  detail: string;
  state: string;
  ms: number | null;
  progress: number | null;
  hasFrame: boolean;
};

/**
 * The compact live queue beside the focus frame. Rows have a fixed height and the
 * list scrolls, so a worker arriving or finishing never changes the focus card.
 */
function ScanQueue({ entries, idle, activeKey, onFocus, recent, total, more, showAll, onShowAll }: {
  entries: FocusEntry[]; idle: number; activeKey: string | null; onFocus: (key: string) => void; recent: ScanRecentFrame[];
  total: number; more: boolean; showAll: boolean; onShowAll: () => void;
}) {
  return (
    <aside className="scan-queue" aria-label={t("Workers")}>
      <div className="scan-queue-head"><span>{t("Workers")}</span><span className="scan-queue-count mono">{entries.length + idle}</span></div>
      <div className="scan-queue-list">
        {idle > 0 && (
          <div className="scan-queue-idle">
            {tn('{n} worker', '{n} workers', idle, { n: idle })} {t('ready')}
          </div>
        )}
        {entries.map((entry) => {
          const active = entry.key === activeKey;
          return (
            <button key={entry.key} type="button" className={`scan-queue-row${active ? ' active' : ''}`}
              onClick={() => onFocus(entry.key)} title={entry.file || entry.detail}>
              <span className="scan-queue-worker mono">{entry.label}</span>
              <span className="scan-queue-main">
                <span className="scan-queue-file mono">{entry.file || t('Waiting for a frame…')}</span>
                <span className="scan-queue-sub">
                  <span className="scan-queue-detail">{entry.detail}</span>
                  {entry.progress != null && <span className="scan-queue-bar"><i style={{ width: `${Math.round(entry.progress * 100)}%` }} /></span>}
                  {entry.ms != null && entry.ms > 0 && <span className="scan-queue-time mono">{elapsed(entry.ms)}</span>}
                </span>
              </span>
              <span className={`scan-queue-stage ${entry.state}`}>{entry.stage}</span>
            </button>
          );
        })}
      </div>
      {(more || showAll) && (
        <button type="button" className="ghost small scan-queue-more" onClick={onShowAll}>
          {showAll ? t("Show the busiest only") : tn('Show all {n} scan worker', 'Show all {n} scan workers', total, { n: total })}
        </button>
      )}
      {recent.length > 0 && (
        <div className="scan-queue-recent">
          <div className="scan-queue-head scan-queue-recent-head"><span>{t("Just finished")}</span></div>
          {recent.slice(0, 3).map((f) => (
            <div className="scan-queue-recent-row" key={f.image_id}>
              <span className="scan-queue-check"><Icon name="check" size={11} /></span>
              <span className="mono" title={f.file}>{f.file || ''}</span>
              <span className="scan-queue-stars">{starsText(f.stars)}</span>
            </div>
          ))}
        </div>
      )}
    </aside>
  );
}

/** "Found so far" as one line of figures under the progress bar: the counts the run already has, nothing else. */
function Found({ entries }: { entries: [string, number][] }) {
  return (
    <div className="ing-found">
      <h4 className="ing-found-title">{t("Found so far")}</h4>
      <dl className="ing-found-row">
        {entries.map(([label, value]) => (
          <div key={label} className={value ? '' : 'zero'}><dt>{label}</dt><dd>{value.toLocaleString()}</dd></div>
        ))}
      </dl>
    </div>
  );
}

/** A finished frame's thumbnail, with the same folder placeholder until the file is actually on disk and decoded. */
function StripThumb({ src }: { src?: string | null }) {
  const [loaded, setLoaded] = useState(false);
  const [failed, setFailed] = useState(false);
  useEffect(() => { setLoaded(false); setFailed(false); }, [src]);
  // A thumbnail written just after its card arrives may 404 for a moment: retry until it exists.
  useEffect(() => {
    if (!failed || !src) return undefined;
    const timer = window.setTimeout(() => setFailed(false), 1500);
    return () => window.clearTimeout(timer);
  }, [failed, src]);
  const placeholder = (
    <span className="id-card-making" role="img" aria-label={t('Making the thumbnail')}>
      <Icon name="folder" size={14} /><span>{t('Making the thumbnail')}</span>
    </span>
  );
  if (!src || failed) return <span className="id-card-noimg id-card-thumb">{placeholder}</span>;
  return (
    <span className="id-card-thumb">
      <img className={loaded ? '' : 'pending'} src={src} alt="" loading="lazy" draggable={false}
        onLoad={() => setLoaded(true)} onError={() => setFailed(true)} />
      {!loaded && <span className="id-card-noimg" aria-hidden="true">{placeholder}</span>}
    </span>
  );
}

export function ScanFailureBanner({ failure, onRetry, onLibrary }: { failure: ScanFailure; onRetry?: () => void; onLibrary?: () => void }) {
  return (
    <section className="scan-summary scan-failure" role="alert">
      <div className="ss-mark"><Icon name="x" size={20} /></div>
      <div className="ss-text selectable">
        <b>{failure.title}{failure.label ? ` · ${failure.label}` : ''}</b>
        <span className="muted" title={failure.detail ? engineText(failure.detail) : undefined}>{failure.message}</span>
      </div>
      <div className="ss-actions">
        {onRetry && <button className="primary" onClick={onRetry}>{t("Resume")}</button>}
        {onLibrary && <button className="ghost" onClick={onLibrary}>{t("Library")}</button>}
      </div>
    </section>
  );
}

/**
 * One live page for an album's whole ingest: one bar, one flowchart (read to pick, then vision), a grid of every worker that is
 * doing something (scan lanes with boxes and autofocus, vision lanes with the model's question and reply), and one strip of what
 * just finished. The same screen shows a standalone identification run with only the vision stages.
 */
export function IngestScreen({
  mode, job, scan, identify, status, model, decisionService = null, identifyOrder, running = false, settings, paused, identifyPaused, run, onSettingsSaved, onPause, onResume, onPauseIdentify, onResumeIdentify, onCancel,
  onCancelOperation, onVisionAction, onReview, onLibrary, queue = [], onUnqueue, scanError, runSnapshot, onRetryScan, onContinueIdentify,
  surface, onStageControl, onAcceptTypeSuggestion, onOpenShootSettings,
}: IngestProps) {
  const [picked, setPicked] = useState<Pick | null>(null);
  const [filter, setFilter] = useState<string | null>(null);
  const [showAll, setShowAll] = useState(false);
  const [focusKey, setFocusKey] = useState<string | null>(null);
  const [stopping, setStopping] = useState(false);
  const detailsRef = useRef<HTMLDetailsElement | null>(null);
  const decider = useDeciderProgress();
  // Prompts only ride on the cars being read and on the snapshot's active list, not on the
  // finished strip; keep the last one per car so a finished car can still show what was asked.
  const prompts = useRef<Record<number, string>>({});
  const p = mode === 'ingest' ? scan?.progress : undefined;
  const operation = job ? status.operations.find((key) => key.startsWith('Identifying:') && key.endsWith(`:${job.id}`)) : undefined;
  // Normalized snapshot for this run: stages, workers, counters, and failed
  // stages come from it stage-agnostically.
  const snap = runSnapshot && runSnapshot.activeJob === job?.id ? runSnapshot : null;
  const stages = snap ? snap.stages : (p ? orderStages(p.pipeline.stages) : []);
  const failedMap: Record<string, string> = Object.fromEntries((snap?.failedStages ?? []).map((f) => [f.id, f.reason]));
  const idLive = mode === 'identify' ? identify : ingestIdentify(identify, { planned: visionExpected(stages, null), identifying: Boolean(operation) });
  // The decision model's feed FOR THIS ALBUM. The global event has no job id, so it only counts while
  // this album is the one running; this album's own identify snapshot copy wins; a finished run is settled.
  const runEnded = Boolean(idLive && idLive.state !== 'running' && !operation);
  // Stop is acknowledged at once in the button, and goes back to Stop only when
  // the run has actually ended.
  useEffect(() => {
    if (!idLive || idLive.state !== 'running') setStopping(false);
  }, [idLive?.job_id, idLive?.state]);
  const deciderLive = deciderForJob({
    perJob: idLive?.decider ?? null, global: decider, jobId: job?.id ?? null, activeJob: status.activeJob,
    identifying: Boolean(operation), ended: runEnded,
  });
  // Vision off is a reason, never a model name: the screen says why and offers the way to change it.
  const visionOff = visionOffReason(idLive);
  useEffect(() => {
    for (const car of idLive?.active ?? []) {
      if (car.prompt) prompts.current[car.detection_id] = car.prompt;
    }
    if (idLive?.current?.prompt) prompts.current[idLive.current.detection_id] = idLive.current.prompt;
  }, [idLive]);

  const scanState = !p ? (running ? 'starting' : job?.status === 'error' ? 'error' : job?.status === 'done' || job?.status === 'done_errors' ? 'done' : 'idle')
    : p.state === 'running' && !running && job?.status !== 'scanning' ? 'stopped' : p.state === 'done_errors' ? 'done' : p.state;
  // Bind import errors strictly to this album: a null-job failure shows only
  // on the empty Scan screen, never on another album.
  const seed = scanSeedFor(scanError ?? null, job?.id ?? null);
  const failure = mode === 'ingest' ? scanFailureFor({ job, progress: p, status, seed }) : null;
  const phase = ingestPhase({ mode, scan: mode === 'ingest' ? { state: scanState, stage: p?.stage } : null, identify: idLive, identifying: Boolean(operation) });
  if (!job || phase === 'idle') {
    if (mode === 'ingest' && failure) {
      return (
        <div className="screen">
          <div className="identify-page ingest-page">
            <ScanFailureBanner failure={failure} onRetry={onRetryScan ?? onResume} onLibrary={onLibrary} />
          </div>
        </div>
      );
    }
    return mode === 'identify' ? (
      <div className="screen">
        <Empty icon="eye" title={t("No identification is running")}>
          <p>{t('Start one from an album with')} <b>{t("Identify")}</b>{t(", or watch a finished one from Review.")}</p>
          <StageHolds parked={[]} skipped={skippedStageIds({ album: job })} onStageControl={onStageControl} />
          <button className="primary" onClick={onReview}>{t("Back to review")}</button>
        </Empty>
      </div>
    ) : (
      <div className="screen"><Empty icon="images" title={t("No scan is running")}>
        <p>{t('Start one from the Library with')} <b>{t("Import photos")}</b>{t(", or open an album to review it.")}</p>
        <button className="primary" onClick={onLibrary}>{t("Back to library")}</button>
      </Empty></div>
    );
  }

  const live = phaseRunning(phase);
  // What this album looks for, in its own words: a rodeo reads animals and riders, a motorsport
  // album vehicles. The header, the flowchart and the rate all ask this instead of saying "cars".
  const albumSummary = applyOverrides(
    defaultSummary(String(job.scan_profile || 'motorsport')),
    overridesOf(albumSetting(job, 'overrides', null)),
    overridesOf(albumSetting(job, 'user_defaults', null)),
  );
  const subject = subjectWords(albumSummary);
  const reads = readsSubjects(albumSummary);
  // Both the subject reads and the bursts compared after them are the identify run: the header,
  // stats and stop button belong to it, and the count they show is its own.
  const identifying = phase === 'vision' || phase === 'peaks';
  const vision = mode === 'identify' || visionExpected(stages, idLive);
  const frozen = live && phase !== 'starting' && (identifying ? identifyPaused : paused);
  // Stages the photographer parked (a hold of their own, not a paused scan) and stages skipped for this
  // album, which later runs keep skipping until undone. Both have their own way back.
  const parkedStages = parkedStageIds({ stages, album: job, active: live });
  const skippedStages = skippedStageIds({ album: job });
  const head = stages.find((s) => s.id === p?.stage);
  const done = idLive?.done ?? 0;
  const idTotal = idLive?.total ?? 0;
  const activePhase = idLive?.phase?.state === 'running' ? idLive.phase : null;
  const ocrPhase = activePhase?.name === 'ocr';
  const phaseCounts = Boolean(activePhase && (activePhase.total ?? 0) > 0 && (done === 0 || activePhase.name === 'peaks' || !reads));
  const shownDone = phaseCounts ? (activePhase?.done ?? 0) : done;
  const shownTotal = phaseCounts ? (activePhase?.total ?? 0) : idTotal;
  // One counter and one bar from the same weights: the engine's overall work units when it sends them.
  const scanCount = p ? overallCount(p) : null;
  const frac = mode === 'identify' ? progressPercent(shownDone, shownTotal) / 100
    : identifying && shownTotal > 0 ? shownDone / shownTotal
      : phase === 'done' ? 1 : (scanCount?.percent ?? 0) / 100;
  const pct = Math.round(frac * 100);
  // When the run snapshot is active, render its derived surface nodes (identify
  // sub-nodes, disabled steps, controls, status words); otherwise fall back to
  // legacy node builders for identify-only runs or older engines.
  const surfaceNodes = mode === 'ingest' && snap && surface && Array.isArray(surface.nodes) ? surface.nodes : null;
  const nodes: any[] = surfaceNodes ?? (mode === 'identify' ? identifyNodes(idLive, idLive?.model || model, deciderLive, decisionService, subject, identifyOrder)
    : ingestNodes({ stages, identify: idLive, model, finished: phase === 'done', decider: deciderLive, serving: decisionService, subject, reads, failed: failedMap, identifyOrder }));

  const visionLanes = workerLanes(idLive);
  const shownVisionLanes = visibleWorkerLanes(visionLanes, idLive?.phase);
  const scanFilter = filter && filter !== 'vision' && filter !== 'decider' ? filter : null;
  // Render only active workers on their current step: done/failed workers leave
  // the grid (results move to the recent feed), workers past the report window
  // show as stalled, and run end / stage transitions clear stale lanes.
  const workerOpts = { now: Date.now(), stallMs: snap?.stallMs ?? 45000, paused, identify: !idLive, runActive: snap ? snap.runActive : live };
  const snapWorkers = snap ? snap.workers : p?.pipeline.workers;
  const picks = activeWorkers(snapWorkers, { ...workerOpts, filter: scanFilter, cap: 8, all: showAll });
  const allScan = activeWorkers(snapWorkers, { ...workerOpts, cap: 1000 }).lanes;
  const awake = allScan.filter((w) => laneState(w, paused) !== 'idle').length;
  // Scan lanes that have nothing left to do give way to the barrier note (group, pick) and to the vision workers.
  const barrier = mode === 'ingest' && (phase === 'group' || phase === 'pick') && filter == null;
  const hideScan = filter == null && awake === 0 && (barrier || shownVisionLanes.length > 0);
  const showScan = mode === 'ingest' && Boolean(p) && filter !== 'vision' && filter !== 'decider' && !hideScan;
  const showVision = shownVisionLanes.length > 0 && (filter == null || filter === 'vision');
  // The decision model's page: when picked in the flowchart, or while it has something to show.
  // Identify runs it beside vision, so the page is not limited to the scan screen.
  const showDecider = deciderLive != null && (filter === 'decider' || (filter == null && deciderActive(deciderLive)));
  const visibleWorkerCount = (showDecider ? 1 : 0) + (showScan ? picks.lanes.length : 0) + (showVision ? shownVisionLanes.length : 0);
  const liveWorkerCount = (showDecider && deciderLive && (deciderLive.busy > 0 || deciderLive.state === 'loading' || deciderLive.state === 'running') ? 1 : 0)
    + (showScan ? picks.lanes.filter((w) => laneState(w, paused) === 'busy').length : 0)
    + (showVision ? shownVisionLanes.filter((l) => l.live).length : 0);

  // The focus view reads both kinds of worker into one stable list. Scan lanes
  // and identify lanes keep their own cards; the queue only carries summaries.
  const scanEntries: FocusEntry[] = showScan ? picks.lanes.map((worker) => {
    const state = laneState(worker, paused);
    const frame = laneFrame(worker, p?.recent ?? []);
    const step = stepProgress(worker.step, worker.stage);
    return {
      key: `scan:${laneKey(worker)}`,
      kind: 'scan',
      worker,
      lane: null,
      label: `W${String(laneNumber(worker)).padStart(2, '0')}`,
      stage: worker.stage,
      file: frame.file || '',
      detail: verdictText(frame.verdict, frame.panning) || laneText(worker, paused),
      state,
      ms: worker.ms_in_step ?? null,
      progress: step ? (step.at + 1) / step.total : null,
      hasFrame: Boolean(frame.thumb_url || frame.file),
    };
  }) : [];
  const visionEntries: FocusEntry[] = showVision ? shownVisionLanes.map((lane) => {
    const item = lane.item;
    const stage = ocrPhase ? t('OCR') : t('Vision');
    const makeModel = vehicleName(item?.make, item?.model);
    return {
      key: `vision:${lane.worker}`,
      kind: 'vision',
      worker: null,
      lane,
      label: `W${String(lane.worker + 1).padStart(2, '0')}`,
      stage,
      file: item ? fileName(item) : '',
      detail: makeModel || item?.plate || item?.number || (lane.live ? t('Reading…') : t('Waiting for a frame…')),
      state: lane.live ? 'busy' : item ? 'done' : 'idle',
      ms: item?.ms ?? null,
      progress: null,
      hasFrame: Boolean(item),
    };
  }) : [];
  const focusEntries = [...scanEntries, ...visionEntries];
  // Idle lanes are capacity, not work: the queue says how many are ready in one
  // slim line, and they never take the focus card or add empty rows.
  const activeScanEntries = scanEntries.filter((entry) => entry.state !== 'idle');
  const idleScan = scanEntries.length - activeScanEntries.length;
  // Prefer a lane that already holds a frame; a temporary empty lane never takes the big card.
  const preferredFocus = focusEntries.find((entry) => entry.hasFrame && entry.state !== 'idle') ?? focusEntries.find((entry) => entry.state !== 'idle') ?? null;
  const activeFocusKey = focusKey && focusEntries.some((entry) => entry.key === focusKey) ? focusKey : preferredFocus?.key ?? null;
  const focus = focusEntries.find((entry) => entry.key === activeFocusKey) ?? null;
  const focusMode = Boolean(focus);
  // The badge counts only cards that are on screen: with a focus card the
  // decider is folded into the stage line, not a card of its own.
  const shownWorkerCount = visibleWorkerCount - (showDecider && focus ? 1 : 0);
  // With a scan focus card in the same view, the decider must not take the
  // stage: a compact tile keeps its state visible above the queue.
  const deciderLayout: 'hero' | 'card' | 'tile' = showDecider && focusEntries.length === 0 ? 'hero' : focus ? 'tile' : 'card';

  const total = stages[0]?.total || p?.total || job.total;
  const smoothed = scan && p && scanCount
    ? estimateEta(scan.history, { now: Date.now(), startedAt: scan.startedAt, done: scanCount.done, total: scanCount.total, stage: p.stage })
    : null;
  const idProgressLive = idLive && phaseCounts ? { ...idLive, done: shownDone, total: shownTotal } : idLive;
  // The one header sentence: the step in photographer words, the count it is on, and the time left.
  // It is the only place the page says what is happening; the old second "then identify" line is gone.
  const heroStep = phase === 'done' ? 'done'
    : phase === 'starting' ? 'starting'
      : identifying
        ? (activePhase?.name === 'ocr' ? 'identify:ocr'
          : activePhase?.name === 'moments' || activePhase?.name === 'peaks' || !reads ? 'identify:decision' : 'identify:vision')
        : (head?.id ?? p?.stage ?? '');
  const heroDone = phase === 'done' ? (p?.done ?? 0) : identifying ? shownDone : (scanCount?.done ?? p?.done ?? 0);
  const heroTotal = phase === 'done' ? (p?.total ?? 0) : identifying ? shownTotal : (scanCount?.total ?? p?.total ?? 0);
  const heroEta = phase === 'done' || phase === 'stopped' ? null
    : identifying || mode === 'identify' ? identifyEta(idProgressLive)
      : smoothed;
  const heroStable = identifying || mode === 'identify' ? shownDone >= 3 : smoothed != null;
  // A run that only judged moments read no subjects: its summary counts frames
  // judged, not a subject total it never had.
  const judgedFrames = done === 0 ? Math.max(0, Number(idLive?.phaseSeen) || 0) : 0;
  const judgedPct = judgedFrames > 0 && idLive?.phaseDone
    ? Math.min(100, Math.round((Number(idLive.phaseDone) / judgedFrames) * 100))
    : pct;
  const doneStep = judgedFrames > 0
    ? t('All frames judged')
    : t('All {subjects} named', { subjects: t(subject.many) });
  const sentence = phase === 'done'
    ? heroSentence({ step: mode === 'identify' ? doneStep : t('All photos read'), done: heroDone, total: heroTotal })
    : heroSentence({ step: stepName(heroStep, mode), done: heroDone, total: heroTotal, left: phase === 'stopped' ? '' : leftWords(etaLabel(heroEta, heroStable)) });
  // The sentence's muted footnote: only a reason the steps cannot run.
  const heroNote = visionOff && (phase === 'vision' || phase === 'peaks' || mode === 'identify') ? visionHeader(visionOff) : '';
  // Two models on one card take turns: say why the run is slower, not just a long ETA.
  const sharedNote = idLive?.note === 'shared_card' && (identifying || mode === 'identify')
    ? t('Two models share your graphics card; Conrod reads one stage at a time.')
    : '';
  // Photos on a hard drive or another computer are read one at a time; say so once, calmly, while they are read.
  const slowNote = mode === 'ingest' && (phase === 'starting' || phase === 'scan') ? driveNote(p?.drive) : '';
  // "Found so far" shows the counts this run already has, never a made-up one.
  const runLevelPhase = Boolean(activePhase && (activePhase.name === 'moments' || activePhase.name === 'peaks'));
  const foundEntries: [string, number][] = p
    ? [
      [t(subject.title), p.found.subjects ?? 0],
      [t('Keepers'), p.found.keepers ?? 0],
      [t('Bursts'), p.found.bursts ?? 0],
      [t('Soft'), p.found.soft ?? 0],
      ...(vision ? [[t('Numbers'), p.found.numbers ?? 0], [t('Plates'), p.found.plates ?? 0]] as [string, number][] : []),
    ]
    : identifying && !runLevelPhase ? [[t('{subject} read', { subject: t(subject.title) }), shownDone], [t('Still to read'), Math.max(0, shownTotal - shownDone)]] : [];
  const steps = stepStripStates(photoSteps(nodes, mode), heroStep);
  const activeIdentifyStage = !identifying ? null
    : activePhase?.name === 'ocr' ? { id: 'identify:ocr', label: stepName('identify:ocr') }
      : activePhase?.name === 'moments' || activePhase?.name === 'peaks' || !reads ? { id: 'identify:decision', label: stepName('identify:decision') }
        : { id: 'identify:vision', label: stepName('identify:vision') };

  const detailCar = picked?.kind === 'car' ? displayItem(idLive, picked.id) : null;
  const detailFrame = picked?.kind === 'frame' ? p?.recent.find((f) => f.image_id === picked.id) ?? null : null;
  const strip = stripItems({ cars: idLive?.recent ?? [], frames: mode === 'ingest' ? p?.recent ?? [] : [], limit: 40 });
  // Picking a frame or subject opens Details, because that is where its own page now lives.
  const pickCar = (id: number) => { setPicked({ kind: 'car', id }); if (detailsRef.current) detailsRef.current.open = true; };
  const pickFrame = (id: number) => { setPicked({ kind: 'frame', id }); if (detailsRef.current) detailsRef.current.open = true; };

  return (
    <div className="screen identify-screen ingest-screen">
      <div className="identify-page ingest-page">
        <header className={`ing-hero ${phase}`}>
          <div className="ing-hero-head">
            <div className="ing-hero-title">
              <span className="ing-hero-eyebrow">{mode === 'identify' ? t("Identify") : t("Import")}</span>
              <h2>{job.label}</h2>
              <p className="ing-hero-sentence">{sentence}</p>
              {heroNote && <p className="ing-hero-note">{t(heroNote)}</p>}
              {sharedNote && <p className="ing-hero-note" role="note"><Icon name="eye" size={13} /> {sharedNote}</p>}
              {slowNote && <p className="ing-hero-note ing-drive-note" role="note">{t(slowNote)}</p>}
              {mode === 'ingest' && (phase === 'starting' || phase === 'scan' || phase === 'group' || phase === 'pick') && (
                <p className="ing-hero-note"><Icon name="eye" size={13} /> {t('Review opens when the scan finishes. Your other albums are in the Library.')}</p>
              )}
            </div>
            <div className="ing-hero-side">
              {live && <span className={`id-state ${phaseTone(phase, frozen)}`}><i />{t(statusWord(phase, frozen))}</span>}
              {live && (mode === 'identify' || identifying) && (
                <div className="ing-hero-actions">
                  {onPauseIdentify && onResumeIdentify && (
                    <button
                      className="ghost"
                      onClick={identifyPaused ? onResumeIdentify : onPauseIdentify}
                      title={identifyPaused ? t('Continue where it stopped.') : t('Pause after the photos in hand.')}
                    >
                      {identifyPaused ? t("Resume") : t("Pause")}
                    </button>
                  )}
                  {onStageControl && activeIdentifyStage && phase !== 'starting' && (
                    <SkipStageButton stage={activeIdentifyStage.id} label={activeIdentifyStage.label} subject={subject}
                      remaining={Math.max(0, shownTotal - shownDone)}
                      onSkip={() => onStageControl('stage_skip', activeIdentifyStage.id, { skip: true })} />
                  )}
                  <button className="ghost danger" disabled={stopping} onClick={() => { setStopping(true); onCancelOperation(operation ?? `Identifying:${job.id}`); }}>{stopping ? t("Stopping…") : t("Stop reading")}</button>
                </div>
              )}
              {live && mode === 'ingest' && !identifying && (
                <div className="ing-hero-actions">
                  <button className="ghost" onClick={paused ? onResume : onPause}>{paused ? t("Resume") : t("Pause")}</button>
                  {/* Run-level Stop: stops the run while preserving completed work for resume. */}
                  <button className="ghost danger" disabled={stopping} onClick={() => { setStopping(true); onCancel?.(); }} title={t("Stop this run. Anything already read is kept and can be resumed.")}>{stopping ? t("Stopping…") : t("Stop")}</button>
                </div>
              )}
            </div>
          </div>
          {live && (
            <div className="ing-hero-bar-row">
              <span className="ing-hero-overall">{t('Overall')}</span>
              <div className="bar ing-hero-bar" role="progressbar" aria-valuenow={phase === 'starting' ? undefined : pct} aria-valuemin={0} aria-valuemax={100}
                aria-label={mode === 'identify' ? t('Identification progress') : t('Overall progress')}
                title={mode === 'identify' ? t('Identification progress') : t('Every step counted by its cost, so the bar and the count agree.')}>
                {phase === 'starting' ? <div className="fill indeterminate" /> : <div className="fill" style={{ width: `${pct}%` }} />}
              </div>
              <span className="ing-hero-pct">{phase === 'starting' ? '' : `${pct}%`}</span>
            </div>
          )}
          {foundEntries.length > 0 && <Found entries={foundEntries} />}
        </header>

        <ol className="ing-step-strip" aria-label={t("Steps")}>
          {steps.map((step, i) => (
            <li key={step.id} className={`ing-step ${step.state}${step.off ? ' off' : ''}`}>
              <span className="ing-step-num">{String(i + 1).padStart(2, '0')}</span>
              <span className="ing-step-name">{step.name}</span>
            </li>
          ))}
        </ol>

        <StageHolds parked={parkedStages} skipped={skippedStages} onStageControl={onStageControl} />

        {mode === 'ingest' && queue.length > 0 && (
          <div className="ing-lock ing-queue" role="status">
            <Icon name="hourglass" size={13} />
            <span>{t('Next: {album}, {count} waiting', { album: queue[0].label, count: queue.length })}</span>
            {onUnqueue && queue.map((q) => (
              <button key={q.id} type="button" className="ghost small" title={t('Take {album} out of the queue. Nothing is lost.', { album: q.label })}
                onClick={() => onUnqueue(q)}>{t('Remove {album}', { album: q.label })}</button>
            ))}
          </div>
        )}

        {/* Surface every failed stage with its plain reason and a retry action,
            regardless of stage id. */}
        {snap && snap.failedStages.length > 0 && (
          <section className="scan-summary scan-failure ing-stage-failure" role="alert" aria-label={t("Failed stages")}>
            <div className="ss-mark"><Icon name="x" size={20} /></div>
            <div className="ss-text selectable">
              <b>{t("These steps did not finish")}</b>
              <span className="muted">{snap.failedStages.map((f) => `${engineText(f.label)}: ${engineText(f.reason)}`).join(' · ')}</span>
            </div>
            <div className="ss-actions">
              {onRetryScan && <button className="primary" onClick={onRetryScan}>{t("Try again")}</button>}
            </div>
          </section>
        )}

        {(phase === 'done' || phase === 'stopped') && mode === 'ingest' && p && (
          <section className="scan-summary" aria-label={t("Scan summary")}>
            <div className="ss-mark"><Icon name={phase === 'done' ? 'check' : 'x'} size={20} /></div>
            <div className="ss-text selectable">
              <b>{phase === 'done'
                ? t(summaryLine(total, p.found)) + (idLive?.done ? ` · ${tn('1 {subject} read', '{n} {subject} read', idLive.done, { n: idLive.done.toLocaleString(), subject: t(subject.one) })}` : '') + (job.errors ? ` · ${t('{n} could not be read', { n: job.errors.toLocaleString() })}` : '')
                : t('Stopped at {percent}% · {count} subjects found so far', { percent: pct, count: p.found.subjects.toLocaleString() })}</b>
              <span className="muted">{phase !== 'done' ? t("Frames that were read can be reviewed now. Resume the scan from the Library to finish grouping and picking.")
                : job.errors ? t('{reason}. The rest are ready to review; try the failed photos again from the Library.', { reason: engineText(job.error_samples?.[0] ?? '') || t('Some files could not be read') })
                  : writePromiseFor(job, settings)}</span>
            </div>
            <button className="primary" autoFocus={phase === 'done'} onClick={onReview}>{t("Review")}</button>
          </section>
        )}
        {phase === 'error' && mode === 'ingest' && (
          failure
            ? <ScanFailureBanner failure={failure} onRetry={onRetryScan ?? onResume} onLibrary={onLibrary} />
            : <div className="scan-summary"><div className="ss-text selectable"><b>{t("The scan did not finish")}</b>
              <span className="muted">{t("The activity list in the top bar says why. Then try again.")}</span></div><button onClick={onLibrary}>{t("Back to library")}</button></div>
        )}
        {mode === 'identify' && (phase === 'done' || phase === 'stopped' || phase === 'error') && (
          <section className={`scan-summary id-summary ${phase}`} aria-label={t("Identification summary")}>
            <div className="ss-mark"><Icon name={phase === 'done' ? 'check' : 'x'} size={20} /></div>
            <div className="ss-text selectable">
              <b>{phase === 'done'
                ? judgedFrames > 0
                  ? tn('{n} frame judged in {time}', '{n} frames judged in {time}', judgedFrames, { n: judgedFrames.toLocaleString(), time: elapsed(idLive?.elapsed_ms) || t('no time at all') })
                  : t('{count} {subjects} read in {time}', { count: done.toLocaleString(), subjects: t(subject.many), time: elapsed(idLive?.elapsed_ms) || t('no time at all') })
                : phase === 'stopped'
                  ? judgedFrames > 0
                    ? `${t('Stopped at {percent}%', { percent: judgedPct })} · ${tn('{n} frame judged', '{n} frames judged', judgedFrames, { n: judgedFrames.toLocaleString() })}`
                    : t('Stopped at {percent}% · {count} {subjects} read', { percent: pct, count: done.toLocaleString(), subjects: t(subject.many) })
                  : t("Reading did not finish")}</b>
              <span className="muted">{phase === 'error'
                ? engineText(idLive?.errors?.[0] ?? '') || t('Check the activity log in the top bar.')
                : t("What Conrod read is a suggestion until you accept it.")}</span>
            </div>
            <div className="ss-actions">
              {(phase === 'stopped' || phase === 'error') && onContinueIdentify
                && <button className="primary" onClick={onContinueIdentify}>{continueReadingLabel(idLive?.resume_stage ?? job?.identify_resume_stage ?? null)}</button>}
              <button className="ghost" onClick={onReview}>{t("Back to review")}</button>
            </div>
          </section>
        )}

            <div className={`ing-body${run && onSettingsSaved ? ' live' : ' solo'}`}>
              <div className="ing-main">
                <div className="ing-workers-shell">
              <section aria-label={t("Workers")} className={`ing-workers${focusMode ? ' scan-focus' : ''}`}>
                {!(detailCar || detailFrame) && (
                  <div className="ing-workers-head">
                    <div className="section-label">
                      <span>{t("Workers")}</span>
                      {visibleWorkerCount > 0 && (
                        <span className="ing-count-badge mono">
                          {liveWorkerCount > 0 ? `${t('{n} live', { n: liveWorkerCount })} · ` : ''}{shownWorkerCount} {t("shown")}</span>
                      )}
                    </div>
                    {filter && (
                      <span className="ing-chip">
                        {t('Showing {stage}', { stage: t(nodes.find((n) => n.filter === filter)?.label ?? filter) })}
                        <button type="button" aria-label={t("Show all workers")} onClick={() => { setFilter(null); setShowAll(false); }}><Icon name="x" size={12} /> {t("Clear")}</button>
                      </span>
                    )}
                  </div>
                )}
                {detailCar ? (
                  <IdentifyDetail detail={detailCar} prompt={detailCar.prompt ?? prompts.current[detailCar.detection_id]} live={detailCar.stage !== 'done' && identifying} visionOff={visionOff} onVisionAction={onVisionAction} subject={subject} />
                ) : detailFrame ? (
                  <FrameDetail frame={detailFrame} />
                ) : (showScan && picks.lanes.length) || showVision || showDecider || barrier ? (
                  <>
                    {barrier && (
                      <div className="ing-barrier" role="status">
                        <i className="id-node-dot" aria-hidden="true" />
                        <b>{phase === 'group' ? t("Grouping") : t("Picking")}</b>
                        <span className="muted">{phase === 'group' ? t('Matching {count} frames into bursts. This step has no workers to show.', { count: total.toLocaleString() }) : t("Ranking each burst for a suggested keeper. This step has no workers to show.")}</span>
                      </div>
                    )}
                    {showDecider && deciderLive && !focus && (
                      <div className="scan-decider-card">
                        <DeciderLane live={deciderLive} serving={decisionService} layout={deciderLayout} paused={identifyPaused} />
                      </div>
                    )}
                    {focus ? (
                      <div className="scan-focus-wrap">
                        <div className="scan-focus-card">
                          {focus.kind === 'scan' && focus.worker ? (
                            <ScanLane key={focus.key} worker={focus.worker} paused={paused} recent={p?.recent ?? []} layout="tile" />
                          ) : focus.lane ? (
                            <IdentifyLane key={focus.key} name={ocrPhase ? t('OCR') : t('Vision')} ocrOnly={ocrPhase} layout="tile" worker={focus.lane.worker} item={focus.lane.item} live={focus.lane.live} visionOff={visionOff} onVisionAction={onVisionAction} subject={subject}
                              prompt={focus.lane.item ? focus.lane.item.prompt ?? prompts.current[focus.lane.item.detection_id] : undefined}
                              onOpen={() => focus.lane?.item && pickCar(focus.lane.item.detection_id)} />
                          ) : null}
                        </div>
                        <ScanQueue entries={activeScanEntries} idle={idleScan} activeKey={focus.key} onFocus={setFocusKey} recent={p?.recent ?? []}
                          total={activeScanEntries.length + picks.hidden} more={showScan && picks.hidden > 0} showAll={showAll}
                          onShowAll={() => setShowAll((value) => !value)} />
                      </div>
                    ) : null}
                  </>
                ) : (
                  <p className="muted ing-empty-note">
                    {filter ? t("No workers on this stage right now.")
                      : phase === 'starting' ? t("Getting ready and listing the photos. Progress shows in a moment.")
                        : mode === 'identify' ? t('Waiting for the workers to pick up the first {subjects}…', { subjects: t(subject.many) }) : t(waitingLine({ step: p?.stage, done: p?.done, total: p?.total }))}
                  </p>
                )}
              </section>
            </div>
          </div>

          {run && onSettingsSaved && (
            <aside className="scan-rail">
              <WorkerPanel run={run} onSaved={onSettingsSaved} scanning={phase === 'scan' || phase === 'starting' || phase === 'group' || phase === 'pick'} concurrency={surface?.concurrency} />
            </aside>
          )}
            </div>

        <section className={`id-recent ing-strip${mode === 'ingest' ? ' ing-strip-scan' : ''}`} aria-label={mode === 'identify' ? t('{subjects} already read', { subjects: t(subject.title) }) : t('Frames and {subjects} as they finish', { subjects: t(subject.many) })}>
          <div className="ing-strip-head">
            <span className="section-label">{mode === 'identify' ? t('Recent {subjects}', { subjects: t(subject.many) }) : t("Just finished")}<span>{strip.length ? t('newest first') : ''}</span></span>
            {picked != null && (
              <button type="button" className="id-live-return on" title={t("Back to details")} onClick={() => setPicked(null)}>
                <i aria-hidden="true" />{t("Back to details")}</button>
            )}
          </div>
          {strip.length ? (
            <div className="ing-strip-row">
              {strip.map((item) => {
                if (item.kind === 'car') {
                  const car = item.car;
                  const conf = car.number ? confidencePercent(car.number_conf) : null;
                  const tone = confidenceTone(car.number_conf);
                  const thumb = asset(car.thumb_path ?? car.preview_path ?? car.path);
                  // One state line, never three: the number when read, else "No number" (or "Reading…" while it runs),
                  // and the make/model only when the vision model actually read it.
                  const make = [car.make, car.model].filter(Boolean).join(' ');
                  const read = make || car.plate || '';
                  const state = car.number ? null : live ? t('Reading…') : t('No number');
                  return (
                    <button type="button" className={`id-card ing-card subject${picked?.kind === 'car' && picked.id === car.detection_id ? ' sel' : ''}`} key={item.key}
                      title={[car.make, car.model, car.team].filter(Boolean).join(' · ') || t('Subject read')} onClick={() => pickCar(car.detection_id)}>
                      <StripThumb src={thumb} />
                      <span className="id-card-num">{car.number ? hash(car.number) : state}</span>
                      <span className="id-card-make">{vehicleName(car.make, car.model) || car.plate || (visionOff ? t('Vision off') : t(subject.fields.notRead))}</span>
                      <span className={`id-card-conf ${car.number ? (car.entry === 'not_listed' ? 'warn' : tone) : 'none'}`} title={car.entry === 'not_listed' ? t('Not in the entry list') : undefined}>{car.number && entryConfidence(car) ? entryConfidence(car) : conf != null ? `${conf}%` : car.number ? t('not sure') : ' '}</span>
                    </button>
                  );
                }
                const f: ScanRecentFrame = item.frame;
                return (
                  <button type="button" className={`id-card ing-card frame ${f.verdict}${picked?.kind === 'frame' && picked.id === f.image_id ? ' sel' : ''}`} key={item.key}
                    title={[f.file, verdictText(f.verdict, f.panning)].filter(Boolean).join(' · ') || t('Frame')} onClick={() => pickFrame(f.image_id)}>
                    <StripThumb src={f.thumb_url ? asset(f.thumb_url) : null} />
                    <span className="id-card-num">{t(verdictText(f.verdict, f.panning) || tx('Frame'))}</span>
                    <span className="id-card-make">{f.label || t('Not read')}</span>
                    <span className="id-card-conf">{starsText(f.stars) || ' '}</span>
                  </button>
                );
              })}
            </div>
          ) : <p className="muted id-recent-empty">{mode === 'identify' ? t('Finished {subjects} appear here, with the number Conrod read.', { subjects: subject.many }) : t('Frames and {subjects} appear here as they come through.', { subjects: subject.many })}</p>}
        </section>

        <details className="ing-details" ref={detailsRef}>
          <summary>{t("Details")}</summary>
          <div className="ing-details-body">
            <ol className={`id-flow ing-flow${live ? '' : ' still'}`} aria-label={mode === 'identify' ? t('Identification stages') : t('Pipeline stages')}>
              {surfaceNodes ? (
                nodes.map((node, i) => (
                  <FlowNode key={node.id} node={node} first={i === 0} filter={filter}
                    onFilter={(f) => { setFilter(f); setShowAll(false); setPicked(null); }}
                    onStageControl={onStageControl} onAcceptTypeSuggestion={onAcceptTypeSuggestion}
                    onOpenShootSettings={onOpenShootSettings} />
                ))
              ) : (
                nodes.map((node, i) => {
                  const inner = (
                    <>
                      <span className="id-node-top">
                        <span className="id-node-num mono">{node.number}</span>
                        {node.state === 'done' && <Icon name="check" size={12} />}
                        {node.state === 'failed' && <Icon name="x" size={12} />}
                        {node.state === 'active' && <i className="id-node-dot" aria-hidden="true" />}
                      </span>
                      <b>{t(node.label)}</b>
                      <small className="ing-sub selectable" title={node.title || node.sub}>{t(node.sub)}</small>
                      {node.meta && <small className="ing-meta selectable" title={node.meta}>{node.meta}</small>}
                    </>
                  );
                  const cls = `id-node ${node.state}${node.off ? ' off' : ''}`;
                  return (
                    <li className="id-flow-cell" key={node.id}>
                      {i > 0 && <span className={`id-link${node.state === 'active' ? ' flow' : node.state === 'done' ? ' done' : ''}`} aria-hidden="true" />}
                      {node.filter ? (
                        <button type="button" className={`${cls} ing-node${filter === node.filter ? ' sel' : ''}`} aria-pressed={filter === node.filter}
                          title={filter === node.filter ? t('Showing {stage} workers. Click to show all.', { stage: t(node.label) }) : t('Show only the {stage} workers', { stage: t(node.label) })}
                          onClick={() => { setFilter((f) => (f === node.filter ? null : node.filter)); setShowAll(false); setPicked(null); }}>
                          {inner}
                        </button>
                      ) : <div className={cls}>{inner}</div>}
                    </li>
                  );
                })
              )}
            </ol>
            {surfaceNodes && surface?.parallel && (
              <p className="muted ing-parallel-note" role="note">
                {t("Parallel identify is on: OCR, Decision and Vision run at the same time, so the order drawn here is layout only.")}</p>
            )}

          </div>
        </details>
      </div>
    </div>
  );
}
