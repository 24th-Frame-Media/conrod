import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { getCurrentWindow, UserAttentionType } from '@tauri-apps/api/window';
import { Icon, KeysDialog, Splash } from './components/basics';
import { TitleBar, type Crumb } from './components/TitleBar';
import { ActivityBlock, type StatusActions } from './components/ActivityBlock';
import { Sidebar } from './components/Sidebar';
import { settingsDot } from './lib/modelUpdates.mjs';
import { PanelResizer } from './components/PanelResizer';
import { SetupWizard } from './components/SetupWizard';
import { WhatsNewSheet } from './components/WhatsNewSheet';
import { call, engine, inTauri, mocked } from './lib/api';
import { filename } from './lib/review';
import { queueLabel } from './lib/format';
import { healthStatus } from './lib/health.mjs';
import { openJobPage, reviewAfterScan } from './lib/navigation.mjs';
import { classifyScanError, type ScanFailure } from './lib/scanError.mjs';
import { buildRunSnapshot } from './lib/runSnapshot.mjs';
import { subjectWords } from './lib/subjects.mjs';
import { skippedStageIds, stageName } from './lib/stageState.mjs';
import { applyOverrides, defaultSummary, isOn, overridesOf } from './lib/presetPolicy.mjs';
import { albumSetting } from './lib/album.mjs';
import { windowTitle } from './lib/devMode.mjs';
import { useDevInfo, useReloadState } from './lib/dev';
import { subjectExcluded } from './review.mjs';
import { decisionServiceLabel, vlmModelLabel } from './lib/vlm';
import type { DevStart } from './lib/mock';
import type { IdentifyVram, Job, Page, RunSnapshot, ScanArgs, Scope, Settings as SettingsMap, Status } from './lib/types';
import type { SettingsTabId } from './lib/settings.mjs';
import { albumVisionOn, type VisionAction } from './lib/vision.mjs';
import { Library } from './screens/Library';
import { noReviewVerbs, ReviewScreen, type ReviewVerbs, type ReviewView } from './screens/Review';
import { ImportDialog, type ImportDefaults, type ScanDraft } from './screens/Import';
import { IdentifyScreen } from './screens/Identify';
import { ScanScreen } from './screens/Scan';
import { Settings } from './screens/Settings';
import { useAppVersion, useFolderDrop, useLocalFlag, useRun } from './state/hooks';
import { useToast } from './state/toast';
import { useEngine } from './state/useEngine';
import { useHotkeys } from './state/useHotkeys';
import { useIdentifyProgress } from './state/useIdentifyProgress';
import { useCellSize, useLayout } from './state/useLayout';
import { ShellLayoutContext, SlotsContext } from './components/ShellSlots';
import { SideModeContext } from './components/SideSection';
import { layoutMode, stepCell } from './lib/layout.mjs';
import { useReview } from './state/useReview';
import { useScanProgress } from './state/useScanProgress';
import { useScanStatus } from './state/useScanStatus';
import { useStartup } from './state/useStartup';
import { useWhatsNew } from './state/useWhatsNew';
import { useWizard } from './state/useWizard';
import { t, tn, tx } from './lib/i18n.mjs';
import { useLocale } from './state/useLocale';

/** Wires the engine hooks to the screens; every screen is a plain component that gets what it shows as props. */
export function App() {
  useLocale();
  const toast = useToast();
  const run = useRun();
  const [page, setPage] = useState<Page>('Library');
  const [jobId, setJobId] = useState<number | null>(null);
  const [profile, setProfile] = useState('motorsport');
  const [draft, setDraft] = useState<ScanDraft>({ root: '', label: '' });
  const [starting, setStarting] = useState(false);
  const [showImport, setShowImport] = useState(false);
  /** A `scan` call that threw before an album existed; the scan screen keeps its plain reason in view. */
  const [scanError, setScanError] = useState<ScanFailure | null>(null);
  // A Settings tab another screen asked for; the nonce lets the same tab be asked for twice.
  const [settingsTab, setSettingsTab] = useState<{ id: SettingsTabId; nonce: number } | undefined>();
  // Best-effort mirror of Review's loupe/compare state, only for the Enter-key open-guard and dev-start below;
  // Review.tsx owns the real `view` state and App reaches it through `reviewVerbs` (see useHotkeys wiring).
  const [viewer, setViewer] = useState(false);
  /** The Review view (grid, loupe, compare), mirrored here so the shell can pick that mode's panel layout. */
  const [reviewView, setReviewView] = useState<ReviewView>('grid');
  useEffect(() => { if (page !== 'Review') setReviewView('grid'); }, [page]);
  const layout = useLayout(layoutMode(page, reviewView));
  const [libCell, setLibCell] = useCellSize('albums');
  const [burstCell, setBurstCell] = useCellSize('bursts');
  const [sideTopEl, setSideTopEl] = useState<HTMLElement | null>(null);
  const [sideEl, setSideEl] = useState<HTMLElement | null>(null);
  const [inspEl, setInspEl] = useState<HTMLElement | null>(null);
  const slots = useMemo(() => ({ sideTop: sideTopEl, side: sideEl, insp: inspEl }), [sideTopEl, sideEl, inspEl]);
  const [help, setHelp] = useState(false);
  const [showBoxes, setShowBoxes] = useLocalFlag('conrod.boxes', true);
  const [dev, setDev] = useState<DevStart | null>(null);
  const reviewVerbs = useRef<ReviewVerbs>(noReviewVerbs);
  const whatsNew = useWhatsNew();

  const rv = useReview(jobId, run);
  const eng = useEngine(jobId, rv.refresh, run);
  const pickLabel = typeof eng.settings.pick_label === 'string' ? eng.settings.pick_label : null;
  const { setPickLabel } = rv;
  useEffect(() => { setPickLabel(pickLabel); }, [pickLabel, setPickLabel]);
  // Who actually serves the moments job, in plain words (a cloud service, else the local path).
  const decisionService = decisionServiceLabel(eng.settings);
  const startup = useStartup();
  const appVersion = useAppVersion();
  const wizard = useWizard({ ready: eng.ready, settings: eng.settings, albums: eng.jobs.length, markSeen: whatsNew.markSeen });
  const { status } = eng;
  // Dev mode: the engine read `--dev` / `CONROD_DEV=1`. The DEV + live-reload
  // chips, the splash strip and the Settings banner all read this one object.
  const version = appVersion ?? (mocked ? '0.0.0-mock' : '');
  const devInfo = useDevInfo({ dev: eng.dev, devUrl: eng.devUrl, devHome: eng.devHome, version, mocked });
  const reloadState = useReloadState(devInfo);
  useEffect(() => { document.title = windowTitle('Conrod', eng.dev); }, [eng.dev]);
  const scanning = status.activeJob !== null;
  const scanLive = useScanProgress(status.activeJob);
  /** The live state and stored status per album seen on the previous event, so only a real finish acts. */
  const lastScanState = useRef<Record<number, string>>({});
  const lastJobStatus = useRef<Record<number, string>>({});
  const reviewOffered = useRef(new Set<string>());
  // The Import screen promises "Review opens when the scan finishes": keep that promise once, here.
  // Still on that album's Scan screen -> open Review. Already in its Review -> nothing. Elsewhere -> a toast action.
  const offerReview = (id: number, state: string) => {
    if (state !== 'done' && state !== 'done_errors') return;
    const key = `${id}:finished`;
    if (reviewOffered.current.has(key)) return;
    const action = reviewAfterScan({ state, page, jobId, finishedJobId: id });
    if (!action) return;
    reviewOffered.current.add(key);
    if (action === 'open') {
      setJobId(id);
      setPage('Review');
      return;
    }
    const album = eng.jobs.find((j) => j.id === id)?.label ?? t('This album');
    toast(t('{album} is ready to review.', { album }), {
      tone: 'ok',
      action: { label: t('Open review'), onClick: () => { setJobId(id); setPage('Review'); } },
    });
  };
  // A terminal live event is the fastest signal; the stored album status is the fallback if no final event arrives.
  useEffect(() => {
    for (const [key, live] of Object.entries(scanLive)) {
      const id = Number(key);
      const state = live.progress?.state;
      const previous = lastScanState.current[id];
      lastScanState.current[id] = state ?? '';
      if (previous === 'running') offerReview(id, state ?? '');
    }
  }, [scanLive, page, jobId]); // eslint-disable-line react-hooks/exhaustive-deps -- offerReview reads the current page/job
  useEffect(() => {
    for (const job of eng.jobs) {
      const previous = lastJobStatus.current[job.id];
      lastJobStatus.current[job.id] = job.status;
      if (job.status === 'scanning' && previous !== 'scanning') reviewOffered.current.delete(`${job.id}:finished`);
      if (previous && previous !== job.status && ['scanning', 'queued', 'stopped', 'incomplete', 'error'].includes(previous)) {
        offerReview(job.id, job.status);
      }
    }
  }, [eng.jobs, page, jobId]); // eslint-disable-line react-hooks/exhaustive-deps -- offerReview reads the current page/job
  /** The selected album's scan, read on entry, so the Scan screen is whole on re-entry, restart or a queued album. */
  const scanStatus = useScanStatus(jobId, status.activeJob);
  const identifyLive = useIdentifyProgress();
  /** The identify live for the album the activity block is about, so its count leads while it runs. */
  const activityIdentify = useMemo(() => {
    const key = status.operations.find((k) => k.startsWith('Identifying:'));
    const id = status.activeJob ?? (key ? Number(key.slice('Identifying:'.length)) : null);
    return id != null && Number.isFinite(id) ? identifyLive[id] : undefined;
  }, [status.operations, status.activeJob, identifyLive]);
  /** The album on screen, and its resolved settings — the single source of the
   *  flowchart's greyed steps, VRAM/concurrency and type suggestion. */
  const currentAlbum = eng.jobs.find((j) => j.id === jobId) ?? null;
  const resolvedSummary = useMemo(() => (currentAlbum
    ? applyOverrides(
      defaultSummary(String(currentAlbum.scan_profile || eng.settings.scan_profile || 'motorsport')),
      overridesOf(albumSetting(currentAlbum, 'overrides', null)),
      overridesOf(albumSetting(currentAlbum, 'user_defaults', null)),
    )
    : null), [currentAlbum, eng.settings.scan_profile]);
  const surfaceSubject = useMemo(() => subjectWords(resolvedSummary), [resolvedSummary]);
  const albumResolvedSettings = useMemo(() => {
    if (!currentAlbum) return eng.settings;
    return {
      ...eng.settings,
      scan_profile: String(currentAlbum.scan_profile || eng.settings.scan_profile || 'motorsport'),
      identify_ocr: (albumSetting(currentAlbum, 'identify_ocr', eng.settings) as boolean | undefined) ?? true,
      identify_decision: (albumSetting(currentAlbum, 'identify_decision', eng.settings) as boolean | undefined) ?? true,
      use_vlm: albumVisionOn(currentAlbum, eng.settings),
      read_plates: resolvedSummary ? isOn(resolvedSummary, 'plates') : Boolean(albumSetting(currentAlbum, 'read_plates', eng.settings)),
      read_numbers: resolvedSummary ? isOn(resolvedSummary, 'numbers') : Boolean(albumSetting(currentAlbum, 'read_numbers', eng.settings)),
      read_text: Boolean(albumSetting(currentAlbum, 'read_text', eng.settings)),
      moments_detect: resolvedSummary ? isOn(resolvedSummary, 'moments_detect') : eng.settings.moments_detect !== false,
      // The order the engine will run for this album: its own, else the global default.
      identify_order: albumSetting(currentAlbum, 'identify_order', eng.settings) as string[] | undefined,
      identify_parallel: Boolean(albumSetting(currentAlbum, 'identify_parallel', eng.settings)),
    };
  }, [eng.settings, currentAlbum, resolvedSummary]);
  const albumIdentifyOrder = Array.isArray(albumResolvedSettings.identify_order) ? albumResolvedSettings.identify_order : undefined;
  const identifyVram: IdentifyVram | null = eng.identifyVram
    ?? (eng.settings as unknown as { identifyVram?: IdentifyVram | null }).identifyVram
    ?? null;
  /**
   * The single run snapshot. One object, built from the engine `status` + live
   * events (hydrate-then-live) plus the album's resolved settings, drives the
   * TitleBar badge, the jobs dropdown, the Scan/Ingest flowchart, lane grid,
   * header counters and the run surface. Nothing downstream invents a stage, a
   * worker or a status.
   */
  const runSnapshot = useMemo<RunSnapshot>(() => buildRunSnapshot({
    status, jobs: eng.jobs, liveByJob: scanLive, hydrate: scanStatus, seed: scanError, jobId,
    settings: albumResolvedSettings, album: currentAlbum, identifyVram, decisionService, subject: surfaceSubject,
  }) as RunSnapshot, [status, eng.jobs, scanLive, scanStatus, scanError, jobId, albumResolvedSettings, currentAlbum, identifyVram, decisionService, surfaceSubject]);
  const rawStagePause = albumSetting(currentAlbum, 'native_stage_pause', null);
  const pausedIdentifyStages = Array.isArray(rawStagePause)
    ? rawStagePause.filter((s): s is string => typeof s === 'string' && s.startsWith('identify:'))
    : [];
  const identifyPaused = status.tasks.some((task) => task.state === 'paused' && /^Identifying\b/.test(task.label))
    || pausedIdentifyStages.length > 0;
  // Review stays open while its album scans: it shows the frames already measured, and the
  // pipeline actions (cull, identify, write) stay disabled by Review's own `busy` rule.
  const view: Page = page;
  const running = jobId != null && status.activeJob === jobId && (scanLive[jobId]?.progress.state ?? 'running') === 'running';
  const health = healthStatus({ tasks: status.tasks, models: eng.models });
  // The request is for one visit: leaving Settings forgets it, so the next visit opens on the first tab.
  useEffect(() => { if (page !== 'Settings') setSettingsTab(undefined); }, [page]);
  // The Vision off card's button: switch vision on for this album alone, or go and set a service up.
  const visionAction = (action: VisionAction['id']) => {
    if (action === 'service') {
      setSettingsTab({ id: 'identification', nonce: Date.now() });
      setPage('Settings');
      return;
    }
    if (jobId == null) return;
    void run(async () => {
      await engine.updateJobSettings(jobId, { use_vlm: true });
      await eng.refreshJobs();
      toast(t("Reading is on for this album. Run Identify again to use it."), { tone: 'ok' });
    });
  };

  /** A greyed step's shortcut: open this album's Manage shoot. */
  const [shootSettingsNonce, setShootSettingsNonce] = useState(0);
  const openShootSettings = () => {
    if (jobId == null) return;
    setPage('Review');
    setShootSettingsNonce((v) => v + 1);
  };
  /** Per-stage controls (pause, skip, rerun) sent to the engine. */
  const stageControl = (
    action: 'stage_pause' | 'stage_skip' | 'stage_rerun',
    stage: string,
    extra?: { paused?: boolean; skip?: boolean; full?: boolean },
  ) => void run(async () => {
    if (jobId == null) return;
    await engine.stageControl(action, jobId, stage, extra);
    eng.setStatus(await engine.status());
    await eng.refreshJobs();
    // A skip is stored on the album and read by every later run: say so, and say how to undo it.
    if (action === 'stage_skip') {
      toast(extra?.skip === false
        ? t('{stage} will run again on later runs of this album.', { stage: stageName(stage) })
        : t('{stage} skipped. It stays skipped on later runs of this album until you undo it.', { stage: stageName(stage) }), { tone: 'ok' });
    }
  });
  /** Resume one parked stage (not the scan): the stage control, never `resume_scan`. */
  const resumeStage = (stage: string) => void run(async () => {
    const id = status.activeJob ?? jobId;
    if (id == null) return;
    await engine.stageControl('stage_pause', id, stage, { paused: false });
    eng.setStatus(await engine.status());
    await eng.refreshJobs();
    toast(t('{stage} resumed.', { stage: stageName(stage) }));
  });
  /** Pause or resume all Identify sub-stages (OCR, Decision, Vision) cleanly at their next ask boundary. */
  const pauseIdentify = (paused: boolean) => void run(async () => {
    if (jobId == null) return;
    for (const stage of ['identify:ocr', 'identify:decision', 'identify:vision']) {
      await engine.stageControl('stage_pause', jobId, stage, { paused });
    }
    eng.setStatus(await engine.status());
    await eng.refreshJobs();
    toast(paused ? t("Reading paused after the photos in hand.") : t("Reading again."));
  });
  /** Accept a shoot-type suggestion: one click, never silent; only un-run Vision prompts change. */
  const acceptTypeSuggestion = (type: string) => void run(async () => {
    if (jobId == null) return;
    const res = await engine.acceptTypeSuggestion(jobId, type);
    await eng.refreshJobs();
    if (res && res.accepted === false) {
      toast(res.note || t("Reading has already run for this album; nothing to change."));
    } else {
      toast(t("Shoot type changed. Only the reading still to come will use it."), { tone: 'ok' });
    }
  });
  const handleSettingsSaved = (saved: SettingsMap) => {
    eng.setSettings(saved);
    void eng.refreshIdentifyVram().catch(() => undefined);
  };

  useEffect(() => {
    if (eng.ready && typeof eng.settings.scan_profile === 'string') setProfile(eng.settings.scan_profile);
  }, [eng.ready]); // eslint-disable-line react-hooks/exhaustive-deps -- only the first load seeds the chosen scan type

  useEffect(() => {
    if (!import.meta.env.DEV || !mocked) return;
    void import('./lib/mock').then((m) => {
      const d = m.devStart();
      setDev(d);
      if (d.page) setPage(d.page);
      if (d.jobId) setJobId(d.jobId);
      // QA only: `?page=settings&tab=identification` opens a tab directly for screenshots.
      if (d.page === 'Settings') {
        const tab = new URLSearchParams(location.search).get('tab');
        if (tab) setSettingsTab({ id: tab as SettingsTabId, nonce: 1 });
      }
    });
  }, []);
  useEffect(() => {
    if (dev?.viewer && rv.frames.length) { setViewer(true); reviewVerbs.current.setView('loupe'); setDev({ ...dev, viewer: false }); }
  }, [dev, rv.frames.length]);

  const dropping = useFolderDrop((folder) => {
    setDraft({ root: folder, label: filename(folder) });
    setShowImport(true);
    toast(t('Ready to import {folder}. Check the options and press Import.', { folder: filename(folder) }));
  });

  const startScan = async (args: ScanArgs, defaults?: ImportDefaults) => {
    setStarting(true);
    setScanError(null);
    // The sheet's choices belong to this album: they travel with the scan and
    // land in its job settings. Global defaults are only changed from Settings.
    const scan: ScanArgs = defaults
      ? {
          ...args, scanProfile: defaults.scan_profile, blurStrictness: defaults.blur_strictness, burstGap: defaults.burst_gap,
          groupingStacks: defaults.grouping_stacks, groupingSensitivity: defaults.grouping_sensitivity, groupingPause: defaults.grouping_pause,
          groupingKeepPans: defaults.grouping_keep_pans, groupingFocusAnchor: defaults.grouping_focus_anchor,
          groupingMerge: defaults.grouping_merge,
          workflowMode: defaults.workflow_mode, identifyScope: defaults.identify_scope,
          writeRating: defaults.write_xmp, writeLabel: defaults.write_xmp,
          markBurstPicks: defaults.write_xmp, autoApply: defaults.write_xmp,
        }
      : args;
    let id: number | null = null;
    let duplicates = 0, added = 0, started = true, queued = false, queuePosition = 0;
    try {
      // Narrow the try: ONLY a failure to START the scan is a scan failure. The
      // follow-up reads below run after acceptance — a failure there is its own
      // surfaced error, never a bogus "scan failed" banner.
      const r = await engine.scan(scan);
      id = r.jobId; duplicates = r.duplicates ?? 0; added = r.added ?? 0;
      started = r.scanning ?? true; queued = r.queued ?? false; queuePosition = r.queuePosition ?? 0;
    } catch (e) {
      // A scan that never started gets one plain reason on the Ingest screen, not a raw toast.
      // Clear jobId when a fresh import failed before creating an album so a
      // previously open album never hides the import error banner.
      const jid = 'jobId' in scan ? scan.jobId : null;
      const root = 'root' in scan ? scan.root : draft.root;
      const label = 'label' in scan ? scan.label : (jid != null ? eng.jobs.find((j) => j.id === jid)?.label ?? draft.label : draft.label);
      setScanError({ ...classifyScanError(String(e), { root, label }), jobId: jid ?? undefined, label, raw: String(e), args: scan });
      setJobId(jid ?? null);
      setShowImport(false);
      setPage('Scan');
      return;
    } finally {
      setStarting(false);
    }
    // The scan is running. A failed status/jobs read must NOT look like a failed scan.
    try {
      await eng.refreshJobs();
      eng.setStatus(await engine.status());
    } catch (e) {
      toast(t('The scan started, but its status could not be refreshed: {error}', { error: String(e) }), { tone: 'error' });
    }
    if (id != null) setJobId(id);
    setShowImport(false);
    // A folder that is already an album gains only its new frames: say what
    // was skipped instead of silently scanning (or duplicating) again.
    if (!started && added === 0 && duplicates > 0) {
      setPage('Library');
      toast(tn('{n} photo is already in this library. Nothing was imported.', '{n} photos are already in this library. Nothing was imported.', duplicates, { n: duplicates.toLocaleString() }), { tone: 'ok' });
      return;
    }
    // Another scan was running: the album is made and waits its turn; the
    // running one starts it when it ends.
    if (queued) {
      setPage('Library');
      toast(t('Album queued. {position}. It starts when the running scan finishes.', { position: queueLabel(Math.max(0, queuePosition - 1)) }), { tone: 'ok' });
      return;
    }
    if (duplicates > 0) {
      toast(added ? t('{skipped} already-imported photos were skipped; {added} new {frames} added.', { skipped: duplicates.toLocaleString(), added, frames: tn('frame', 'frames', added) }) : t('{skipped} already-imported photos were skipped.', { skipped: duplicates.toLocaleString() }), { tone: 'ok' });
    }
    setPage('Scan');
    if (inTauri) void getCurrentWindow().requestUserAttention(UserAttentionType.Informational);
  };
  /** `scope` is the run's override; absent, the engine reads the album's own `identify_scope`. `onlyNew` reads just the subjects nobody has read yet. */
  const identify = (id: number, scope?: Scope, onlyNew = false) => void run(async () => {
    setJobId(id);
    setPage('Identify');
    // Clear any leftover identify stage pauses so a fresh/continued run starts moving right away.
    for (const stage of ['identify:ocr', 'identify:decision', 'identify:vision']) {
      await engine.stageControl('stage_pause', id, stage, { paused: false }).catch(() => undefined);
    }
    await engine.identify(id, scope, onlyNew);
    await eng.refreshJobs();
    // A skip from an earlier run still applies: say so now, with the way back on the page that opens.
    const kept = skippedStageIds({ album: eng.jobs.find((j) => j.id === id) ?? null }).filter((s) => s.startsWith('identify:'));
    toast(kept.length
      ? t('Identification started. {stages} stays skipped from an earlier run; undo it on this page.', { stages: kept.map(stageName).join(t(' and ')) })
      : t("Reading started."));
  });
  /** Continue a stopped reading on the Identify page, reading only subjects nobody has read. */
  const resumeIdentify = (j: { id: number }) => identify(j.id, undefined, true);
  const write = (id: number, dryRun: boolean) => void run(async () => {
    await engine.write(id, dryRun);
    toast(dryRun ? t("Checking what would be written. The activity menu lists it and no file is touched.") : t("Writing started. Progress is in the activity menu."));
  });
  const openJob = (id: number) => {
    const job = eng.jobs.find((j) => j.id === id);
    // A stale null-job import failure must not follow the user into an album.
    setScanError(null);
    setJobId(id);
    // The primary entry point: hydrate from scan_status on jobId change, then go live.
    setPage(openJobPage(job, status.activeJob));
  };

  const actions: StatusActions = {
    pause: () => void run(async () => { await engine.pause(); toast(t("Pausing after the photos in hand.")); }),
    resume: () => void run(async () => { await engine.resumeScan(); toast(t("Resuming")); }),
    resumeStage,
    stop: () => void run(async () => {
      const s = await engine.stop();
      eng.setStatus(s as Status);
      toast(t("Stopping after the photos in hand. Everything read so far is kept."));
    }),
    cancel: (key) => void run(() => engine.cancelOperation(key)),
    unqueue: (j: Job) => void run(async () => {
      await engine.unqueue(j.id);
      eng.setStatus(await engine.status());
      await eng.refreshJobs();
      toast(t('{album} is out of the queue. Start it from its card when you’re ready.', { album: j.label }));
    }),
  };
  // Albums waiting their turn, in the engine's order, named from the loaded job list.
  const queueJobs = (status.queue ?? []).map((id) => eng.jobs.find((j) => j.id === id)).filter((j): j is Job => Boolean(j));

  useHotkeys({
    page: view, viewerOpen: viewer, rejected: () => reviewVerbs.current.rejected(), picked: () => reviewVerbs.current.picked(),
    stepFrame: (d, repeat) => reviewVerbs.current.stepFrame(d, repeat),
    stepBurst: (d) => reviewVerbs.current.stepBurst(d),
    nextBurst: (d) => reviewVerbs.current.nextBurst(d),
    nextUndecided: () => reviewVerbs.current.nextUndecided(),
    enter: () => reviewVerbs.current.enter(),
    mark: (values) => reviewVerbs.current.mark(values),
    stackAction: (mode) => reviewVerbs.current.stackAction(mode),
    toggleSelection: () => reviewVerbs.current.toggleSelection(),
    selectAll: () => reviewVerbs.current.selectAll(),
    undo: () => reviewVerbs.current.undo(),
    redo: () => reviewVerbs.current.redo(),
    openViewer: () => { if (!rv.loading && rv.frame && reviewView === 'grid') { setViewer(true); reviewVerbs.current.setView('loupe'); } },
    closeOverlays: () => {
      if (help || showImport) { setHelp(false); setShowImport(false); return; }
      setViewer(false);
      reviewVerbs.current.escape();
    },
    toggleHelp: () => setHelp((v) => !v),
    setView: (v) => { if (rv.loading && v !== 'grid') return; setViewer(v === 'loupe'); reviewVerbs.current.setView(v); },
    togglePanel: (panel) => layout.toggle(panel),
    toggleAllPanels: layout.toggleAll,
    openImport: () => setShowImport(true),
    stepSize: (delta) => {
      if (page === 'Library') { setLibCell(stepCell(libCell, delta)); return true; }
      if (page === 'Review' && reviewVerbs.current.view === 'grid') { setBurstCell(stepCell(burstCell, delta)); return true; }
      return false;
    },
  });
  const crumbs: Crumb[] = (() => {
    const library: Crumb = { label: tx('Library'), onClick: () => setPage('Library') };
    if (page === 'Library') return [{ label: tx('Library') }];
    if (page === 'Settings') return [library, { label: tx('Settings') }];
    const album = { label: currentAlbum?.label ?? tx('Album'), onClick: () => setPage('Review') };
    if (page === 'Review') return rv.frame ? [library, album, { label: filename(rv.frame.path), mono: true }] : [library, album];
    return [library, { ...album, onClick: () => setPage('Review') }, { label: page === 'Scan' ? tx('Import') : tx('Identify') }];
  })();

  return (
    <SideModeContext.Provider value={layout.mode}>
    <SlotsContext.Provider value={slots}>
    <ShellLayoutContext.Provider value={layout}>
    <div className="app" style={layout.vars}>
      <TitleBar crumbs={crumbs} status={status} dev={devInfo} reloadState={reloadState} />
      <div className={`shell${layout.sideHidden ? ' side-off' : ''}${page === 'Review' ? ' has-insp' : ''}${layout.overlay ? ' insp-overlay' : ''}${layout.inspHidden ? ' insp-off' : ''}`} data-mode={layout.mode}>
      <Sidebar page={view} jobs={eng.jobs} jobId={jobId} activeJob={status.activeJob} queue={status.queue ?? []} onLibrary={() => setPage('Library')} onOpenJob={openJob} topRef={setSideTopEl} slotRef={setSideEl}
        activity={<ActivityBlock status={status} jobs={eng.jobs} models={eng.models} health={health} actions={actions} defaultOpen={dev?.popover ?? false}
          scanRows={runSnapshot.jobs} activeJobId={runSnapshot.activeJob ?? status.activeJob} onOpenJob={openJob} scanPaused={runSnapshot.paused} parkedStages={runSnapshot.parkedStages}
          scan={status.activeJob != null ? scanLive[status.activeJob] : undefined} identify={activityIdentify} />}
        onImport={() => setShowImport(true)} onSettings={() => setPage('Settings')} onHelp={() => setHelp(true)} updateWaiting={settingsDot(status)} />
      {!layout.sideHidden && <PanelResizer edge="right" size={layout.sideW} onSize={layout.setSideW} onReset={layout.resetSideW} label={t("Resize the sidebar")} />}
      <button type="button" className={`edge-btn side${layout.sideHidden ? ' off' : ''}`} onClick={() => layout.toggle('side')}
        title={layout.sideHidden ? t('Show the sidebar (F7)') : t('Hide the sidebar (F7)')} aria-label={layout.sideHidden ? t('Show the sidebar') : t('Hide the sidebar')}>
        <Icon name={layout.sideHidden ? 'chevRight' : 'chevLeft'} size={12} />
      </button>
      <main className="stage" key={view}>
        {view === 'Library' && (
          <Library jobs={eng.jobs} scanning={scanning} live={scanLive} activeJob={status.activeJob} queue={status.queue ?? []}
            cell={libCell} onCell={setLibCell} onSetup={wizard.openManually} onOpen={(j) => openJob(j.id)} onNewScan={() => setShowImport(true)}
            onResume={(j) => void startScan({ jobId: j.id })} onUnqueue={actions.unqueue}
            onResumeIdentify={resumeIdentify}
            onJobsChanged={eng.refreshJobs}
            onDelete={(j) => void run(async () => {
              await engine.deleteJob(j.id);
              await eng.refreshJobs();
              if (jobId === j.id) setJobId(null);
              toast(t("Album forgotten. Your photos are not touched."));
            })} />
        )}
        {view === 'Scan' && (
          <ScanScreen job={eng.jobs.find((j) => j.id === jobId)} live={jobId != null ? scanLive[jobId] : undefined} scanStatus={scanStatus} running={running}
            queue={queueJobs} onUnqueue={actions.unqueue} runSnapshot={runSnapshot} settings={eng.settings}
            paused={runSnapshot.paused} run={run} onSettingsSaved={handleSettingsSaved}
            identify={jobId != null ? identifyLive[jobId] : undefined} status={status} identifyPaused={identifyPaused}
            identifyOrder={albumIdentifyOrder}
            model={vlmModelLabel(eng.settings)} decisionService={decisionService} scanError={scanError}
            onResumeJob={() => { if (jobId != null) void startScan({ jobId }); }}
            onRetryScan={() => { if (scanError?.args) void startScan(scanError.args); else if (jobId != null) void startScan({ jobId }); else actions.resume(); }}
            onPause={actions.pause} onResume={actions.resume}
            onPauseIdentify={() => pauseIdentify(true)} onResumeIdentify={() => pauseIdentify(false)}
            onCancel={actions.stop} onCancelOperation={actions.cancel} onVisionAction={visionAction}
            surface={runSnapshot.surface} onStageControl={stageControl} onAcceptTypeSuggestion={acceptTypeSuggestion} onOpenShootSettings={openShootSettings}
            onReview={() => setPage('Review')} onLibrary={() => setPage('Library')} />
        )}
        {view === 'Identify' && (
          <IdentifyScreen job={eng.jobs.find((j) => j.id === jobId)} live={jobId != null ? identifyLive[jobId] : undefined}
            status={status} model={vlmModelLabel(eng.settings)} decisionService={decisionService}
            identifyOrder={albumIdentifyOrder}
            paused={identifyPaused} onPause={() => pauseIdentify(true)} onResume={() => pauseIdentify(false)}
            onStageControl={stageControl} onCancel={actions.cancel} onVisionAction={visionAction} onReview={() => setPage('Review')}
            onContinueIdentify={() => {
              if (jobId == null) return;
              const job = eng.jobs.find((j) => j.id === jobId);
              // A scan cut short resumes at the stage it recorded, which is the
              // identify it was in. A finished album whose identify ran on its
              // own reads only the subjects nobody has; both decide only the
              // frames nobody has judged, so nothing paid for runs twice.
              if (job && job.status !== 'done' && job.status !== 'done_errors') void startScan({ jobId });
              else if (jobId != null) identify(jobId, undefined, true);
            }} />
        )}
        {view === 'Review' && (
          <ReviewScreen rv={rv} jobs={eng.jobs} jobId={jobId} scanning={status.activeJob === jobId && jobId !== null} status={status} settings={eng.settings}
            showBoxes={showBoxes} onToggleBoxes={() => setShowBoxes((v) => !v)} verbs={reviewVerbs} onViewChange={(v) => { setReviewView(v); setViewer(v === 'loupe'); }}
            onJobsChanged={eng.refreshJobs} cell={burstCell} onCell={setBurstCell} onCull={() => jobId != null && void startScan({ jobId })} onIdentify={(scope, onlyNew) => jobId != null && identify(jobId, scope, onlyNew)} onOpenViewer={() => setViewer(true)} onInspector={() => layout.toggle('insp')} inspectorOpen={!layout.inspHidden} onHelp={() => setHelp(true)}
              onLibrary={() => setPage('Library')} onWatchIdentify={() => jobId != null && setPage('Identify')} onWatchScan={() => setPage('Scan')}
              openShootSettings={shootSettingsNonce}
              onAcceptAll={() => void run(async () => {
                const ids = rv.review.detections.filter((d) => !d.reviewed && rv.review.frames.some((f) => f.id === d.image_id && !subjectExcluded(f, d))).map((d) => d.id);
                if (ids.length) await call('bulk_edit', { ids, reviewed: true });
                await call('seed_known', { jobId });
                await rv.refresh();
                toast(t('{count} subjects accepted. Write XMP when you’re ready.', { count: ids.length.toLocaleString() }), { tone: 'ok' });
              })}
              onSkipIdentify={() => void run(async () => {
                if (jobId == null) return;
                await engine.cancelOperation(`Identifying:${jobId}`);
                eng.setStatus(await engine.status());
                const ids = rv.review.detections.filter((d) => !d.reviewed).map((d) => d.id);
                if (ids.length) await call('bulk_edit', { ids, reviewed: true });
                await rv.refresh();
                toast(t("Identification skipped. Write XMP when you're ready."), { tone: 'ok' });
              })}
              onSkipAlbumIdentify={() => void run(async () => {
                if (jobId == null) return;
                const r = await engine.skipIdentify(jobId);
                await rv.refresh();
                toast(t('Skipped. {count} subjects accepted as they stand.', { count: r.skipped.toLocaleString() }), { tone: 'ok' });
              })}
              onWrite={(dryRun) => jobId != null && write(jobId, dryRun)}
              lightroomDev={dev?.lightroom}
              onEdit={(id, updates) => run(async () => { await engine.editDetection(id, updates); await rv.refresh(); })} />
        )}
        {view === 'Settings' && (
          <Settings settings={eng.settings} identifyVram={identifyVram} onSaved={handleSettingsSaved} run={run} toast={toast} jobs={eng.jobs} models={eng.models} onModelsChanged={eng.refreshModels} status={eng.status} installKind={eng.installKind} trayAvailable={eng.trayAvailable}
            onOpenWhatsNew={whatsNew.openManually} onOpenWizard={wizard.openManually} openTab={settingsTab} dev={devInfo} />
        )}
      </main>
      {page === 'Review' && (
        <>
          <aside className="insp" ref={setInspEl} aria-label={t("Photo details")} />
          {!layout.inspHidden && <PanelResizer edge="left" size={layout.inspW} onSize={layout.setInspW} onReset={layout.resetInspW} label={t("Resize the inspector")} />}
          <button type="button" className={`edge-btn insp${layout.inspHidden ? ' off' : ''}`} onClick={() => layout.toggle('insp')}
            title={layout.inspHidden ? t('Show the inspector (F8)') : t('Hide the inspector (F8)')} aria-label={layout.inspHidden ? t('Show the inspector') : t('Hide the inspector')}>
            <Icon name={layout.inspHidden ? 'chevLeft' : 'chevRight'} size={12} />
          </button>
        </>
      )}
      </div>
      <ImportDialog draft={draft} setDraft={setDraft} profile={profile} setProfile={setProfile} settings={eng.settings} status={status} busy={starting}
        onStart={(args, defaults) => void startScan(args, defaults)} visible={showImport} onClose={() => setShowImport(false)} />
      {help && <KeysDialog onClose={() => setHelp(false)} />}
      {dropping && <div className="drop-overlay"><Icon name="drop" size={34} /><b>{t("Drop a folder to scan it")}</b><span>{t("Photos, or a folder of them")}</span></div>}
      <SetupWizard visible={wizard.open} settings={eng.settings} toast={toast} onClose={wizard.close}
        onSaved={(saved) => { handleSettingsSaved(saved); if (typeof saved.scan_profile === 'string') setProfile(saved.scan_profile); }}
        onOpenSettings={() => setPage('Settings')} />
      <WhatsNewSheet visible={whatsNew.open && wizard.decided && !wizard.open} fresh={whatsNew.fresh} earlier={whatsNew.earlier} onClose={whatsNew.close} />
      <Splash gone={eng.ready && startup.settled} status={startup.status} version={appVersion ?? (import.meta.env.DEV && mocked ? '0.0.0-mock' : null)} dev={devInfo} />
    </div>
    </ShellLayoutContext.Provider>
    </SlotsContext.Provider>
    </SideModeContext.Provider>
  );
}
