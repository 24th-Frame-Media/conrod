import { useEffect, useLayoutEffect, useRef, useState } from 'react';
import { etaText, pct, plural } from '../lib/format';
import { modelGroups, modelWord, workLabel, healthStatus, isFileWriteFailure, isPerFileFailure, type HealthStatus } from '../lib/health.mjs';
import { placeAnchoredMenu } from '../lib/anchoredMenu.mjs';
import type { DropdownJob, IdentifyLive, Job, ModelInfo, Status, Task } from '../lib/types';
import type { ScanLive } from '../state/useScanProgress';
import { estimateEta, etaLabel, overallCount } from '../lib/scan.mjs';
import { identifyEta, identifyMeasure } from '../lib/ingest.mjs';
import { leftWords, stepName } from '../lib/progressWords.mjs';
import { stageName } from '../lib/stageState.mjs';
import { Icon } from './basics';
import { fmtNumber, t, tx } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';
import { splitWriteFailure, folderOf, jobIdOfTask } from '../lib/activityError.mjs';
import { openPath } from '@tauri-apps/plugin-opener';
import { inTauri } from '../lib/api';

/** Engine health rows carry wire-format provider ids as `name` and use
 *  `optional` as a pseudo-status. Render a friendly name and a readiness word
 *  so the popover never leaks a token like `in_process` or shows "Optional"
 *  where a state belongs (the row still has its readiness dot and the section
 *  still has its ready/total count). */
const HEALTH_NAMES: Record<string, string> = {
  in_process: tx('Local (this PC)'),
  'opencode-go': tx('OpenCode (pay-as-you-go credits)'),
  opencode: tx('OpenCode (pay-as-you-go credits)'),
  openrouter: tx('OpenRouter'),
  ollama: tx('Ollama'),
  gemini: tx('Gemini'),
  anthropic: tx('Anthropic'),
  openai: tx('OpenAI'),
};
const healthName = (m: ModelInfo) => t(HEALTH_NAMES[m.name] ?? m.name);
const healthState = (m: ModelInfo) => {
  const word = modelWord(m);
  return word === 'Optional' ? t('Not downloaded') : t(word);
};

export type StatusActions = { pause: () => void; resume: () => void; /** Resume one parked stage: the stage control, not the scan's. */ resumeStage: (stage: string) => void; stop: () => void; cancel: (key: string) => void; unqueue: (job: Job) => void };

/** The running step in a photographer's words: the album name is already the block's title. */
const STEP_WORDS: [RegExp, string][] = [
  [/^Scanning/i, tx('Importing')], [/^Culling/i, tx('Picking keepers')], [/^Grouping/i, tx('Grouping bursts')],
  [/^Loading/i, tx('Loading')], [/^Writing/i, tx('Writing files')], [/^Rerunning/i, tx('Running a step again')],
];
const stepWord = (label: string) => t(STEP_WORDS.find(([re]) => re.test(label))?.[1] ?? workLabel(label));

/** Strip internal `:<jobId>` suffixes from operation keys before showing them in the UI. */
const cleanOpLabel = (key: string) => key.replace(/:\d+$/, '');

/** The sidebar activity block: one running import or naming job in plain words, with the full popover behind its ⋯
 *  (Activity: running ops, live scans, history; Setup: model readiness). */
export function ActivityBlock({
  status, jobs, models, health, actions, defaultOpen, scanRows, activeJobId, onOpenJob, scanPaused, parkedStages = [], scan, identify,
}: {
  status: Status; jobs: Job[]; models: ModelInfo[]; health: HealthStatus; actions: StatusActions; defaultOpen: boolean;
  scanRows?: DropdownJob[]; activeJobId?: number | null; onOpenJob?: (id: number) => void;
  /** The scan itself is paused (Pause / Resume scan). A parked stage never sets this. */
  scanPaused?: boolean;
  /** Stages parked by a stage pause, resumed with the stage control. */
  parkedStages?: string[];
  /** The active scan's live snapshot: the same stage word and counter the Scan screen shows. */
  scan?: ScanLive;
  /** The identify run for the active album, so its own stage count leads while it runs. */
  identify?: IdentifyLive;
}) {
  const [open, setOpen] = useState(defaultOpen);
  const [tab, setTab] = useState<'activity' | 'models'>('activity');
  const [stopping, setStopping] = useState(false);
  const box = useRef<HTMLDivElement>(null);
  const popover = useRef<HTMLDivElement>(null);

  const active = status.tasks.find((t) => t.state === 'running' || t.state === 'paused');
  const { local, optional, vision } = modelGroups(models);
  const readyModels = local.filter((model) => model.ready).length;
  const visionReady = vision.filter((model) => model.ready).length;
  const modelsAttention = (local.length > 0 && readyModels < local.length) || vision.some((m) => !m.ready);
  const activeTasks = status.tasks.filter((task) => task.state === 'running' || task.state === 'paused').sort((a, b) => b.id - a.id);
  const finishedTasks = status.tasks.filter((task) => task.state !== 'running' && task.state !== 'paused').sort((a, b) => b.id - a.id);
  /** Setup is model readiness only. An album's failed XMP write must never colour this tab. */
  const setupHealth = healthStatus({ tasks: [], models });
  const failedWrites = finishedTasks.filter(isFileWriteFailure);
  const failedForJob = (id: number) => failedWrites.find((task) => jobIdOfTask(task) === id);
  /** An album's own unreadable frames: the count and the engine's first
   *  `<file>: <reason>` sample, never a made-up name. */
  const readFailuresFor = (id: number | null) => {
    if (id == null) return null;
    const job = jobs.find((item) => item.id === id);
    const count = Number(job?.errors ?? 0);
    if (!(count > 0)) return null;
    const sample = job?.error_samples?.[0] ?? (status.scan?.job === id ? status.scan.error_samples?.[0] : '');
    return { count, sample: sample ?? '' };
  };
  const writeFailure = (task: Task) => splitWriteFailure(task.error || task.detail);
  const showFile = (path: string) => {
    const folder = folderOf(path);
    if (folder && inTauri) void openPath(folder).catch(() => undefined);
  };
  const activeJob = jobs.find((job) => job.id === status.activeJob);
  const waiting = (status.queue ?? []).map((id) => jobs.find((job) => job.id === id)).filter((job): job is Job => Boolean(job));
  const tone = health.tone;
  const hasScansList = Boolean(scanRows && onOpenJob);
  const activeInScans = Boolean(hasScansList && activeJobId != null && scanRows?.some((row) => row.id === activeJobId));
  const isScanTask = (task: Task): boolean => {
    if (!activeJob) return false;
    const label = task.label ?? '';
    if (/^(Scanning|Culling|Grouping|Loading|Indexing)\b/i.test(label)) return true;
    if (activeJob.label && label.includes(activeJob.label)) return true;
    const m = label.match(/\balbum\s+(\d+)\b/i);
    return Boolean(m && Number(m[1]) === activeJob.id);
  };
  const activeScanTask = activeJob
    ? (activeTasks.find(isScanTask) ?? activeTasks.find((t) => !/^(Writing|Rerunning|Exporting|Importing|Installing|Filling)\b/i.test(t.label ?? '')))
    : undefined;
  const summaryTask = activeScanTask ?? active;
  const shownActiveTasks = activeInScans && activeJob != null && activeScanTask
    ? activeTasks.filter((t) => t.id !== activeScanTask.id)
    : activeTasks;

  // Match each running background task to its cancellable operation key so Cancel lives inline without leaking `:jobId`.
  const matchedOpFor = (t: Task): string | undefined => {
    const cleanTask = workLabel(t.label).toLowerCase();
    const rawTask = (t.label ?? '').toLowerCase();
    return status.operations.find((key) => {
      const base = cleanOpLabel(key).toLowerCase();
      return base === cleanTask || rawTask.startsWith(base);
    });
  };
  const matchedOps = new Set(shownActiveTasks.map(matchedOpFor).filter((k): k is string => Boolean(k)));
  const unmatchedOps = status.operations.filter((key) => !matchedOps.has(key));
  const showRunningNow = shownActiveTasks.length > 0 || unmatchedOps.length > 0 || (!activeInScans && status.activeJob != null);

  const activeMeta = (() => {
    if (!activeScanTask) return '';
    if (activeScanTask.error) return engineText(activeScanTask.error);
    const parts: string[] = [];
    if (activeScanTask.total > 0) parts.push(`${activeScanTask.done.toLocaleString()} / ${activeScanTask.total.toLocaleString()}`);
    else if (activeScanTask.detail) parts.push(engineText(activeScanTask.detail));
    if (activeScanTask.eta != null) parts.push(etaText(activeScanTask.eta));
    return parts.join(' · ');
  })();

  const taskMeta = (t: Task) => {
    if (t.error) return engineText(t.error);
    const parts: string[] = [];
    if (t.total > 0) parts.push(`${t.done.toLocaleString()} / ${t.total.toLocaleString()}`);
    else if (t.detail) parts.push(engineText(t.detail));
    if (t.eta != null) parts.push(etaText(t.eta));
    return parts.join(' · ');
  };

  useLayoutEffect(() => {
    if (!open || !box.current || !popover.current) return;
    const place = () => placeAnchoredMenu(box.current!, popover.current!, 'right');
    place();
    window.addEventListener('resize', place);
    document.addEventListener('scroll', place, true);
    return () => {
      window.removeEventListener('resize', place);
      document.removeEventListener('scroll', place, true);
    };
  }, [open, tab, shownActiveTasks.length, scanRows?.length]);

  useEffect(() => { if (defaultOpen) setOpen(true); }, [defaultOpen]);
  useEffect(() => { if (!open) setTab('activity'); }, [open]);
  useEffect(() => { if (status.activeJob == null) setStopping(false); }, [status.activeJob]);

  useEffect(() => {
    if (!open) return;
    const away = (e: PointerEvent) => { if (!box.current?.contains(e.target as Node)) setOpen(false); };
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') setOpen(false); };
    window.addEventListener('pointerdown', away);
    window.addEventListener('keydown', esc);
    return () => { window.removeEventListener('pointerdown', away); window.removeEventListener('keydown', esc); };
  }, [open]);

  const identifyingId = (() => {
    const key = status.operations.find((k) => k.startsWith('Identifying:'));
    const id = key ? Number(key.slice('Identifying:'.length)) : NaN;
    return Number.isFinite(id) ? id : null;
  })();
  const running = activeTasks.length > 0 || status.activeJob != null || identifyingId != null;
  const openId = activeJobId ?? status.activeJob ?? identifyingId;
  /** A failed task names its album: show how many of its frames could not be read,
   *  so the badge never sits on a bare "Failed". */
  const failedTask = status.tasks.find((task) => task.state === 'failed' && !isPerFileFailure(task));
  const headerFailures = !running && failedTask ? readFailuresFor(jobIdOfTask(failedTask) ?? null) : null;
  // While an identify runs, its own counter is the one the page shows; the scan's
  // weighted total would sit near 100% with most of the reading still to do.
  const idMeasure = identify && identify.state === 'running' ? identifyMeasure(identify) : null;
  const idHead = idMeasure ? {
    step: identify?.phase?.name === 'peaks'
      ? t('Comparing bursts')
      : identify?.phase?.name === 'moments'
        ? stepName('identify:decision')
        : stepName(`identify:${identify?.stage}`) || t('Identifying'),
    done: idMeasure.done, total: idMeasure.total,
    eta: identify ? identifyEta(identify) : null,
  } : null;
  // One source of truth with the Scan screen: its stage word and its overall counter, never the
  // engine task's operation label or its keeper count.
  const scanHead = scan?.progress ? (() => {
    const count = overallCount(scan.progress);
    const eta = estimateEta(scan.history, {
      now: Date.now(), startedAt: scan.startedAt, done: count.done, total: count.total, stage: scan.progress.stage,
    });
    return {
      step: stepName(scan.progress.stage) || (summaryTask ? stepWord(summaryTask.label) : ''),
      done: count.done, total: count.total, eta,
    };
  })() : null;
  const head = idHead ? { ...idHead, step: scanHead?.step || idHead.step } : scanHead;
  const runMeta = head
    ? [head.total > 0 ? t('{done} of {total}', { done: head.done.toLocaleString(), total: head.total.toLocaleString() }) : '',
      leftWords(etaLabel(head.eta, head.eta != null))].filter(Boolean).join(' · ')
    : summaryTask
      ? [summaryTask.total > 0 ? t('{done} of {total}', { done: summaryTask.done.toLocaleString(), total: summaryTask.total.toLocaleString() }) : '', summaryTask.eta != null ? etaText(summaryTask.eta) : ''].filter(Boolean).join(' · ')
      : '';
  const busyNow = activeTasks.length > 0 || status.activeJob != null || status.operations.length > 0;
  /** The header pill follows the open tab: a run failure never labels the Setup checks. */
  const pill = tab === 'activity' ? health : setupHealth;

  return (
    <div className="activity" ref={box}>
      <div className={`act-block ${tone}`}>
        <button
          type="button"
          className="act-main"
          title={openId != null ? t('Open the progress view') : engineText(health.detail) || t('Activity and setup')}
          onClick={() => { if (openId != null && onOpenJob) onOpenJob(openId); else setOpen((v) => !v); }}
        >
          <span className="light" aria-hidden="true" />
          <span className="act-text">
            <b className="act-title">{running ? (jobs.find((j) => j.id === (status.activeJob ?? identifyingId))?.label ?? t(health.label)) : t(health.label)}</b>
            {!running && headerFailures && (
              <span className="act-step" title={headerFailures.sample ? engineText(headerFailures.sample) : undefined}>
                {t('{count} files could not be read', { count: fmtNumber(headerFailures.count) })}
              </span>
            )}
            {running && <span className="act-step">{head?.step || (summaryTask ? stepWord(summaryTask.label) : t('Working'))}</span>}
            {!running && waiting.length > 0 && <span className="act-step">{t('{count} waiting', { count: plural(waiting.length, 'album') })}</span>}
            {running && runMeta && <span className="act-step num">{runMeta}</span>}
          </span>
        </button>
        <button type="button" className="act-more ghost" aria-expanded={open} aria-haspopup="dialog" aria-label={t("Activity and setup")} title={t("Activity and setup")} onClick={() => setOpen((v) => !v)}>
          <Icon name="dots" size={16} />
        </button>
      </div>
      {running && head && head.total > 0 ? (
        <span className="act-bar" aria-hidden="true"><i className={scanPaused && !idHead ? 'paused' : ''} style={{ width: `${pct(head.done, head.total)}%` }} /></span>
      ) : running && summaryTask && summaryTask.total > 0 && (
        <span className="act-bar" aria-hidden="true"><i className={summaryTask.state === 'paused' ? 'paused' : ''} style={{ width: `${pct(summaryTask.done, summaryTask.total)}%` }} /></span>
      )}
      {open && (
        <div className="popover activity-dashboard" role="dialog" aria-label={t("Activity and models")} ref={popover}>
          <div className="act-head">
            <div className="act-tabs" role="tablist" aria-label={t("Activity sections")}>
              <button
                type="button"
                role="tab"
                aria-selected={tab === 'activity'}
                className={`act-tab${tab === 'activity' ? ' on' : ''}`}
                onClick={() => setTab('activity')}
              >
                {busyNow && <span className="act-tab-dot busy" aria-hidden="true" />}
                {t("Activity")}</button>
              <button
                type="button"
                role="tab"
                aria-selected={tab === 'models'}
                className={`act-tab${tab === 'models' ? ' on' : ''}`}
                onClick={() => setTab('models')}
              >
                <span className={`act-tab-dot ${modelsAttention ? 'warn' : 'ok'}`} aria-hidden="true" />
                {t("Setup")}{local.length > 0 && <span className="act-tab-count">{readyModels}/{local.length}</span>}
              </button>
            </div>
            <span className={`act-pill state ${pill.tone === 'busy' ? 'running' : pill.tone === 'error' ? 'failed' : pill.tone === 'warn' ? 'paused' : 'done'}`}>
              {t(pill.label)}
            </span>
          </div>

          {tab === 'activity' ? (
            <div className="act-body" role="tabpanel">
              {showRunningNow && (
                <div className="act-group">
                  <div className="act-label"><span>{t("Running")}</span><span>{shownActiveTasks.length || unmatchedOps.length}</span></div>
                  {shownActiveTasks.map((task) => {
                    const opKey = matchedOpFor(task);
                    const meta = taskMeta(task);
                    return (
                      <div className="act-op" key={task.id}>
                        <div className="act-op-top">
                          <b>{engineText(workLabel(task.label))}</b>
                          {opKey ? (
                            <button type="button" className="act-inline-btn danger" onClick={() => actions.cancel(opKey)}>
                              {t("Cancel")}</button>
                          ) : (
                            <span className={`state ${task.state}`}>{task.state}</span>
                          )}
                        </div>
                        {task.total > 0 && (
                          <div className="jobs-bar">
                            <span className={`jobs-bar-fill ${task.state === 'paused' ? 'paused' : 'running'}`} style={{ width: `${pct(task.done, task.total)}%` }} />
                          </div>
                        )}
                        {meta && <small className="act-meta muted">{engineText(meta)}</small>}
                      </div>
                    );
                  })}
                  {(!activeInScans && status.activeJob != null) && (
                    <div className="act-op-actions">
                      <button type="button" className="ghost small" onClick={scanPaused ? actions.resume : actions.pause}>
                        {scanPaused ? t('Resume') : t('Pause')}
                      </button>
                      {parkedStages.map((id) => (
                        <button type="button" key={id} className="ghost small" onClick={() => actions.resumeStage(id)}>{t('Resume')} {stageName(id)}</button>
                      ))}
                      <button type="button" className="ghost small danger" disabled={stopping} onClick={() => { setStopping(true); actions.stop(); }}>
                        {stopping ? t('Stopping…') : t('Stop scan')}
                      </button>
                    </div>
                  )}
                  {unmatchedOps.length > 0 && (
                    <div className="act-op-actions">
                      {unmatchedOps.map((key) => (
                        <button type="button" key={key} className="ghost small danger" onClick={() => actions.cancel(key)}>
                          {t("Cancel")}{cleanOpLabel(key)}
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {!hasScansList && waiting.length > 0 && (
                <div className="act-group">
                  <div className="act-label"><span>{t("Queued")}</span><span>{waiting.length}</span></div>
                  {waiting.map((job) => (
                    <div className="jobs-row jobs-row-card queued" key={job.id}>
                      <span className="jobs-row-top">
                        <b className="jobs-row-label">{job.label}</b>
                        <button type="button" className="act-inline-btn" onClick={() => actions.unqueue(job)}>{t("Remove")}</button>
                      </span>
                    </div>
                  ))}
                </div>
              )}

              {scanRows && onOpenJob && (
                <div className="act-group">
                  <div className="act-label"><span>{t("Scans")}</span><span>{scanRows.length}</span></div>
                  {scanRows.length === 0 ? (
                    <p className="muted activity-empty">{t("No albums yet. Import a folder to start one.")}</p>
                  ) : (
                    <div className="activity-scans" role="list" aria-label={t("Scans")}>
                      {scanRows.map((row) => {
                        const isActive = row.id === activeJobId;
                        const failedWrite = isActive ? undefined : failedForJob(row.id);
                        // A failed write belongs to this album's row, in the row's own words.
                        const showFailedWrite = Boolean(failedWrite) && (row.chip.state === 'done' || row.chip.state === 'done_errors');
                        const chip = showFailedWrite ? { word: t('Failed'), state: 'failed', tone: 'error', progress: row.chip.progress } : row.chip;
                        const progressPct = chip.progress != null ? Math.max(0, Math.min(100, Math.round(chip.progress * 100))) : null;
                        if (isActive) {
                          // The scan's own pause only: a parked stage marks its task paused too, and has its own Resume below.
                          const isPaused = row.chip.state === 'paused';
                          return (
                            <div key={row.id} role="listitem" className="jobs-row jobs-row-card active">
                              <button
                                type="button"
                                className="jobs-row-main"
                                onClick={() => { onOpenJob(row.id); setOpen(false); }}
                              >
                                <span className="jobs-row-top">
                                  <b className="jobs-row-label">{row.label}</b>
                                  <span className={`jobs-chip ${row.chip.tone}`}>{row.chip.word}</span>
                                </span>
                                {progressPct != null && (
                                  <span className="jobs-bar" aria-label={t('{percent} percent', { percent: progressPct })}>
                                    <span className={`jobs-bar-fill ${row.chip.tone}`} style={{ width: `${progressPct}%` }} />
                                  </span>
                                )}
                                {activeMeta && (
                                  <span className="jobs-row-meta muted" title={activeScanTask?.detail ? engineText(activeScanTask.detail) : undefined}>{activeMeta}</span>
                                )}
                              </button>
                              {status.activeJob != null && (
                                <div className="jobs-row-actions">
                                  <button type="button" className="act-inline-btn" onClick={isPaused ? actions.resume : actions.pause}>
                                    {isPaused ? t('Resume') : t('Pause')}
                                  </button>
                                  {parkedStages.map((id) => (
                                    <button key={id} type="button" className="act-inline-btn" onClick={() => actions.resumeStage(id)}>
                                      {t('Resume')}{stageName(id)}
                                    </button>
                                  ))}
                                  <button
                                    type="button"
                                    className="act-inline-btn danger"
                                    disabled={stopping}
                                    onClick={() => { setStopping(true); actions.stop(); }}
                                  >
                                    {stopping ? t('Stopping…') : t('Stop')}
                                  </button>
                                </div>
                              )}
                            </div>
                          );
                        }
                        const queuedJob = chip.state === 'queued' ? jobs.find((j) => j.id === row.id) : undefined;
                        if (queuedJob) {
                          return (
                            <div key={row.id} role="listitem" className="jobs-row jobs-row-card queued">
                              <button
                                type="button"
                                className="jobs-row-main"
                                onClick={() => { onOpenJob(row.id); setOpen(false); }}
                              >
                                <span className="jobs-row-top">
                                  <b className="jobs-row-label">{row.label}</b>
                                  <span className={`jobs-chip ${row.chip.tone}`}>{row.chip.word}</span>
                                </span>
                              </button>
                              <button
                                type="button"
                                className="act-inline-btn"
                                aria-label={t('Remove {album} from queue', { album: queuedJob.label })}
                                onClick={() => actions.unqueue(queuedJob)}
                              >
                                {t("Remove")}</button>
                            </div>
                          );
                        }
                        const isDone = chip.state === 'done' || chip.state === 'done_errors';
                        const showPartialBar = !isDone && progressPct != null && progressPct > 0 && progressPct < 100;
                        const reason = failedWrite ? writeFailure(failedWrite).reason : '';
                        const reasonTitle = failedWrite ? engineText(failedWrite.error || failedWrite.detail) : undefined;
                        const readFailures = readFailuresFor(row.id);
                        return (
                          <button
                            type="button"
                            key={row.id}
                            role="listitem"
                            className={`jobs-row${isDone ? ' is-done' : ''}`}
                            onClick={() => { onOpenJob(row.id); setOpen(false); }}
                          >
                            <span className="jobs-row-top">
                              <b className="jobs-row-label">{row.label}</b>
                              {showPartialBar && <span className="jobs-row-pct">{progressPct}%</span>}
                              <span className={`jobs-chip ${chip.tone}`}>{chip.word}</span>
                            </span>
                            {showFailedWrite && reason && (
                              <span className="jobs-row-meta muted selectable" title={reasonTitle}>{engineText(reason)}</span>
                            )}
                            {readFailures && (
                              <span className="jobs-row-meta muted selectable" title={readFailures.sample ? engineText(readFailures.sample) : undefined}>
                                {t('{count} files could not be read', { count: fmtNumber(readFailures.count) })}
                                {readFailures.sample ? ` · ${engineText(readFailures.sample)}` : ''}
                              </span>
                            )}
                            {showPartialBar && (
                              <span className="jobs-bar thin" aria-label={t('{percent} percent', { percent: progressPct })}>
                                <span className={`jobs-bar-fill ${chip.tone}`} style={{ width: `${progressPct}%` }} />
                              </span>
                            )}
                          </button>
                        );
                      })}
                    </div>
                  )}
                </div>
              )}

              <details className="activity-history">
                <summary>{t('Recent activity ({count})', { count: finishedTasks.length })}</summary>
                <div className="activity-history-list">
                  {finishedTasks.map((task) => {
                    const file = task.state === 'failed' ? writeFailure(task) : { path: '', reason: '' };
                    // A failed album task can carry no reason of its own. Its job still
                    // knows how many frames could not be read, and samples a few.
                    const failedReads = task.state === 'failed' && !task.error && !task.detail
                      ? readFailuresFor(jobIdOfTask(task) ?? null)
                      : null;
                    return (
                      <div className="task" key={task.id}>
                        <div className="task-row"><b>{engineText(task.label)}</b><span className={`state ${task.state}`}>{task.state}</span></div>
                        {(task.error || task.detail || task.total > 0) && (
                          <small className="muted selectable" title={task.error ? engineText(task.error) : undefined}>{engineText(task.error || task.detail) || t('{done} of {total}', { done: task.done.toLocaleString(), total: task.total.toLocaleString() })}</small>
                        )}
                        {failedReads && (
                          <small className="muted selectable" title={failedReads.sample ? engineText(failedReads.sample) : undefined}>
                            {t('{count} files could not be read', { count: fmtNumber(failedReads.count) })}
                            {failedReads.sample ? ` · ${engineText(failedReads.sample)}` : ''}
                          </small>
                        )}
                        {file.path && (
                          <button type="button" className="act-inline-btn" onClick={() => showFile(file.path)}>{t('Show the 1 file')}</button>
                        )}
                      </div>
                    );
                  })}
                  {!finishedTasks.length && <p className="muted activity-empty">{t("Nothing finished yet")}</p>}
                  <details><summary>{t("Event log")}</summary><pre className="log mono">{status.log.join('\n') || t('Nothing yet')}</pre></details>
                </div>
              </details>
            </div>
          ) : (
            <div className="act-body" role="tabpanel">
              <div className="act-group">
                <div className="act-label"><span>{t("Setup models")}</span><span>{readyModels}/{local.length}</span></div>
                <ul className="activity-models">
                  {local.map((model) => <li key={model.file ?? model.name}><span className={`dot ${model.ready ? 'ok' : 'no'}`} /><span className="activity-model-name" title={model.name}>{healthName(model)}</span><small>{healthState(model)}</small></li>)}
                  {!local.length && <li className="muted">{t("Checking model availability…")}</li>}
                </ul>
              </div>
              {vision.length > 0 && (
                <div className="act-group">
                  <div className="act-label"><span>{t("Vision services")}</span><span>{visionReady}/{vision.length}</span></div>
                  <ul className="activity-models">
                    {vision.map((model) => <li key={model.id ?? model.name}><span className={`dot ${model.ready ? 'ok' : 'no'}`} /><span className="activity-model-name" title={model.name}>{healthName(model)}</span><small title={model.detail ? engineText(model.detail) : undefined}>{healthState(model)}</small></li>)}
                  </ul>
                </div>
              )}
              {optional.length > 0 && (
                <div className="act-group">
                  <div className="act-label"><span>{t("Optional models")}</span><span>{optional.filter((model) => model.ready).length}/{optional.length}</span></div>
                  <ul className="activity-models">
                    {optional.map((model) => <li key={model.file ?? model.name}><span className={`dot ${model.ready ? 'ok' : 'no'}`} /><span className="activity-model-name" title={model.name}>{healthName(model)}</span><small>{healthState(model)}</small></li>)}
                  </ul>
                </div>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

