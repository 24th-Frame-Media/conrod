import { useMemo, useEffect, useLayoutEffect, useRef, useState, type MutableRefObject } from 'react';
import { Confirm, Empty, Icon, Modal } from '../components/basics';
import { Facets } from '../components/Facets';
import { ReviewSidebar } from '../components/ReviewSidebar';
import { LABELS, STAR_STEPS, countOptions, labelCounts as labelCountsOf, showOptions } from '../lib/sideFilters.mjs';
import { Inspector } from '../components/Inspector';
import { InInspector } from '../components/ShellSlots';
import { Filmstrip } from '../components/Filmstrip';
import { StarControl } from '../components/Stars';
import { DEFAULT_PANES, clampFocus, paneIds, parsePanes } from '../lib/comparePanes.mjs';
import type { CategoryFilter } from '../components/DetectionsTable';
import { PhotoGrid } from '../components/PhotoGrid';
import { StackGrid, type StackView } from '../components/StackGrid';
import { allFramesFailed, burstRankMap, decisionOf, defaultFilters, failedFrames, filename, frameExcluded, frameStars, vehicleGroups, visibleFrames, type FrameFacts } from '../lib/review';
import { buildStacks, groupKeyOf, isSingleton, makeStack, nextUndecided, singletonIds, softBursts as softBurstMapOf, stepFlat, stepInStack as stepWithinStack, stepRow, stepStack, suggestionSizes, type Stack } from '../lib/stacks.mjs';
import { edgeFrameId, stepInStack } from '../lib/navigation.mjs';
import { canUseGrid } from '../lib/gridGuard.mjs';
import { applyDecision, decisionCounts, reviewedStacks, stackDecision } from '../lib/decisions.mjs';
import { tasteStacks } from '../lib/taste.mjs';
import { albumSetting } from '../lib/album.mjs';
import { albumVisionChoice, albumVisionOn } from '../lib/vision.mjs';
import { WORKFLOW_OPTIONS, pipelineSteps, workflowIncludesCull, workflowIncludesIdentify, workflowLabel, workflowModeOf, type PipelineStep } from '../lib/workflow.mjs';
import { everythingCount, hasReadings, identifyActionLabel, identifyScopeOf, keeperCount } from '../lib/identify.mjs';
import { RERUN_STAGES, anyRerunRunning, rerunDoneText, rerunHint, rerunLabel, rerunStartedText, runningRerun, type RerunStage } from '../lib/rerun.mjs';
import { call, engine } from '../lib/api';
import { applyLine } from '../lib/apply.mjs';
import { etaText, pct } from '../lib/format';
import { useLocalFlag, useRun } from '../state/hooks';
import { CELL_STEPS, cellIndex } from '../lib/layout.mjs';
import { useToast } from '../state/toast';
import { MenuDropdown, type MenuItem } from '../components/MenuDropdown';
import { ShootSettingsModal } from '../components/ShootSettingsModal';
import { featureLabel, runSaveSteps, saveFailureMessage, type SaveStep } from '../lib/shootSave.mjs';
import { ShootStatsModal } from '../components/ShootStatsModal';
import { ExportSheet } from '../components/ExportSheet';
import { LightroomImport } from '../components/LightroomImport';
import { Identifications } from '../components/Identifications';
import type { Frame, Job, KnownVehicle, MarkValues, Scope, Settings, Status, Task } from '../lib/types';
import { profileLabel, profileParent } from '../lib/types';
import { vlmModelLabel } from '../lib/vlm';
import { facetsFor } from '../lib/facets.mjs';
import { usePresetPolicy } from '../state/usePresetPolicy';
import { isOn, overridesOf } from '../lib/presetPolicy.mjs';
import { identifyTitle as identifyBannerTitle, subjectWords } from '../lib/subjects.mjs';
import { thresholdOf } from '../lib/moments.mjs';
import type { ReviewModel } from '../state/useReview';
import { Viewer } from './Viewer';
import { Compare } from './Compare';
import { t, tn } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';
import { addRange, clearSelection, pruneSelection, selectAll, selectionCountLabel, toggleId } from '../lib/selection.mjs';
import { bulkChanges } from '../lib/bulk.mjs';

import { tx } from '../lib/i18n.mjs';
/** G/E/C hotkeys switch between the grid, the loupe (Viewer) and the compare view. */
export type ReviewView = 'grid' | 'loupe' | 'compare';
/** How App's global hotkey handler reaches into whichever view Review currently owns. */
export type ReviewVerbs = {
  view: ReviewView; setView: (v: ReviewView) => void;
  /** `repeat` is true on a held key's auto-repeat: within-stack movement continues, a jump into the next stack does not. */
  stepFrame: (delta: number, repeat?: boolean) => void; stepBurst: (delta: number) => void; nextBurst: (delta: number) => void;
  nextUndecided: () => void; enter: () => void; escape: () => void;
  mark: (values: MarkValues) => void; rejected: () => boolean; picked: () => boolean;
  /** B / Shift+B: keep this frame and cull its stack, or cull the whole stack. */
  stackAction: (mode: 'keep' | 'cull') => void;
  /** S enters or leaves multi-select; Ctrl+A selects every frame in the current filter. */
  toggleSelection: () => void; selectAll: () => void;
  undo: () => void; redo: () => void;
};
export const noReviewVerbs: ReviewVerbs = {
  view: 'grid', setView: () => {}, stepFrame: () => {}, stepBurst: () => {}, nextBurst: () => {}, nextUndecided: () => {},
  enter: () => {}, escape: () => {}, mark: () => {}, rejected: () => false, picked: () => false,
  stackAction: () => {}, toggleSelection: () => {}, selectAll: () => {},
  undo: () => {}, redo: () => {},
};

function currentItem(task: Task): string {
  const detail = task.detail?.trim();
  if (!detail) return 'Opening the next photo…';
  return detail.split(/[\\/]/).at(-1) ?? detail;
}

function IdentificationBanner({ task, settings, title, onSkip }: { task: Task; settings: Settings; title: string; onSkip: () => void }) {
  const models = [
    settings.read_plates && 'plate reader',
    (settings.read_plates || settings.read_numbers) && 'OCR',
    settings.use_vlm && (vlmModelLabel(settings) ?? 'no service'),
    settings.group_vehicles && 'visual matcher',
  ].filter(Boolean) as string[];
  const percent = task.total > 0 ? Math.min(100, Math.round((task.done / task.total) * 100)) : 0;

  return (
    <section className="identify-strip" aria-live="polite">
      <div className="identify-strip-main">
        <div className="identify-strip-left">
          <span className="work-spinner" />
          <span className="identify-strip-title">{title}</span>
          <span className="identify-strip-pct">{percent}%</span>
          <span className="identify-strip-sep">·</span>
          <span className="identify-strip-file selectable" title={task.detail ? engineText(task.detail) : undefined}>{currentItem(task)}</span>
          <span className="identify-strip-count selectable">{t('({done} of {total})', { done: task.done.toLocaleString(), total: task.total.toLocaleString() })}</span>
        </div>
        <div className="identify-strip-right">
          {models.length > 0 && <span className="identify-strip-models selectable">{t('Using {models}', { models: models.join(' · ') })}</span>}
          <button
            type="button"
            className="ghost small identify-strip-skip"
            title={t("Stop reading, keep what is read, and go to the album.")}
            onClick={onSkip}
          >
            {t("Skip")}</button>
        </div>
      </div>
      <div className="identify-progress"><i style={{ width: `${percent}%` }} /></div>
    </section>
  );
}

type Props = {
  rv: ReviewModel; jobs: Job[]; jobId: number | null; scanning: boolean; status: Status; settings: Settings;
  showBoxes: boolean; onToggleBoxes: () => void; verbs: MutableRefObject<ReviewVerbs>;
  onIdentify: (scope?: Scope, onlyNew?: boolean) => void; onCull: () => void;
  onOpenViewer: () => void; onLibrary: () => void;
  /** Thumbnail width in px (one of the five slider steps) and its setter; App owns it so + and - can step it. */
  cell: number; onCell: (px: number) => void;
  /** The view changed (grid, loupe, compare): the shell follows it to pick the panel layout. */
  onViewChange?: (view: ReviewView) => void;
  onEdit: (detectionId: number, updates: Record<string, string | string[] | null>) => unknown;
  onAcceptAll: () => void; onSkipIdentify: () => void;
  /** Accept the album's readings as they stand: no model run, Review opens. */
  onSkipAlbumIdentify: () => void;
  onWrite: (dryRun: boolean) => void;
  /** Reopen the live identification flow from the stepper while a run is going. */
  onWatchIdentify: () => void;
  /** Reopen the scan while it is still running, from the "frames already measured" banner. */
  onWatchScan: () => void;
  /** The album settings changed: reload the shot list so the new values show. */
  onJobsChanged: () => Promise<unknown> | void;
  /** Show or hide the inspector column (F8), from the grid's compact decision strip. */
  onInspector?: () => void;
  inspectorOpen?: boolean;
  /** Open the keyboard shortcut list, from the hint line under the grid. */
  onHelp?: () => void;
  /** Dev start only (`?mock=1&lightroom=…`): open the sheet or dialog a screenshot needs. */
  lightroomDev?: 'export' | 'sent' | 'import' | 'imported' | 'stats';
  /** Nonce incremented by a disabled flowchart node's shortcut to open this
   *  album's shoot settings modal, even if it was opened previously. */
  openShootSettings?: number;
};

/** A burst/duplicate/vehicle group with the words the card shows. */
function describe(stack: Stack<Frame>, facts: Map<number, FrameFacts>, ranks: Map<number, number>, extra?: { title: string; subtitle: string; photoWord?: string }): StackView {
  if (extra) return { ...stack, ...extra, ranks };
  const x = facts.get(stack.lead.id);
  const title = x?.vehicle || x?.plate || (x?.number && `#${x.number}`) || filename(stack.lead.path);
  const n = stack.frames.length;
  const photos = n === stack.total ? (n === 1 ? t('1 photo') : t('{n} photos', { n })) : t('{n} of {total} photos', { n, total: stack.total });
  return { ...stack, title, subtitle: `${photos}${x?.plate ? ` · ${x.plate}` : ''}${x?.number ? ` · #${x.number}` : ''}${x?.team ? ` · ${x.team}` : ''}`, ranks };
}

const byFrame = (stacks: StackView[]) => {
  const map = new Map<number, StackView>();
  for (const s of stacks) for (const f of s.frames) if (!map.has(f.id)) map.set(f.id, s);
  return map;
};

/**
 * The one reset that cannot be undone: a typed RESET guards the red button, and
 * the dialog says exactly what goes and what stays. Kept apart from `Confirm`
 * because it has a field, a busy state and a "Cancel first" focus.
 */
function ResetAlbumDialog({ onCancel, onConfirm }: { onCancel: () => void; onConfirm: () => Promise<void> }) {
  const [typed, setTyped] = useState('');
  const [busy, setBusy] = useState(false);
  const ready = typed.trim().toLowerCase() === 'reset' && !busy;
  return (
    <Modal label={t('Reset this album?')} className="small-dialog" onClose={() => { if (!busy) onCancel(); }}>
      <div className="dialog-head"><h3>{t("Reset this album?")}</h3></div>
      <div className="dialog-body">
        <p>{t('This puts')} <strong>{t("this album")}</strong> {t('back to the moment it was created. It deletes, here only:')}</p>
        <ul className="reset-ledger">
          <li>{t("every measurement and cull verdict")}</li>
          <li>{t("every star, pick and reject")}</li>
          <li>{t("every identification (numbers, plates, names)")}</li>
          <li>{t("the autofocus reads and the grouping")}</li>
        </ul>
        <p>{t('It keeps the album and its settings, ready to scan again.')} <strong>{t("Your photos and XMP sidecars are never touched.")}</strong></p>
        <label className="reset-confirm">
          <span>{t('Type')} <strong>{t("RESET")}</strong> {t('to confirm')}</span>
          <input value={typed} onChange={(e) => setTyped(e.target.value)} placeholder={t("RESET")}
            spellCheck={false} autoComplete="off" disabled={busy} aria-label={t("Type RESET to confirm")} />
        </label>
      </div>
      <div className="actions-row end">
        <button className="ghost" onClick={onCancel} disabled={busy} autoFocus>{t("Cancel")}</button>
        <button className="danger solid" disabled={!ready}
          onClick={() => { setBusy(true); void onConfirm().finally(() => setBusy(false)); }}>
          {busy ? t("Resetting…") : t("Reset album")}
        </button>
      </div>
    </Modal>
  );
}

/** Toolbar (album, view, search, stars, sort, actions), facets, the card grid and the inspector. */
export function ReviewScreen({ rv, jobs, jobId, scanning, status, settings, showBoxes, onToggleBoxes, verbs, onIdentify, onCull, cell, onCell, onOpenViewer, onLibrary, onEdit, onAcceptAll, onSkipIdentify, onSkipAlbumIdentify, onWrite, onJobsChanged, onWatchIdentify, onWatchScan, lightroomDev, openShootSettings = 0, onViewChange, onInspector, inspectorOpen = false, onHelp }: Props) {
  const [known, setKnown] = useState<KnownVehicle[]>([]);
  const [confirmReset, setConfirmReset] = useState<'reset_ratings' | 'reset_identifications' | 'reset_detections' | 'reset_album' | 'rescan' | null>(null);
  const [shootSettingsOpen, setShootSettingsOpen] = useState(false);
  // Open shoot settings when triggered from a disabled flowchart node shortcut.
  useEffect(() => { if (openShootSettings) setShootSettingsOpen(true); }, [openShootSettings]);
  const [statsOpen, setStatsOpen] = useState(false);
  const [exportOpen, setExportOpen] = useState(false);
  const [lightroomOpen, setLightroomOpen] = useState(false);
  const [autoAdvance, setAutoAdvance] = useLocalFlag('conrod.autoAdvance', true);
  const [crossStacks, setCrossStacks] = useLocalFlag('conrod.crossStacks', true);
  const [cols, setCols] = useState(4);
  /** The toolbar and decide strip above the grid: the grid scrolls under them, so "into view" starts below them. */
  const chromeTop = useRef<HTMLDivElement>(null);
  const [gridChrome, setGridChrome] = useState(96);
  useLayoutEffect(() => {
    const el = chromeTop.current;
    if (!el) return;
    const measure = () => setGridChrome(Math.ceil(el.getBoundingClientRect().height));
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    measure();
    return () => observer.disconnect();
  }, []);
  /** Frames this burst of presses has already decided, so a repeat never moves back onto one of them. */
  const settled = useRef(new Set<number>());
  const run = useRun();
  const toast = useToast();
  useEffect(() => { void engine.known().then(setKnown); }, [jobId]);
  // Dev start only: the export sheet, the import dialog and the stats modal each need to be open in
  // a headless screenshot, and there is no URL the browser can click its way to on its own.
  useEffect(() => {
    if (!lightroomDev) return;
    if (lightroomDev === 'stats') { setStatsOpen(true); return; }
    if (lightroomDev === 'import' || lightroomDev === 'imported') { setLightroomOpen(true); return; }
    setExportOpen(true);
  }, [lightroomDev]);
  // A stage rerun runs in the background. When its operation key leaves the status
  // list, the finished task carries the counts: toast them and reload the album.
  const lastRerun = useRef<string | null>(null);
  useEffect(() => {
    const key = jobId == null ? undefined : status.operations.find((k) => k.startsWith('Rerunning ') && k.endsWith(`:${jobId}`));
    if (key) { lastRerun.current = key; return; }
    const finished = lastRerun.current;
    if (!finished || jobId == null) return;
    lastRerun.current = null;
    const stage = finished.slice('Rerunning '.length, finished.lastIndexOf(':'));
    const task = status.tasks.find((t) => t.label.startsWith(`Rerunning ${stage}`) && t.label.includes(`album ${jobId}`));
    if (task?.state === 'done') toast(rerunDoneText(stage, task.detail), { tone: 'ok' });
    else if (task?.state === 'failed') toast(engineText(task.error) || `${rerunLabel(stage)} failed.`, { tone: 'error' });
    void rv.refresh();
    void onJobsChanged();
  }, [status.operations, status.tasks, jobId, rv, toast, onJobsChanged]);
  const { filters, patchFilters, frames: allFrames, review, facts, keepers, selected, frame, grouping, expanded } = rv;
  // While the scan runs, Review shows only the frames whose measurement has finished; the rest
  // arrive through the usual 4 s refresh. A file that failed has no frame to review.
  const frames = useMemo(() => {
    const live = scanning ? allFrames.filter((f) => f.status === 'done') : allFrames;
    return live.filter((f) => f.status !== 'error');
  }, [allFrames, scanning]);
  /** Files the scan could not read: shown by name and reason when no frame survived. */
  const failed = useMemo(() => failedFrames(review.frames), [review.frames]);
  const allFailed = allFramesFailed(review.frames);
  // An unreadable file has no decision to make. Drop the stale selection so the
  // breadcrumb and the decide bar do not offer actions on a file that failed.
  useEffect(() => {
    if (selected == null) return;
    // A partly failed album can still select an unreadable frame: it has no
    // card and no decision to make, so drop it instead of letting the decide
    // strip act on a hidden file.
    const selectedFrame = allFrames.find((f) => f.id === selected);
    if (allFailed || selectedFrame?.status === 'error') rv.setSelected(null);
  }, [allFailed, allFrames, selected, rv.setSelected]);
  /** Clicking or pressing a key while the album is still loading must not act on a stale card or a guessed frame. */
  const canAct = () => canUseGrid({ loading: rv.loading, frames });
  // A decision moves the view; the frame it lands on gets one short pulse, and the decision itself gets a plain word.
  const [flashId, setFlashId] = useState<number | null>(null);
  /** Multi-select: which frames the bulk bar acts on, and the last plain pick a Shift range starts from. */
  const [picked, setPicked] = useState<Set<number>>(() => new Set());
  const [picking, setPicking] = useState(false);
  const pickAnchor = useRef<number | null>(null);
  const flashTimer = useRef<number | undefined>(undefined);
  useEffect(() => () => { if (flashTimer.current) window.clearTimeout(flashTimer.current); }, []);
  const flash = (id: number | null) => {
    if (id == null) return;
    setFlashId(id);
    if (flashTimer.current) window.clearTimeout(flashTimer.current);
    flashTimer.current = window.setTimeout(() => setFlashId(null), 240);
  };
  // The undo history holds 500 decisions; say once when the oldest starts dropping, never silently.
  const undoWarned = useRef(false);
  useEffect(() => {
    if (!rv.undoLimitHit || undoWarned.current) return;
    undoWarned.current = true;
    toast(t('Undo limit reached. The oldest decisions can no longer be undone.'));
  }, [rv.undoLimitHit, toast]);
  const nameOf = (id: number | null) => {
    const f = id == null ? null : rv.review.frames.find((x) => x.id === id);
    return f ? filename(f.path) : 'photo';
  };
  /** The one path for a decision from a key, the inspector or a card: mark it, and say what happened. */
  const decide = (values: MarkValues, id: number | null = frame?.id ?? null) => {
    if (!canAct() || id == null) return;
    const wasCulled = Boolean(rv.facts.get(id)?.cull);
    void rv.mark(values, id);
    if (values.picked === true) toast(t('Kept · {photo}', { photo: nameOf(id) }), { ms: 1400 });
    else if (values.rejected === true) toast(t('Rejected · {photo}', { photo: nameOf(id) }), { ms: 1400 });
    else if (values.rejected === false && wasCulled) toast(t('Restored · {photo}', { photo: nameOf(id) }), { ms: 1400 });
  };
  // Multi-select lives with the visible frames: an album, filter, order or grouping change clears it,
  // and a frame the filter hides quietly leaves the selection.
  const pickScope = `${jobId}|${filters.search}|${filters.minStars}|${filters.view}|${filters.sort}|${filters.facet ?? ''}|${filters.label ?? ''}|${grouping}`;
  useEffect(() => {
    setPicked(clearSelection());
    setPicking(false);
    pickAnchor.current = null;
  }, [pickScope]);
  useEffect(() => {
    setPicked((prev) => pruneSelection(prev, frames.map((f) => f.id)));
  }, [frames]);
  const pickedIds = () => frames.filter((f) => picked.has(f.id)).map((f) => f.id);
  /** Card click while selecting, or a Cmd/Ctrl/Shift click anywhere: toggle, or extend from the last plain pick. */
  const togglePicked = (id: number, mods?: { shift?: boolean; meta?: boolean; ctrl?: boolean }) => {
    if (!canAct()) return;
    setPicking(true);
    if (mods?.shift) {
      setPicked((prev) => addRange(prev, frames.map((f) => f.id), pickAnchor.current ?? id, id));
      if (pickAnchor.current == null) pickAnchor.current = id;
      return;
    }
    setPicked((prev) => toggleId(prev, id));
    if (!(mods?.meta || mods?.ctrl)) pickAnchor.current = id;
  };
  const selectEveryFrame = () => {
    if (view !== 'grid' || stacked) return;
    setPicked(selectAll(frames.map((f) => f.id)));
    setPicking(true);
  };
  const clearPicked = () => { setPicked(clearSelection()); pickAnchor.current = null; };
  /** Selection needs one tile per photo; say why a stacked grid cannot start it. */
  const toggleSelectionMode = () => {
    if (view !== 'grid') return;
    if (stacked) { toast(t('Switch Group to Individual photos to select several photos.')); return; }
    setPicking((v) => !v);
  };
  /** One batch through the selection bar: optimistic, parallel, and one undo step for the lot. */
  const bulkApply = (values: MarkValues) => {
    if (!canAct()) return;
    const ids = pickedIds();
    if (!ids.length) return;
    void rv.markBatch(bulkChanges(ids, values)).then((failed) => {
      if (failed.length) {
        toast(tn('1 photo could not be marked and was put back', '{n} photos could not be marked and were put back', failed.length, { n: failed.length }), { tone: 'error' });
        return;
      }
      toast(tn('1 photo updated', '{n} photos updated', ids.length, { n: ids.length }), { ms: 1400 });
    });
  };
  const currentExcluded = frame ? frameExcluded(frame, facts.get(frame.id)?.dets ?? []) : false;
  const currentJob = jobs.find((j) => j.id === jobId);
  const currentProfile = String(currentJob?.scan_profile || settings.scan_profile || 'motorsport');
  // Vehicle-only controls (by-vehicle grouping, "needs a look" for unread numbers and plates) go away for shoots with no vehicles to read.
  const albumOverrides = overridesOf(albumSetting(currentJob, 'overrides', settings));
  const userDefaults = overridesOf(albumSetting(currentJob, 'user_defaults', settings));
  const policy = usePresetPolicy(currentProfile, albumOverrides, userDefaults);
  // Derive subject wording for this album from its resolved shoot policy rather
  // than hardcoding a single shoot type.
  const subject = subjectWords(policy);
  const vehicleBrowse = facetsFor(currentProfile, { ...userDefaults, ...albumOverrides }).some((k) => k === 'number' || k === 'plate' || k === 'make');
  const groupingNow = grouping === 'vehicles' && !vehicleBrowse ? 'bursts' : grouping;
  const identifyTask = jobId == null ? undefined : status.tasks.find((task) => (task.state === 'running' || task.state === 'paused') && /^Identifying\b/.test(task.label) && task.label.includes(`album ${jobId}`));
  const identifying = Boolean(identifyTask || (jobId != null && status.operations.some((key) => key === `Identifying:${jobId}`)));
  const scanTask = scanning ? status.tasks.find((task) => (task.state === 'running' || task.state === 'paused') && /^Scanning\b/.test(task.label)) : undefined;

  // The one filtered model: every stack below is built from `frames`, the list the toolbar already narrowed.
  const ranks = useMemo(() => burstRankMap(review.frames, keepers), [review.frames, keepers]);
  // Whole-album, like `keepers`: a filter must not change which frame a burst suggests.
  const suggestions = useMemo(() => suggestionSizes(review.frames, facts), [review.frames, facts]);
  // Frames alone in their burst: the flat grid draws them as plain frames, with no keeper mark or burst rank.
  const singletons = useMemo(() => singletonIds(review.frames), [review.frames]);
  // Bursts the engine refused to keep anything from: the grid says "No keeper".
  const softBursts = useMemo(() => softBurstMapOf(review.frames, facts), [review.frames, facts]);
  // Whole-album burst stacks for the progress readout, so narrowing the view does not change the denominator.
  const albumBursts = useMemo(() => buildStacks(review.frames.filter((f) => f.status === 'done'), { facts, keepers, all: review.frames }), [review.frames, facts, keepers]);
  const progress = useMemo(() => reviewedStacks(albumBursts, (f) => decisionOf(f, facts.get(f.id)) === 'undecided'), [albumBursts, facts]);
  const acceptSuggestion = (id: number) => { if (canAct()) void rv.mark({ picked: true }, id); };
  // The frames the Show counts partition: everything the other filters keep. Keepers, Undecided and
  // Rejected then split that list three ways, so the three numbers always add up to All photos.
  // A wholly unreadable album has no readable frames to count; the failure panel lists the files.
  const countFrames = useMemo(() => (allFailed ? [] : frames), [allFailed, frames]);
  const showFrames = useMemo(() => visibleFrames(countFrames, facts, { ...filters, view: 'all' }, keepers, rv.pickLabel), [countFrames, facts, filters, keepers, rv.pickLabel]);
  const counts = useMemo(() => {
    const parts = decisionCounts(showFrames, keepers, facts);
    return {
      show: {
        all: showFrames.length,
        keepers: parts.keepers,
        undecided: parts.undecided,
        rejected: parts.rejected,
        // Top 3 and Needs a look cut across the buckets; they are filters, not buckets.
        top3: visibleFrames(countFrames, facts, { ...filters, view: 'top3' }, keepers, rv.pickLabel).length,
        needsLook: visibleFrames(countFrames, facts, { ...filters, view: 'needsLook' }, keepers, rv.pickLabel).length,
      },
      stars: countOptions(STAR_STEPS, (minStars) => visibleFrames(countFrames, facts, { ...filters, minStars }, keepers, rv.pickLabel).length),
      // Colour counts follow the other filters, but not the colour filter itself, so every chip shows what choosing it would give.
      labels: labelCountsOf(visibleFrames(countFrames, facts, { ...filters, label: null }, keepers, rv.pickLabel), keepers, rv.pickLabel),
    };
  }, [showFrames, countFrames, facts, filters, keepers, rv.pickLabel]);
  const burstStacks = useMemo(() => {
    const stacks = buildStacks(frames.filter((f) => f.status === 'done'), { facts, keepers, all: review.frames }).map((s) => describe(s, facts, ranks));
    // "Taste": highest inside each burst first, bursts by the taste of their lead.
    return filters.sort === 'taste' ? tasteStacks(stacks) : stacks;
  }, [frames, facts, keepers, review.frames, ranks, filters.sort]);
  const shown = useMemo<StackView[]>(() => {
    if (groupingNow === 'bursts') return burstStacks;
    if (groupingNow === 'dupes') return buildStacks(frames.filter((f) => f.status === 'done'), { facts, keepers, all: review.frames, dupes: true }).map((s) => describe(s, facts, ranks));
    if (groupingNow === 'vehicles') {
      const order = new Map(frames.map((f, i) => [f.id, i]));
      return vehicleGroups(review, new Set(order.keys()), identifying)
        .map((g) => describe(makeStack(`v:${g.key}`, g.frames, { facts, keepers, total: g.total }), facts, ranks, { title: g.title, subtitle: g.subtitle, photoWord: 'photos' }))
        .sort((a, b) => (order.get(a.lead.id) ?? 0) - (order.get(b.lead.id) ?? 0));
    }
    return [];
  }, [groupingNow, burstStacks, frames, facts, keepers, review, ranks, identifying]);
  const stacked = groupingNow !== 'flat';
  // Loupe and compare walk bursts even when the grid is flat; duplicate and vehicle grouping walk their own stacks.
  const navStacks = groupingNow === 'dupes' || groupingNow === 'vehicles' ? shown : burstStacks;
  const stackOf = useMemo(() => byFrame(navStacks), [navStacks]);
  const shownOf = useMemo(() => byFrame(shown), [shown]);
  // A one-frame stack is drawn as a plain frame: it has no strip to open, whatever `expanded` still says.
  const expandedStack = expanded != null ? shownOf.get(expanded) ?? null : null;
  const expandedKey = expandedStack != null && !isSingleton(expandedStack) ? expandedStack.key : null;
  const selectedKey = selected != null ? shownOf.get(selected)?.key ?? null : null;

  // Active review layout (grid, loupe viewer, or compare); switched via G/E/C hotkeys through `verbs`.
  const [view, setView] = useState<ReviewView>('grid');
  useEffect(() => {
    onViewChange?.(view);
    // Keyboard focus goes to the centre on a mode change, so Space and Enter never press a panel button left behind.
    const held = document.activeElement as HTMLElement | null;
    if (held?.closest?.('.sidebar, .inspector')) held.blur();
  }, [view]); // eslint-disable-line react-hooks/exhaustive-deps -- the shell only needs the new view
  const [idsOpen, setIdsOpen] = useState(false);
  /** The focused pane is remembered by its frame, so a decision that reshuffles the panes keeps the focus on the same photo. */
  const [comparePaneId, setComparePaneId] = useState<number | null>(null);
  const [comparePanes, setComparePanes] = useState(() => { try { return parsePanes(localStorage.getItem('conrod.comparePanes')); } catch { return DEFAULT_PANES; } });
  const pickPanes = (n: number) => { setComparePanes(n); try { localStorage.setItem('conrod.comparePanes', String(n)); } catch { /* not persisted */ } };
  const [compareRightId, setCompareRightId] = useState<number | null>(null);
  const compareRight = useMemo(() => {
    if (!frame) return null;
    if (compareRightId != null) return frames.find((f) => f.id === compareRightId) ?? null;
    // Default right pane: the burst's keeper if this frame isn't it, else the next frame of the burst.
    const stack = stackOf.get(frame.id);
    if (!stack) return null;
    const keeper = stack.keepers.find((f) => f.id !== frame.id);
    if (keeper) return keeper;
    const index = stack.frames.findIndex((f) => f.id === frame.id);
    return stack.frames[index + 1] ?? stack.frames[index - 1] ?? null;
  }, [frame, compareRightId, frames, stackOf]);
  useEffect(() => { setCompareRightId(null); setComparePaneId(null); }, [frame?.id]);
  /** In compare, the focused pane is the current photo: moving the right frame brings the focus (and the strip) with it. */
  const moveCompare = (id: number | null) => { if (id == null) return; setCompareRightId(id); setComparePaneId(id); };
  // Pane 0 is the selected frame and pane 1 the right frame; a four-up adds the next frames of the burst.
  const paneFrames = useMemo(() => {
    const byId = new Map(frames.map((f) => [f.id, f]));
    const ids = paneIds({ stackIds: (frame ? stackOf.get(frame.id)?.frames : undefined)?.map((f) => f.id) ?? [], leftId: frame?.id, rightId: compareRight?.id ?? null, count: comparePanes });
    return ids.map((id) => (id == null ? null : byId.get(id) ?? null));
  }, [frame, compareRight, comparePanes, frames, stackOf]);
  const focusPane = clampFocus(Math.max(0, paneFrames.findIndex((f) => f != null && f.id === comparePaneId)), paneFrames.length);
  const activeCompareFrame = paneFrames[focusPane] ?? frame;
  /** Compare moves its right frame with the arrow keys only when there is a pair to compare. */
  const compareTwo = view === 'compare' && comparePanes > 1;
  // The inspector follows the frame being worked on: the selected frame, or the focused pane in compare.
  const inspFrame = view === 'compare' ? activeCompareFrame ?? frame : frame;
  const [detSelected, setDetSelected] = useState<number | null>(null);
  const [detHovered, setDetHovered] = useState<number | null>(null);
  const [detFilter, setDetFilter] = useState<CategoryFilter>('all');
  useEffect(() => { setDetSelected(null); setDetHovered(null); }, [inspFrame?.id]);
  const detection = { selectedId: detSelected, hoveredId: detHovered, categoryFilter: detFilter, onSelect: setDetSelected, onHover: setDetHovered, onFilterChange: setDetFilter };

  const openViewer = () => { if (!canAct()) return; setView('loupe'); onOpenViewer(); };
  /** Show a stack's strip, except on a one-frame stack: that is just a frame, and gets no strip. */
  const expandOnto = (id: number | null) => {
    if (!canAct()) return;
    const target = id == null ? null : shownOf.get(id) ?? stackOf.get(id) ?? null;
    rv.setExpanded(target != null && !isSingleton(target) ? id : null);
  };
  /** Move the selection; an open strip follows into a real stack, never onto a one-frame stack. */
  const goTo = (id: number | null, keepStrip = expanded != null) => {
    if (!canAct() || id == null) return;
    rv.setSelected(id);
    if (keepStrip) expandOnto(id);
  };
  /** Select a card: the overlay blocks the pointer, this guard also stops a click that slips through. */
  const selectFrame = (id: number | null) => { if (canAct()) rv.setSelected(id); };
  const undecided = (f: Frame) => decisionOf(f, facts.get(f.id)) === 'undecided';
  const stackUndecided = (s: Stack<Frame>) => !s.frames.some((f) => f.picked) && s.frames.some(undecided);
  const jumpStack = (delta: number) => {
    const base = compareTwo ? compareRight ?? frame : frame;
    const next = stepStack(navStacks, base?.id ?? null, delta);
    if (compareTwo) { if (next != null) moveCompare(next); } else goTo(next);
  };
  const jumpUndecided = () => {
    const base = compareTwo ? compareRight ?? frame : frame;
    if (!stacked && view === 'grid') { goTo(nextUndecided(frames, base?.id ?? null, undecided)); return; }
    const leads = navStacks.map((s) => s.lead);
    const current = base ? stackOf.get(base.id)?.lead.id ?? null : null;
    const byLead = new Map(navStacks.map((s) => [s.lead.id, s]));
    const next = nextUndecided(leads, current, (f) => stackUndecided(byLead.get(f.id)!));
    if (compareTwo) { if (next != null) moveCompare(next); } else goTo(next);
  };
  /** After P or X: X moves to the next undecided frame of the burst (then the next burst), P to the next burst. */
  const advanceFrom = (id: number, values: MarkValues): number | null => {
    if (!stacked && view === 'grid') return stepFlat(frames, id, 1);
    const stack = stackOf.get(id);
    if (!stack) return null;
    if (values.rejected) {
      const within = nextUndecided(stack.frames, id, (f) => f.id !== id && !settled.current.has(f.id) && undecided(f), { wrap: false });
      if (within != null) return within;
    }
    const next = stepStack(navStacks, id, 1);
    return next === id ? null : next;
  };
  /** The whole group behind a frame for a bulk decision; the filter may hide frames, but B should settle the burst. */
  const stackFramesOf = (f: Frame): Frame[] => {
    if (groupingNow === 'dupes') return review.frames.filter((x) => groupKeyOf(x, true) === groupKeyOf(f, true));
    if (groupingNow === 'vehicles') return stackOf.get(f.id)?.frames ?? [f];
    return review.frames.filter((x) => groupKeyOf(x) === groupKeyOf(f));
  };
  /**
   * One-key stack decision: `keep` keeps the focused frame and culls the rest, `cull` culls all. One markMany call
   * means one undo step, and no auto-advance: the view moves to the next stack that still has undecided frames.
   */
  const stackAction = (mode: 'keep' | 'cull', stack?: StackView) => {
    if (!canAct()) return;
    const here = rv.selectedNow();
    const target = stack
      ? stack.frames.find((f) => f.id === here) ?? stack.lead
      : view === 'compare' ? activeCompareFrame : rv.frameNow();
    if (!target) return;
    const members = stack ? stack.frames : stackFramesOf(target);
    const changes = stackDecision(members, mode === 'keep' ? target.id : 'cull');
    void rv.markMany(changes);
    if (!stacked) return;
    const settled = new Set(changes.map((c) => c.id));
    const currentLead = (stack?.lead ?? stackOf.get(target.id)?.lead)?.id ?? null;
    const byLead = new Map(navStacks.map((s) => [s.lead.id, s]));
    const holdsUndecided = (lead: Frame) => {
      const s = byLead.get(lead.id);
      return s ? s.frames.some((f) => !settled.has(f.id) && undecided(f)) : false;
    };
    let next = nextUndecided(navStacks.map((s) => s.lead), currentLead, holdsUndecided);
    if (next === currentLead) next = null;
    if (next != null) goTo(next, true);
  };

  verbs.current = {
    view,
    setView: (next) => { if (canAct() || next === 'grid') setView(next); },
    stepFrame: (delta, repeat = false) => {
      if (!canAct()) return;
      if (compareTwo) { const next = stepWithinStack(navStacks, (compareRight ?? frame)?.id ?? null, delta); if (next != null) moveCompare(next); return; }
      if (view === 'grid' && !stacked) { goTo(stepFlat(frames, selected, delta)); return; }
      const list = view === 'grid' ? shown : navStacks;
      const byFrame = view === 'grid' ? shownOf : stackOf;
      const stack = selected != null ? byFrame.get(selected) ?? null : null;
      if (!stack) {
        const next = stepWithinStack(list, selected, delta) ?? stepStack(list, selected, delta);
        goTo(next);
        return;
      }
      const direction = delta > 0 ? 'forward' : 'back';
      // A collapsed card is the stack's cover: → enters the stack on its first frame, as shot.
      if (view === 'grid' && expandedKey !== stack.key && delta > 0 && selected === stack.lead.id && stack.frames.length > 1) {
        rv.setSelected(stack.frames[0].id);
        rv.setExpanded(stack.frames[0].id);
        return;
      }
      // First/Last in the loupe send ±Infinity: those stay inside the stack.
      const bounded = delta === 1 || delta === -1;
      // In the grid, ← on the first frame of an open strip closes it onto the cover first; the next ←
      // crosses into the previous stack, like the loupe. A held key repeats within its stack, but one
      // keydown can cross at most one edge.
      const atCover = view === 'grid' && expandedKey !== stack.key;
      const edge = crossStacks && !repeat && (view !== 'grid' || direction === 'forward' || atCover);
      const step = bounded ? stepInStack(list, list.indexOf(stack), selected, direction, { crossStacks: edge }) : null;
      if (step == null) {
        const next = bounded ? null : stepWithinStack(list, selected, delta);
        if (next != null) {
          goTo(next);
        } else if (bounded && view === 'grid' && direction === 'back' && expandedKey === stack.key && selected === stack.frames[0]?.id) {
          // Back from the first frame closes the strip onto the cover.
          rv.setSelected(stack.lead.id);
          rv.setExpanded(null);
        }
        return;
      }
      if ('id' in step) {
        rv.setSelected(step.id);
        if (view === 'grid' ? expanded != null || stack.frames.length > 1 : expanded != null) rv.setExpanded(step.id);
        return;
      }
      const id = edgeFrameId(list[step.stackIndex], direction);
      // Landing on the next stack shows its strip, but a one-frame stack has none: it is just a frame.
      goTo(id, true);
    },
    stepBurst: (delta) => {
      if (!canAct()) return;
      if (compareTwo) { const next = stepStack(navStacks, (compareRight ?? frame)?.id ?? null, delta); if (next != null) moveCompare(next); return; }
      if (view === 'grid' && !stacked) { goTo(stepRow(frames, selected, delta, cols)); return; }
      goTo(stepStack(view === 'grid' ? shown : navStacks, selected, delta));
    },
    nextBurst: (delta) => { if (canAct()) jumpStack(delta); },
    nextUndecided: () => { if (canAct()) jumpUndecided(); },
    enter: () => {
      if (!canAct() || view !== 'grid' || !frame) return;
      const stack = shownOf.get(frame.id);
      if (stacked && stack && stack.frames.length > 1 && expandedKey !== stack.key) rv.setExpanded(frame.id);
      else openViewer();
    },
    escape: () => {
      if (picked.size || picking) { clearPicked(); setPicking(false); return; }
      if (view !== 'grid') setView('grid');
      else rv.setExpanded(null);
    },
    mark: (values) => {
      if (!canAct()) return;
      // Read the selection and the frame now: keys can arrive faster than React renders during a cull.
      const target = view === 'compare' ? activeCompareFrame : rv.frameNow();
      if (!target) return;
      settled.current.add(target.id);
      const next = autoAdvance && !compareTwo && (values.picked === true || values.rejected === true) ? advanceFrom(target.id, values) : null;
      decide(values, target.id);
      if (next != null) flash(next);
      goTo(next);
    },
    rejected: () => Boolean(activeCompareFrame && facts.get(activeCompareFrame.id)?.cull),
    picked: () => Boolean(activeCompareFrame?.picked),
    stackAction,
    toggleSelection: toggleSelectionMode,
    selectAll: selectEveryFrame,
    undo: () => {
      if (!canAct()) return;
      const id = rv.undo();
      if (id != null) { toast(t('Undone · {photo}', { photo: nameOf(id) }), { ms: 1400 }); goTo(id); flash(id); }
    },
    redo: () => {
      if (!canAct()) return;
      const id = rv.redo();
      if (id != null) { toast(t('Redone · {photo}', { photo: nameOf(id) }), { ms: 1400 }); goTo(id); flash(id); }
    },
  };
  const viewerStack = frame ? stackOf.get(frame.id) ?? null : null;
  const viewerPosition = (() => {
    if (!frame) return '';
    if (!viewerStack) return `${(frames.findIndex((f) => f.id === frame.id) + 1).toLocaleString()} / ${frames.length.toLocaleString()}`;
    const i = viewerStack.frames.findIndex((f) => f.id === frame.id);
    return t('Frame {index} of {frames} · burst {burst} of {bursts}', { index: i + 1, frames: viewerStack.frames.length, burst: (navStacks.indexOf(viewerStack) + 1).toLocaleString(), bursts: navStacks.length.toLocaleString() });
  })();
  const toggleStack = (stack: StackView) => {
    if (!canAct()) return;
    const here = selected != null && stack.frames.some((f) => f.id === selected);
    const target = here ? selected! : stack.lead.id;
    rv.setSelected(target);
    // A one-frame stack is a frame: a click opens it in the loupe, exactly like a frame inside an open strip.
    if (isSingleton(stack)) { rv.setExpanded(null); openViewer(); return; }
    rv.setExpanded(expandedKey === stack.key ? null : target);
  };

  if (jobId == null) {
    return (
      <div className="screen">
        <Empty icon="folder" title={t("No album open")}>
          <p>{t("Open one from the Library to review it here.")}</p>
          <button className="primary" onClick={onLibrary}>{t("Open library")}</button>
        </Empty>
      </div>
    );
  }
  const filtered = filters.search !== '' || filters.facet !== null || filters.view !== 'all' || filters.minStars > 0 || filters.label !== null;
  const emptyState = (
    <Empty icon="images" title={t(filtered && frames.length > 0 ? tx('Nothing matches these filters') : rv.loading ? tx('Loading this album…') : scanning ? tx('Waiting for the first frames…') : tx('No photos yet'))}>
      {filtered && <button className="ghost" onClick={() => patchFilters({ ...defaultFilters })}>{t("Clear filters")}</button>}
    </Empty>
  );
  /** Every file failed: say so by name, with each reason, instead of an empty filter. */
  const failedState = (
    <Empty className="empty-failed" icon="alert" title={t('No photos could be read')}>
      <div className="failed-body">
        <p>{t('{count} files could not be read', { count: failed.length.toLocaleString() })}</p>
        <ul className="failed-list">
          {failed.map((f) => (
            <li key={f.id}>
              <span className="failed-file" title={f.path}>{filename(f.path)}</span>
              <span className="failed-why">{engineText(f.error ?? '') || t('could not be read')}</span>
            </li>
          ))}
        </ul>
      </div>
      <button className="ghost" onClick={onLibrary}>{t('Open library')}</button>
    </Empty>
  );
  const excluded = review.frames.filter((f) => facts.get(f.id)?.cull).length;
  const pending = review.frames.filter((f) => f.status !== 'error' && !facts.get(f.id)?.cull && f.status !== 'done').length;
  // What each identify scope could still read. The keeper count follows the album's effective keepers (`rv.keepers`:
  // a manual pick when a burst has one, else the engine's suggestion), so it never re-derives the suggestion from
  // `burst_pick`; everything counts every unreviewed subject, culled frames included.
  const keeperEligible = keeperCount(review.frames, facts, keepers);
  const everythingEligible = everythingCount(review.frames, facts);
  const identifyScope = identifyScopeOf(albumSetting(currentJob, 'identify_scope', settings));
  const scopeEligible = identifyScope === 'everything' ? everythingEligible : keeperEligible;
  const busy = scanning || status.operations.some((key) => key.endsWith(`:${jobId}`));
  // Stage reruns: one at a time across the library, and never beside a scan or any
  // other background operation on this album. `running` is the stage on this album.
  const running = runningRerun(status.operations, jobId);
  const rerunBusy = busy || anyRerunRunning(status.operations);
  const doRerun = (stage: RerunStage) => {
    if (jobId == null || rerunBusy) return;
    void run(async () => {
      const out = await engine.rerunStage(jobId, stage);
      if (out?.operation) toast(rerunStartedText(stage));
      else { await rv.refresh(); toast(rerunDoneText(stage, null), { tone: 'ok' }); }
    });
  };
  const currentParent = profileParent(currentProfile);
  const kind = currentParent === 'portrait' ? 'portrait'
    : currentParent === 'motorsport' && !isOn(policy, 'vehicles') ? 'mixed'
    : currentParent === 'motorsport' ? (currentJob?.include_people || isOn(policy, 'faces') ? 'motorsport+people' : 'motorsport')
    : 'mixed';
  const albumSettings: Settings = {
    ...settings,
    // Per-album identify-step switches (OCR, decision, vision).
    identify_ocr: albumSetting(currentJob, 'identify_ocr', settings) as boolean | undefined ?? true,
    identify_decision: albumSetting(currentJob, 'identify_decision', settings) as boolean | undefined ?? true,
    use_decider: albumSetting(currentJob, 'use_decider', settings) as boolean | undefined ?? Boolean(settings.use_decider),
    read_numbers: albumSetting(currentJob, 'read_numbers', settings) as boolean | undefined ?? true,
    read_plates: albumSetting(currentJob, 'read_plates', settings) as boolean | undefined ?? true,
    read_action: albumSetting(currentJob, 'read_action', settings) as boolean | undefined ?? true,
    group_vehicles: albumSetting(currentJob, 'group_vehicles', settings) as boolean | undefined ?? true,
    grouping_stacks: albumSetting(currentJob, 'grouping_stacks', settings) as boolean | undefined ?? true,
    grouping_sensitivity: String(albumSetting(currentJob, 'grouping_sensitivity', settings) ?? 'normal'),
    grouping_pause: Number(albumSetting(currentJob, 'grouping_pause', settings) ?? 0.8),
    grouping_keep_pans: albumSetting(currentJob, 'grouping_keep_pans', settings) as boolean | undefined ?? true,
    grouping_focus_anchor: albumSetting(currentJob, 'grouping_focus_anchor', settings) as boolean | undefined ?? true,
    identify_scope: identifyScopeOf(albumSetting(currentJob, 'identify_scope', settings)),
    moments_threshold: thresholdOf(albumSetting(currentJob, 'moments_threshold', settings)),
    use_vlm: albumVisionOn(currentJob, settings),
  };
  /** Album-scoped changes go to this album only; the global defaults are edited in Settings. */
  const saveAlbum = async (patch: Record<string, unknown>) => {
    await engine.updateJobSettings(jobId, patch);
    await onJobsChanged();
    await rv.refresh();
  };
  const workflow = workflowModeOf(albumSetting(currentJob, 'workflow_mode', settings));
  // The stepper reads the album's own data, not `job.status`: a long-finished album can still say "scanning".
  const scanned = Boolean(currentJob && currentJob.total > 0 && currentJob.done >= currentJob.total) && !scanning;
  // `read_at` marks what Identify actually read; `reviewed` is only acceptance, so an accepted album stays identified.
  const hasRead = hasReadings(review.frames, facts);
  const identified = scopeEligible === 0 && review.detections.length > 0;
  const identifyStale = Boolean(albumSetting(currentJob, 'native_identify_stale', settings));
  const steps = pipelineSteps(workflow, { scanned, identified, identifying, scanning });
  // "Run again" offers each stage the album has actually run: detect/rate/pick need
  // a finished scan, identify needs the identify half of the workflow, moments needs
  // the moment lane on. A stage that never ran here is not offered.
  const rerunAvailable: Record<RerunStage, boolean> = {
    detect: scanned,
    rate: scanned,
    identify: workflowIncludesIdentify(workflow) && review.detections.length > 0,
    moments: isOn(policy, 'moments_detect'),
    pick: scanned,
  };
  const rerunStageItems: MenuItem[] = RERUN_STAGES.filter((stage) => rerunAvailable[stage]).map((stage) => ({
    id: `rerun_${stage}`,
    label: rerunLabel(stage, { vehicles: vehicleBrowse }),
    hint: rerunHint(stage),
    disabled: rerunBusy,
    onClick: () => doRerun(stage),
  }));
  const rerunItems: MenuItem[] = [
    ...rerunStageItems,
    ...(rerunStageItems.length > 0 ? [{ type: 'divider' as const }] : []),
    {
      id: 'group',
      label: t('Regroup {subjects}', { subjects: subject.many }),
      hint: t('Group the same {subjects} across bursts', { subjects: subject.many }),
      disabled: rerunBusy,
      onClick: () => {
        void run(async () => {
          await call('group', { jobId });
          await rv.refresh();
          toast(t('{subjects} re-grouped.', { subjects: t(subject.title) }));
        });
      },
    },
    {
      id: 'rescore',
      label: tx('Re-rate sharpness'),
      hint: tx('Re-measure every subject at the album\u2019s blur strictness; keeps boxes, readings and your edits'),
      disabled: rerunBusy,
      onClick: () => {
        void run(async () => {
          await call('rescore', { jobId });
          await rv.refresh();
          toast(t("Re-rating sharpness. Progress in Activity."));
        });
      },
    },
    {
      id: 'rescan',
      label: tx('Rescan from pixels…'),
      hint: tx('Re-read every photo and re-measure sharpness; keeps your edits'),
      disabled: rerunBusy,
      onClick: () => setConfirmReset('rescan'),
    },
  ];
  const pickWorkflow = (value: string) => {
    void run(async () => {
      await saveAlbum({ workflow_mode: workflowModeOf(value) });
      toast(t('Workflow: {mode}.', { mode: t(workflowLabel(value)) }));
    });
  };
  // One label per scope for the split button and its menu, so the two cannot disagree. The workflow only decides
  // whether identification exists at all; the album's scope decides what it reads.
  const identifyLabels = {
    keepers: identifyActionLabel('keepers', keeperEligible),
    everything: identifyActionLabel('everything', everythingEligible),
  };
  const identifyTitle = identifyScope === 'everything'
    ? t('Read {fields} on every subject, culled frames included', { fields: t(subject.fields.readData) })
    : t('Read {fields} on the keeper you picked, or the suggested one', { fields: t(subject.fields.readData) });

  const primaryStep = !busy && pending > 0 && workflowIncludesCull(workflow)
    ? {
        label: t('Suggest culls ({count})', { count: pending.toLocaleString() }),
        onClick: onCull,
        title: t('Check sharpness and suggest keepers for the photos not yet decided'),
      }
    : identifying
    ? {
        label: t('Identifying…'),
        disabled: true,
        onClick: () => {},
        title: t('Identification is currently running'),
      }
    : !busy && scopeEligible > 0 && workflowIncludesIdentify(workflow)
    ? {
        label: t('Identify {count}', { count: scopeEligible.toLocaleString() }),
        onClick: () => onIdentify(identifyScope, true),
        title: hasRead
          ? tn('{n} subject found since this album was identified; read only those', '{n} subjects found since this album was identified; read only those', scopeEligible, { n: scopeEligible.toLocaleString() })
          : identifyTitle,
      }
    : !identifying && workflowIncludesIdentify(workflow) && review.detections.some((d) => !d.reviewed)
    ? {
        label: t('Accept all'),
        onClick: onAcceptAll,
        title: t('Accept everything Conrod found and read'),
      }
    : {
        label: t('Export'),
        onClick: () => setExportOpen(true),
        title: t('Write stars, labels and {subject} details to XMP sidecars', { subject: t(subject.one) }),
      };

  const actionItems: MenuItem[] = [
    ...(workflowIncludesCull(workflow) ? [{
      id: 'cull',
      label: tx('Suggest culls'),
      hint: tx('Check sharpness and keepers again for the photos not yet decided'),
      badge: pending > 0 ? pending : undefined,
      disabled: busy || pending === 0,
      onClick: onCull,
    }] : []),
    ...(workflowIncludesIdentify(workflow) ? [
      {
        id: 'identify_keepers',
        label: identifyLabels.keepers,
        hint: t('Read plates, numbers and the {subject} on your keeper, or the suggested one', { subject: subject.one }),
        badge: keeperEligible > 0 ? keeperEligible.toLocaleString() : undefined,
        disabled: busy || identifying || keeperEligible === 0,
        onClick: () => onIdentify('keepers', true),
      },
      {
        id: 'identify_everything',
        label: identifyLabels.everything,
        hint: tx('Read every subject, culled frames included; bystanders skipped'),
        badge: everythingEligible > 0 ? everythingEligible.toLocaleString() : undefined,
        disabled: busy || identifying || everythingEligible === 0,
        onClick: () => onIdentify('everything', true),
      },
      {
        id: 'skip_identify',
        label: tx('Skip identify'),
        hint: tx('Accept what is on disk as it stands and go to Review; nothing is read'),
        badge: scopeEligible > 0 ? scopeEligible.toLocaleString() : undefined,
        disabled: busy || identifying || !hasRead || scopeEligible === 0,
        onClick: onSkipAlbumIdentify,
      },
      {
        id: 'identified',
        label: tx('Identifications…'),
        hint: tx('See what was read on each photo, and accept it one by one'),
        disabled: !review.detections.some((d) => d.number || d.plate || (d.attributes && d.attributes !== '{}')),
        onClick: () => setIdsOpen(true),
      },
      {
        id: 'accept_all',
        label: tx('Accept all identifications'),
        hint: tx('Accept everything found in this album that you have not checked'),
        disabled: !review.detections.some((d) => !d.reviewed),
        onClick: onAcceptAll,
      },
    ] : []),
    {
      id: 'write',
      label: tx('Export…'),
      hint: tx('Review what leaves Conrod, then write XMP sidecars'),
      onClick: () => setExportOpen(true),
    },
    {
      id: 'dry_run',
      label: tx('Preview what would be written'),
      hint: tx('List what would be written without touching files on disk'),
      onClick: () => onWrite(true),
    },
  ];

  const groupChoices = [
    { id: 'bursts', label: tx('Burst stacks') },
    ...(vehicleBrowse ? [{ id: 'vehicles', label: tx('By vehicle') }] : []),
    { id: 'dupes', label: tx('Duplicates') },
    { id: 'flat', label: tx('Individual photos') },
  ];
  const orderNow = !review.tasteHead && filters.sort === 'taste' ? 'frame' : filters.sort;
  const orderChoices = [
    { id: 'frame', label: tx('Filename order') }, { id: 'best', label: tx('Highest rated first') },
    { id: 'worst', label: tx('Lowest rated first') }, { id: 'pick', label: tx('Keepers first') },
    ...(review.tasteHead ? [{ id: 'taste', label: tx('Your taste') }] : []),
  ];
  const viewItems: MenuItem[] = [
    { type: 'header', label: tx('Group') },
    ...groupChoices.map((o) => ({ type: 'checkbox' as const, radio: true, id: `group_${o.id}`, label: o.label, checked: groupingNow === o.id, onChange: () => rv.setGrouping(o.id as typeof grouping) })),
    { type: 'divider' },
    { type: 'header', label: tx('Order') },
    ...orderChoices.map((o) => ({ type: 'checkbox' as const, radio: true, id: `order_${o.id}`, label: o.label, checked: orderNow === o.id, onChange: () => patchFilters({ sort: o.id as typeof filters.sort }) })),
  ];

  const newToRead = scopeEligible;
  const stepsItems: MenuItem[] = [
    { type: 'note', text: applyLine({ autoApply: settings.auto_apply !== false, status: currentJob?.status, pickLabel: typeof settings.pick_label === 'string' ? settings.pick_label : null }) },
    ...(identifying ? [
      { type: 'divider' as const },
      { id: 'watch_identify', label: tx('Watch identification'), hint: tx('Watch Conrod read this album'), onClick: onWatchIdentify },
    ] : []),
    ...(hasRead && !identifying && (newToRead > 0 || identifyStale) ? [
      { type: 'divider' as const },
      { type: 'header' as const, label: [
        newToRead > 0 ? t('{count} new {subjects} to read', { count: newToRead.toLocaleString(), subjects: newToRead === 1 ? subject.one : subject.many }) : null,
        identifyStale ? 'reader settings changed' : null,
      ].filter(Boolean).join(' · ') },
      ...(newToRead > 0 ? [{ id: 'identify_new', label: tx('Identify new only'), onClick: () => onIdentify(identifyScope, true) }] : []),
      { id: 'skip_new', label: tx('Skip'), hint: tx('Keep what is on disk as it stands'), onClick: onSkipAlbumIdentify },
    ] : []),
    { type: 'divider' },
    { type: 'header', label: tx('Workflow') },
    ...WORKFLOW_OPTIONS.map((option) => ({ type: 'checkbox' as const, radio: true, id: `workflow_${option.id}`, label: option.label, checked: workflow === option.id, onChange: () => pickWorkflow(option.id) })),
    ...(rerunItems.length > 0 ? [{ type: 'divider' as const }, { type: 'header' as const, label: tx('Run one step again') }, ...rerunItems] : []),
  ];

  const manageItems: MenuItem[] = [
    {
      id: 'shoot_settings',
      label: tx('Shoot type and settings…'),
      hint: t('Shoot type: {type}', { type: t(profileLabel(currentProfile)) }),
      onClick: () => setShootSettingsOpen(true),
    },
    { type: 'divider' },
    { type: 'header', label: tx('Culling') },
    {
      type: 'checkbox',
      id: 'toggle_auto_advance',
      label: tx('Auto-advance after P and X'),
      hint: tx('P goes to the next burst, X to the next undecided frame'),
      checked: autoAdvance,
      onChange: (checked) => setAutoAdvance(checked),
    },
    {
      type: 'checkbox',
      id: 'toggle_cross_stacks',
      label: tx('Arrow keys continue into the next stack'),
      hint: tx('→ on a stack\u2019s last frame opens the next stack; ← on its first goes back'),
      checked: crossStacks,
      onChange: (checked) => setCrossStacks(checked),
    },
    { type: 'divider' },
    { type: 'header', label: tx('Album resets') },
    {
      id: 'reset_ratings',
      label: tx('Remove all ratings…'),
      hint: tx("Clears the stars you gave and puts back Conrod's"),
      danger: true,
      onClick: () => setConfirmReset('reset_ratings'),
    },
    {
      id: 'reset_identifications',
      label: tx('Remove all identifications…'),
      hint: tx('Clears plates, numbers, and detected subject names'),
      danger: true,
      onClick: () => setConfirmReset('reset_identifications'),
    },
    {
      id: 'reset_detections',
      label: tx('Reset detections & crops…'),
      hint: tx('Removes the boxes and saved crops'),
      danger: true,
      onClick: () => setConfirmReset('reset_detections'),
    },
    {
      id: 'reset_all',
      label: tx('Reset all…'),
      danger: true,
      hint: tx('Back to the moment this album was created. Deletes every measurement, star, pick and identification here.'),
      onClick: () => setConfirmReset('reset_album'),
    },
    { type: 'divider' },
    {
      id: 'rename',
      label: tx('Rename album…'),
      onClick: () => {
        const currentName = currentJob?.label ?? '';
        const next = window.prompt(t('Rename album to:'), currentName);
        if (next && next.trim() && next.trim() !== currentName) {
          void run(async () => {
            await call('rename_job', { jobId, label: next.trim() });
            await rv.refresh();
            toast(t("Album renamed."));
          });
        }
      },
    },
    {
      id: 'stats',
      label: tx('Album statistics…'),
      hint: tx('Frames, gear, exposure and quality'),
      onClick: () => setStatsOpen(true),
    },
    {
      id: 'lightroom_import',
      label: tx('Import from Lightroom…'),
      hint: tx('Read the flags, stars and colour labels you gave this shoot in Lightroom Classic'),
      onClick: () => setLightroomOpen(true),
    },
  ];

  return (
    <div className="review">
      <div className={`review-under top${view !== 'grid' ? ' away' : ''}`} aria-hidden={view !== 'grid' ? true : undefined} ref={chromeTop}>
      <div className="toolbar">
        <div className="screen-bar-title">
          <h1 title={currentJob?.root}>{currentJob?.label ?? t('Album')}</h1>
          <span className="screen-bar-sub">
            {currentProfile && (
              <button type="button" className="bar-link" title={t('Shoot type: {type}. Click to change it or the detection options.', { type: t(profileLabel(currentProfile)) })} onClick={() => setShootSettingsOpen(true)}>
                {profileLabel(currentProfile)}
              </button>
            )}
            {stacked && workflow !== 'identify' && (
              <span className="reviewed-count" title={t("Bursts where every frame is kept or culled, over the whole album")}>
                {currentProfile ? t(" · ") : ''}{t('Bursts reviewed: {reviewed} of {total}', { reviewed: progress.reviewed.toLocaleString(), total: progress.total.toLocaleString() })}</span>
            )}
            {picked.size > 0 && (
              <span className="selection-count" aria-live="polite" title={t('Frames picked for a bulk edit')}>{t(" · ")}{selectionCountLabel(picked.size)}</span>
            )}
          </span>
        </div>
        <MenuDropdown
          className="steps-pill"
          variant="ghost"
          align="left"
          title={applyLine({ autoApply: settings.auto_apply !== false, status: currentJob?.status, pickLabel: typeof settings.pick_label === 'string' ? settings.pick_label : null })}
          label={(
            <span className="steps-line" aria-label={t("Processing pipeline")}>
              {running ? (
                <span className="steps-seg active"><span className="work-spinner" />{rerunLabel(running, { vehicles: vehicleBrowse })}…</span>
              ) : (
                steps.map((step) => (
                  <span key={step.key} className={`steps-seg${step.done ? ' done' : ''}${step.active ? ' active' : ''}`} title={t(step.label)}>
                    {step.active ? <span className="work-spinner" /> : step.done ? <Icon name="check" size={12} /> : <span className="steps-open" />}
                    <span className="steps-label">{t(step.label)}</span>
                  </span>
                ))
              )}
              {!running && hasRead && !identifying && newToRead > 0 && (
                <span className="steps-seg new" title={t("Found since this album was identified")}>{tn('{n} new {subject} to read', '{n} new {subjects} to read', newToRead, { n: newToRead.toLocaleString(), subject: t(subject.one), subjects: t(subject.many) })}</span>
              )}
            </span>
          )}
          items={stepsItems}
        />
        <div className="spacer" />
        <input id="search" type="search" aria-label={t("Search photos")} placeholder={t("Search")} spellCheck={false}
          value={filters.search} onChange={(e) => patchFilters({ search: e.target.value })} />
        <select className="bar-wide" aria-label={t("Group")} value={groupingNow} onChange={(e) => rv.setGrouping(e.target.value as typeof grouping)}>
          {groupChoices.map((o) => <option key={o.id} value={o.id}>{t(o.label)}</option>)}
        </select>
        <select className="bar-wide" aria-label={t("Order")} value={orderNow} onChange={(e) => patchFilters({ sort: e.target.value as typeof filters.sort })}>
          {orderChoices.map((o) => <option key={o.id} value={o.id}>{t(o.label)}</option>)}
        </select>
        <MenuDropdown className="view-menu bar-narrow" label={t('View')} variant="ghost" title={t("Group and order the photos")} align="right" items={viewItems} />
        <label className="size-slider" title={t("Thumbnail size (+ and -)")}>
          <Icon name="images" size={14} />
          <input type="range" min={0} max={CELL_STEPS.length - 1} step={1} value={cellIndex(cell)} aria-label={t("Thumbnail size")}
            onChange={(e) => onCell(CELL_STEPS[Number(e.target.value)])} />
        </label>
        <div className="toolbar-actions">
          <MenuDropdown
            splitAction={primaryStep}
            primary={primaryStep.label === 'Export'}
            items={actionItems}
            title={t("Workflow actions")}
            align="right"
          />
          <MenuDropdown
            label={t('Shoot')}
            variant="ghost"
            title={t("Shoot settings, culling options, resets and statistics")}
            items={manageItems}
            align="right"
          />
        </div>
      </div>
      {!allFailed && <div className="decide-strip" role="group" aria-label={t("Decide the current photo")}>
        <span className="decide-who mono" title={frame?.path}>{frame ? filename(frame.path) : t("No photo selected")}</span>
        <button type="button" className={`decide-mini keep${frame?.picked ? ' on' : ''}`} disabled={!frame} aria-pressed={Boolean(frame?.picked)} title={t("Keeper (P)")}
          onClick={() => frame && decide(frame.picked ? { picked: false } : applyDecision(frame, 'keep'), frame.id)}>
          <Icon name="check" size={13} />{t("Keeper")}</button>
        <button type="button" className={`decide-mini reject${currentExcluded ? ' on' : ''}`} disabled={!frame} aria-pressed={currentExcluded} title={currentExcluded ? t('Undo reject (X)') : t('Reject (X)')}
          onClick={() => frame && decide({ rejected: !currentExcluded }, frame.id)}>
          <Icon name="x" size={13} />{currentExcluded ? t("Undo reject") : t("Reject")}
        </button>
        <StarControl value={frame ? frameStars(frame) : 0} onChange={(n) => frame && decide({ stars: n }, frame.id)} />
        <button type="button" className={`ghost small decide-select${picking ? ' on' : ''}`} aria-pressed={picking} disabled={stacked}
          title={stacked ? t('Switch Group to Individual photos to select several photos.') : t('Select several photos for a bulk edit (S)')} onClick={toggleSelectionMode}>
          <Icon name="check" size={13} />{t('Select')}<kbd>S</kbd>
        </button>
        <span className="spacer" />
        {onInspector && (
          <button type="button" className="ghost small decide-panel" aria-pressed={inspectorOpen} onClick={onInspector}
            title={inspectorOpen ? t('Hide the inspector (F8)') : t('Open the inspector (F8)')}>
            <Icon name="sliders" size={13} />{inspectorOpen ? t("Hide details") : t("Details")}<kbd>F8</kbd>
          </button>
        )}
      </div>}
      </div>
      <ShootSettingsModal
        jobLabel={currentJob?.label ?? ''}
        initialProfile={currentProfile}
        initialSettings={albumSettings}
        initialOverrides={albumOverrides}
        initialUserDefaults={userDefaults}
        initialVision={albumVisionChoice(currentJob)}
        globals={settings}
        visible={shootSettingsOpen}
        onClose={() => setShootSettingsOpen(false)}
        onSave={async (patch) => {
          const { overrides: wanted, ...rest } = patch;
          // There is no single engine call for the whole patch, so run the parts in order, stop at the first
          // failure and report exactly what was saved: never half-applied in silence.
          let rescan = false;
          const steps: SaveStep[] = [{ label: tx('Shoot settings'), run: () => engine.updateJobSettings(jobId, rest) }];
          // Each changed detector or reader goes through `set_feature`: it re-rates, and finds faces for a shoot that had none.
          for (const key of new Set([...Object.keys(wanted), ...Object.keys(albumOverrides)])) {
            if (wanted[key] === albumOverrides[key]) continue;
            steps.push({ label: featureLabel(key), run: async () => { const result = await engine.setFeature(jobId, key, wanted[key] ?? null); rescan = rescan || result.needsRescan; } });
          }
          // A grouping choice only shows once the album is regrouped; a preset or detection change is safe to regroup too.
          steps.push({ label: tx('Regroup stacks'), run: () => call('regroup', { jobId }) });
          // Stars are stored at the strictness they were measured with: a new one only shows once the album is re-scored.
          const rerate = typeof rest.blur_strictness === 'string';
          if (rerate) steps.push({ label: tx('Re-rate sharpness'), run: () => call('rescore', { jobId }) });
          const outcome = await runSaveSteps(steps);
          // Whatever did save is real: refresh so the screen shows it, then tell the modal why it stays open.
          await Promise.resolve(onJobsChanged()).catch(() => undefined);
          await rv.refresh().catch(() => undefined);
          if (outcome.failed) throw new Error(saveFailureMessage(outcome));
          if (rescan) toast(t("Rescan this album to look for the newly switched-on subjects."));
          toast(rerate
            ? t("Shoot settings updated. Re-rating sharpness at the new strictness: progress in Activity.")
            : t("Shoot settings updated for this album and its stacks regrouped."));
        }}
      />
      <ShootStatsModal
        visible={statsOpen}
        jobId={jobId}
        jobLabel={currentJob?.label ?? ''}
        onClose={() => setStatsOpen(false)}
        onStatsLoaded={() => void rv.refresh()}
      />
      <Identifications
        visible={idsOpen}
        jobId={jobId}
        albumLabel={currentJob?.label ?? ''}
        identifying={identifying}
        onClose={() => setIdsOpen(false)}
        onOpenFrame={(id) => { setIdsOpen(false); rv.setSelected(id); setView('grid'); }}
        onAccepted={() => { void onJobsChanged(); void rv.refresh(); }}
        toast={toast}
      />
      <ExportSheet
        visible={exportOpen}
        jobId={jobId}
        albumLabel={currentJob?.label ?? ''}
        frames={review.frames}
        keepers={rv.keepers}
        dryRunFirst={false}
        sendOnOpen={lightroomDev === 'sent'}
        onClose={() => setExportOpen(false)}
        onWrite={onWrite}
      />
      <LightroomImport
        visible={lightroomOpen}
        jobId={jobId}
        albumLabel={currentJob?.label ?? ''}
        autoRun={lightroomDev === 'imported'}
        onClose={() => setLightroomOpen(false)}
        onImported={() => void rv.refresh()}
      />
      {confirmReset === 'reset_ratings' && (
        <Confirm
          title={t("Remove all ratings?")}
          action="Remove ratings"
          onCancel={() => setConfirmReset(null)}
          onConfirm={() => {
            void run(async () => {
              await call('reset_ratings', { jobId });
              await rv.refresh();
              toast(t("All ratings and rejections cleared."));
            });
            setConfirmReset(null);
          }}
        >
          <p>{t("This clears the stars and rejects you set in this album and puts back Conrod's ratings. Your photos are not touched.")}</p>
        </Confirm>
      )}
      {confirmReset === 'reset_identifications' && (
        <Confirm
          title={t("Remove all identifications?")}
          action="Remove identifications"
          onCancel={() => setConfirmReset(null)}
          onConfirm={() => {
            void run(async () => {
              await call('reset_identifications', { jobId });
              await rv.refresh();
              toast(t(subject.fields.removedDone));
            });
            setConfirmReset(null);
          }}
        >
          <p>{t('This removes all {fields} detected or assigned in this album. Original photograph files and photo ratings remain untouched.', { fields: t(subject.fields.removed) })}</p>
        </Confirm>
      )}
      {confirmReset === 'reset_detections' && (
        <Confirm
          title={t("Reset detections and crops?")}
          action="Reset detections"
          onCancel={() => setConfirmReset(null)}
          onConfirm={() => {
            void run(async () => {
              await call('reset_detections', { jobId });
              await rv.refresh();
              toast(t("Detections and cached crops reset."));
            });
            setConfirmReset(null);
          }}
        >
          <p>{t("This clears the subjects found, their boxes and the saved crops for this album. Your photos are not touched.")}</p>
        </Confirm>
      )}
      {confirmReset === 'rescan' && (
        <Confirm
          title={t("Rescan this album?")}
          action="Rescan"
          onCancel={() => setConfirmReset(null)}
          onConfirm={() => {
            void run(async () => {
              await call('rescan', { jobId });
              await rv.refresh();
              toast(t("Rescan started. Progress in Activity."));
            });
            setConfirmReset(null);
          }}
        >
          <p>{t("This re-reads every photograph in this album and re-measures its sharpness, so it can take a while. Boxes, stars, rejections, reviews, numbers and names are kept.")}</p>
        </Confirm>
      )}
      {confirmReset === 'reset_album' && (
        <ResetAlbumDialog
          onCancel={() => setConfirmReset(null)}
          onConfirm={async () => {
            const done = await run(async () => {
              await call('reset_album', { jobId });
              await rv.refresh();
              toast(t("Album reset to its imported state."));
              return true;
            });
            if (done) setConfirmReset(null);
          }}
        />
      )}
      <div className={`review-under body${view !== 'grid' ? ' away' : ''}`} aria-hidden={view !== 'grid' ? true : undefined}>
      {scanning && (
        <section className="identify-banner scan-running" aria-live="polite">
          <div className="identify-copy">
            <div className="identify-title">
              <Icon name="eye" size={16} />
              <div>
                <b>{t("Scan in progress")}{scanTask && scanTask.total > 0 ? ` · ${t('{percent}% of this step', { percent: pct(scanTask.done, scanTask.total) })}` : ''}</b>
                <span>{t("Review is showing the frames already measured. Verdicts on finished bursts can still change; more frames arrive as the scan runs.")}{scanTask?.eta != null ? ` ${t('About {eta} left in this stage.', { eta: etaText(scanTask.eta) })}` : ''}</span>
              </div>
              <button className="ghost small" onClick={onWatchScan}>{t("Watch scan")}</button>
            </div>
          </div>
        </section>
      )}
      {identifyTask && <IdentificationBanner task={identifyTask} settings={albumSettings} title={identifyBannerTitle(policy)} onSkip={onSkipIdentify} />}
      {picked.size > 0 && (
        <div className="bulk-bar" role="group" aria-label={t('Bulk edit selected photos')}>
          <span className="bulk-count" aria-live="polite">{selectionCountLabel(picked.size)}</span>
          <button type="button" className="bulk-btn keep" title={t('Keep every selected photo')} onClick={() => bulkApply(applyDecision(null, 'keep'))}>
            <Icon name="check" size={12} />{t('Keep')}</button>
          <button type="button" className="bulk-btn reject" title={t('Reject every selected photo')} onClick={() => bulkApply(applyDecision(null, 'cull'))}>
            <Icon name="x" size={12} />{t('Reject')}</button>
          <button type="button" className="bulk-btn" title={t('Clear stars, keeper and reject on every selected photo')}
            onClick={() => bulkApply({ ...applyDecision(null, 'clear'), stars: null })}>
            <Icon name="undo" size={12} />{t('Clear marks')}</button>
          <span className="bulk-stars" role="group" aria-label={t('Star rating')}>
            <span className="bulk-label">{t('Stars')}</span>
            <StarControl value={0} onChange={(n) => bulkApply({ stars: n })} />
          </span>
          <span className="spacer" />
          <button type="button" className="ghost small" onClick={clearPicked}>{t('Clear selection')}</button>
        </div>
      )}
      <div className="review-main" aria-busy={rv.loading || undefined}>
        {stacked
          ? <StackGrid stacks={allFailed ? [] : shown} selectedKey={selectedKey} selectedId={selected} expandedKey={expandedKey} keeperIds={keepers} facts={facts} suggestions={suggestions} softBursts={softBursts} flashId={flashId}
              chrome={gridChrome}
              culled={(f) => Boolean(facts.get(f.id)?.cull)} onToggle={toggleStack} onSelect={selectFrame} onOpen={openViewer} onPick={acceptSuggestion}
              onDecide={(id, values) => decide(values, id)} onReject={(id, rejected) => decide({ rejected }, id)} onStackAction={(stack, mode) => stackAction(mode, stack)}
              ariaLabel={groupingNow === 'dupes' ? 'Duplicate stacks' : groupingNow === 'vehicles' ? 'Vehicle stacks' : 'Burst stacks'} minW={cell}
              empty={allFailed ? failedState : emptyState} />
          : <PhotoGrid frames={allFailed ? [] : frames} facts={facts} ranks={ranks} keepers={keepers} singletons={singletons} suggestions={suggestions} selected={selected} flashId={flashId} onSelect={selectFrame} onOpen={openViewer} onCols={setCols} minW={Math.round(cell * 0.75)}
              chrome={gridChrome} checked={picked} onToggle={togglePicked} selecting={picking || picked.size > 0}
              onReject={(id, rejected) => decide({ rejected }, id)} onPick={acceptSuggestion} empty={allFailed ? failedState : emptyState} />}
        {rv.loading && (
          <div className="grid-loading" role="status" aria-live="polite">
            <span className="image-spinner" aria-hidden="true" />
            <span>{t('Loading this album…')}</span>
          </div>
        )}
      </div>
      <div className="grid-hint">
        <kbd>P</kbd> {t("keep")} · <kbd>X</kbd> {t("reject")} · <kbd>1–5</kbd> {t("stars")} · <kbd>Tab</kbd> {t("next burst")}{onHelp && <> · <button type="button" className="link-btn" onClick={onHelp}><kbd>?</kbd> {t("all keys")}</button></>}
      </div>
      </div>
      <ReviewSidebar view={view} onView={(v) => { if (!canAct() && v !== 'grid') return; verbs.current.setView(v); if (v === 'loupe') onOpenViewer(); }} filters={filters} patch={patchFilters}
        show={showOptions({ vehicleBrowse, current: filters.view })} showCounts={counts.show} starCounts={counts.stars} labelCounts={counts.labels}
        facets={<Facets preset={currentProfile} overrides={{ ...userDefaults, ...albumOverrides }} facets={rv.facets} facet={filters.facet} onPick={(facet) => patchFilters({ facet })} />} />
      <InInspector>
        <Inspector frame={inspFrame} detections={inspFrame ? facts.get(inspFrame.id)?.dets ?? [] : []} allDetections={review.detections} allFrames={review.frames} known={known} scanning={scanning} kind={kind}
          why={inspFrame ? facts.get(inspFrame.id)?.why ?? null : null}
          facts={inspFrame ? facts.get(inspFrame.id) ?? null : null}
          stack={inspFrame ? stackOf.get(inspFrame.id) ?? null : null}
          burstAt={{ burst: inspFrame && stackOf.get(inspFrame.id) ? navStacks.indexOf(stackOf.get(inspFrame.id)!) + 1 : 0, bursts: navStacks.length }}
          keeperIds={keepers} culled={(f) => frameExcluded(f, facts.get(f.id)?.dets ?? [])}
          detection={detection}
          moments={{ vocabulary: policy.moments.vocabulary, threshold: thresholdOf(albumSetting(currentJob, 'moments_threshold', settings)), rankOn: isOn(policy, 'moments_rank'), detectOn: isOn(policy, 'moments_detect') }}
          onMark={(values) => { if (inspFrame) decide(values, inspFrame.id); }}
          onStackAction={(mode) => stackAction(mode)}
          onSelectFrame={(id) => { if (!canAct()) return; if (compareTwo) moveCompare(id); else rv.setSelected(id); }}
          onEdit={onEdit} />
      </InInspector>
      {view !== 'grid' && frame && (
        <div className="review-stage">
          <div className="stage-main">
            {view === 'loupe' ? (
              <Viewer rv={rv} run={run} showBoxes={showBoxes} onToggleBoxes={onToggleBoxes} detection={detection}
                onStep={(d) => verbs.current.stepFrame(d)} onClose={() => setView('grid')} position={viewerPosition} />
            ) : (
              <Compare rv={rv} run={run} showBoxes={showBoxes} onToggleBoxes={onToggleBoxes} panes={paneFrames}
                focus={focusPane} onFocus={(i) => setComparePaneId(paneFrames[i]?.id ?? null)} count={comparePanes} onCount={pickPanes} onClose={() => setView('grid')} />
            )}
          </div>
          <Filmstrip stacks={navStacks} index={Math.max(0, navStacks.indexOf(inspFrame ? stackOf.get(inspFrame.id) ?? null! : viewerStack!))}
            selectedId={inspFrame?.id ?? null} keeperIds={keepers}
            culled={(f) => frameExcluded(f, facts.get(f.id)?.dets ?? [])}
            onSelect={(id) => { if (!canAct()) return; if (compareTwo) moveCompare(id); else rv.setSelected(id); }} />
        </div>
      )}
    </div>
  );
}
