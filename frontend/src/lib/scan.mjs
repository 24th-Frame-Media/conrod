// Pure logic for the scan screen: which stage is the bottleneck, whether an ETA can be trusted, and the words around them.
import { t, tn, tx } from './i18n.mjs';

/** The stages in flow order; the engine's own order is used when it sends something else.
 *  Identify runs as three first-class stages in order (OCR → DECISION → VISION) before
 *  group/pick; the legacy single `identify` id is rendered as an unknown stage for older
 *  snapshots. */
export const STAGE_ORDER = ['read', 'detect', 'sharpness', 'faces', 'identify:ocr', 'identify:decision', 'identify:vision', 'group', 'pick'];

/** Stage nodes left to right: known stages by flow order, then any unknown ones as the engine sent them. */
export function orderStages(stages) {
  const list = Array.isArray(stages) ? stages : [];
  const rank = (id) => { const i = STAGE_ORDER.indexOf(id); return i < 0 ? STAGE_ORDER.length : i; };
  return list.map((s, i) => [s, i]).sort((a, b) => rank(a[0].id) - rank(b[0].id) || a[1] - b[1]).map((p) => p[0]);
}

const BARRIER = new Set(['group', 'pick']);

/**
 * 'off' for a stage this shoot does not run (no workers, nothing to do); 'done' once every item has passed and
 * nothing is in flight; 'active' while anything is moving or has moved; else 'pending'.
 */
export function stageStatus(stage) {
  if (!stage) return 'pending';
  const total = stage.total ?? 0, done = stage.done ?? 0;
  if ((stage.workers_total ?? 0) === 0 && total === 0 && done === 0) return 'off';
  if (total > 0 && done >= total && (stage.workers_busy ?? 0) === 0) return 'done';
  if ((stage.workers_busy ?? 0) > 0 || done > 0) return 'active';
  return 'pending';
}

/**
 * Items waiting at a stage: what the stage upstream has finished that this one has not picked up yet.
 * The engine's `queue_len` is everything left, which is the same for every stage at the start; this is the
 * backlog actually standing in front of the stage. The first stage is a source and never has one.
 */
export function readyQueue(ordered, index) {
  const stage = ordered[index];
  if (!stage || (stage.total ?? 0) <= 0) return 0;
  let prev = null;
  for (let i = index - 1; i >= 0 && !prev; i -= 1) if (stageStatus(ordered[i]) !== 'off') prev = ordered[i];
  if (!prev) return 0;
  // Grouping and picking need every frame, so nothing waits for them until the stage before has finished.
  if (BARRIER.has(stage.id)) return (prev.done ?? 0) >= (prev.total ?? 0) ? Math.max(0, stage.total - (stage.done ?? 0)) : 0;
  return Math.max(0, Math.min(stage.total, prev.done ?? 0) - (stage.done ?? 0));
}

/**
 * The stage holding the scan back, as a stage id or null.
 * First choice: the biggest backlog standing in front of a running stage (a tie goes to the slower stage); a
 * backlog under `minQueue` is just flow. Second choice, for workers that carry a frame through several stages:
 * the stage that most workers are inside right now (at least two, and more than any other).
 */
export function bottleneck(stages, workers, minQueue = 3) {
  const ordered = orderStages(stages);
  let best = null, bestQueue = 0;
  ordered.forEach((s, i) => {
    if (stageStatus(s) === 'off' || stageStatus(s) === 'done' || (s.workers_total ?? 0) <= 0) return;
    const queue = readyQueue(ordered, i);
    if (queue < minQueue) return;
    const rate = s.rate_per_s > 0 ? s.rate_per_s : Infinity, bestRate = best && best.rate_per_s > 0 ? best.rate_per_s : Infinity;
    if (!best || queue > bestQueue || (queue === bestQueue && rate < bestRate)) { best = s; bestQueue = queue; }
  });
  if (best) return best.id;
  const counts = new Map();
  for (const w of Array.isArray(workers) ? workers : []) if (w.state !== 'idle') counts.set(w.stage, (counts.get(w.stage) ?? 0) + 1);
  const ranked = [...counts.entries()].filter(([id]) => ordered.some((s) => s.id === id)).sort((a, b) => b[1] - a[1]);
  return ranked.length && ranked[0][1] >= 2 && (ranked.length === 1 || ranked[0][1] > ranked[1][1]) ? ranked[0][0] : null;
}

/**
 * 0..1 across every stage this scan runs, for the bar under the header. The engine's `overall.fraction` already
 * weights each stage by its cost per item, so it is preferred; the stage mean below is the fallback for a payload
 * from before it existed (or a mock without one).
 */
export function overallFraction(stages, overall) {
  if (overall && Number.isFinite(overall.fraction)) return Math.max(0, Math.min(1, overall.fraction));
  return derivedFraction(stages);
}

/** The old per-stage mean, kept for payloads with no `overall`. */
function derivedFraction(stages) {
  const real = (Array.isArray(stages) ? stages : []).filter((s) => stageStatus(s) !== 'off');
  if (!real.length) return 0;
  const sum = real.reduce((n, s) => n + ((s.total ?? 0) > 0 ? Math.min(1, (s.done ?? 0) / s.total) : 0), 0);
  return sum / real.length;
}

/**
 * The time left for the whole scan: the engine's `overall.eta_s` when present (a null there means it cannot say),
 * else the slowest running stage's own ETA, and null while any running stage has no ETA of its own yet.
 */
export function overallEta(stages, overall) {
  if (overall) return Number.isFinite(overall.eta_s) ? overall.eta_s : null;
  return derivedEta(stages);
}

function derivedEta(stages) {
  const running = (Array.isArray(stages) ? stages : []).filter((s) => stageStatus(s) === 'active' && (s.total ?? 0) > (s.done ?? 0));
  if (!running.length) return null;
  let slowest = 0;
  for (const s of running) {
    if (s.eta_s == null || !Number.isFinite(s.eta_s)) return null;
    slowest = Math.max(slowest, s.eta_s);
  }
  return slowest;
}

/** Why a worker is not working, in the words the lane shows. */
export function waitingText(worker) {
  if (!worker || worker.state === 'idle') return t('idle');
  if (worker.state !== 'waiting') return t('working');
  switch (worker.waiting_for) {
    case 'gpu': return t('waiting for the GPU');
    case 'lock': return t('waiting for a lock');
    case 'ollama': return t('waiting for Ollama');
    case 'paused': return t('paused');
    default: return t('waiting');
  }
}

/** Workers of one stage, by index. */
export function workersOf(workers, stageId) {
  return (Array.isArray(workers) ? workers : []).filter((w) => w.stage === stageId).sort((a, b) => a.worker_index - b.worker_index);
}

/** The one-line readout under a node: busy, waiting and idle counts. */
export function workerCounts(stage, workers) {
  const mine = workersOf(workers, stage.id);
  if (!mine.length) return { busy: stage.workers_busy ?? 0, waiting: 0, idle: Math.max(0, (stage.workers_total ?? 0) - (stage.workers_busy ?? 0)) };
  return {
    busy: mine.filter((w) => w.state === 'busy').length,
    waiting: mine.filter((w) => w.state === 'waiting').length,
    idle: mine.filter((w) => w.state === 'idle').length,
  };
}

/** "8s", "2 min 05 s", "1 h 12 min": a duration for an ETA, never finer than the estimate deserves. */
export function formatDuration(seconds) {
  if (seconds == null || !Number.isFinite(seconds) || seconds < 0) return '';
  const s = Math.max(1, Math.round(seconds));
  if (s < 60) return `${s} s`;
  if (s < 3600) return `${Math.floor(s / 60)} min ${String(s % 60).padStart(2, '0')} s`;
  const m = Math.round(s / 60);
  return `${Math.floor(m / 60)} h ${String(m % 60).padStart(2, '0')} min`;
}

/** Items per second as the screen prints it: "42/s", "3.4/s", or "" while unknown. */
export function formatRate(rate) {
  if (rate == null || !Number.isFinite(rate) || rate <= 0) return '';
  return rate >= 10 ? `${Math.round(rate)}/s` : `${rate.toFixed(1)}/s`;
}

const KEEP = 12;
const MIN_SAMPLES = 6;

/** No ETA before this long, and no ETA before this share of the work has finished. */
const ETA_MIN_SECONDS = 10;
const ETA_MIN_FRACTION = 0.15;
/** Rate samples older than this many entries are dropped: a stage's first seconds are not its pace. */
const RATE_KEEP = 10;

/**
 * Remember one progress event for the ETA. `finish` is the engine's own guess (kept for the old stability
 * tests); `done`/`total`/`stage` are what the rate estimator reads. No ETA, or no progress, resets the history.
 */
export function pushEtaSample(history, nowMs, etaS, done, total, stage = '') {
  if (etaS == null || !Number.isFinite(etaS) || etaS < 0 || !(done > 0) || !(total > 0)) return [];
  const next = [...(history ?? []), { finish: nowMs + etaS * 1000, now: nowMs, done, total, stage: String(stage ?? '') }];
  return next.slice(-KEEP);
}

/**
 * The honest time left for a scan: null until it has watched the first max(10 s, 15 %) of the work, then the
 * remaining weighted work divided by the median of recent rates from the CURRENT stage. A stage change starts a
 * fresh rate window, so a slow stage's pace never leaks into a fast one, and a zero-progress pause is skipped.
 * The result is clamped to `2 x elapsed x remaining/done`: no estimate may claim the rest will take more than
 * twice as long as the work already done, per item. Pure; the caller supplies the clock.
 */
export function estimateEta(history, { now, startedAt, done, total, stage } = {}) {
  const nowMs = Number(now), started = Number(startedAt);
  const current = Number(done), whole = Number(total);
  if (!Number.isFinite(nowMs) || !Number.isFinite(started) || !(whole > 0) || !(current > 0)) return null;
  const elapsed = Math.max(0, (nowMs - started) / 1000);
  if (elapsed < ETA_MIN_SECONDS || current / whole < ETA_MIN_FRACTION) return null;
  const currentStage = String(stage ?? '');
  const samples = (Array.isArray(history) ? history : [])
    .filter((s) => s && Number.isFinite(s.now) && Number.isFinite(s.done) && s.now <= nowMs);
  const rates = [];
  for (let i = 1; i < samples.length; i += 1) {
    const a = samples[i - 1], b = samples[i];
    // Both ends of a rate must be the stage running now: the boundary sample belongs to the old stage.
    if (String(a.stage ?? '') !== currentStage || String(b.stage ?? '') !== currentStage) continue;
    const dt = (b.now - a.now) / 1000;
    const step = b.done - a.done;
    if (dt > 0 && step > 0) rates.push(step / dt);
  }
  if (rates.length < 2) return null;
  const rate = median(rates.slice(-RATE_KEEP));
  if (!(rate > 0)) return null;
  const remaining = Math.max(0, whole - current);
  const cap = 2 * elapsed * (remaining / current);
  return Math.max(0, Math.min(remaining / rate, cap));
}

/**
 * The count and the percent from the SAME weights. The engine's `overall` is weighted work units, so its
 * `done`/`total` and its `fraction` describe the same thing; the bar and the "x of y" cannot disagree. A payload
 * without `overall` falls back to plain frames, where done/total is already both. `percent` is recomputed from
 * the rounded pair so the printed count and the printed number always agree.
 */
export function overallCount(progress, stages) {
  const overall = progress?.overall;
  if (overall && Number.isFinite(overall.done) && Number.isFinite(overall.total) && overall.total > 0) {
    const done = Math.max(0, Math.round(overall.done));
    const total = Math.max(done, Math.round(overall.total));
    return { done, total, percent: percent(done, total), weighted: true };
  }
  const done = Math.max(0, Math.round(Number(progress?.done) || 0));
  const total = Math.max(done, Math.round(Number(progress?.total) || 0));
  return { done, total, percent: percent(done, total), weighted: false };
}

function median(xs) {
  const a = [...xs].sort((x, y) => x - y);
  const m = a.length >> 1;
  return a.length % 2 ? a[m] : (a[m - 1] + a[m]) / 2;
}

/**
 * True when at least 80% of the recent estimates agree with their median, within 60% of it (or 15 s). A
 * machine that slows down mid-scan drifts within that band, so a nearly-finished scan keeps showing a time;
 * an estimate that flips between very different answers does not.
 */
export function etaStable(history) {
  if (!Array.isArray(history) || history.length < MIN_SAMPLES) return false;
  const etas = history.map((h) => Math.max(0, (h.finish - h.now) / 1000));
  const m = median(etas);
  const tol = Math.max(15, m * 0.6);
  const agree = etas.filter((e) => Math.abs(e - m) <= tol).length;
  return agree / etas.length >= 0.8;
}

/** The smoothed time left in seconds: the median of the recent estimates, or null before there are samples. */
export function etaRemaining(history) {
  if (!Array.isArray(history) || history.length < 3) return null;
  const m = median(history.map((h) => Math.max(0, (h.finish - h.now) / 1000)));
  return Number.isFinite(m) ? Math.max(0, m) : null;
}

/** What the header says under "Time left": "estimating…" until the ETA is stable, then "about 2 min 05 s". */
export function etaLabel(etaS, stable) {
  if (etaS == null || !Number.isFinite(etaS) || !stable) return t('estimating…');
  if (etaS < 2) return t('almost done');
  return t('about {duration}', { duration: formatDuration(etaS) });
}

/** 0..100, never past 100 and never NaN. */
export function percent(done, total) {
  return total > 0 ? Math.max(0, Math.min(100, Math.round((done * 100) / total))) : 0;
}

/** The summary card's line: "3,061 frames · 412 bursts · 286 suggested keepers · 640 soft · 12 closed eyes". */
export function summaryLine(total, found) {
  const n = (v) => (v ?? 0).toLocaleString('en-US');
  const f = found ?? {};
  const parts = [
    total === 1 ? t('1 frame') : t('{n} frames', { n: n(total) }),
    f.bursts === 1 ? t('1 burst') : t('{n} bursts', { n: n(f.bursts) }),
    t('{n} suggested {keepers}', { n: n(f.keepers), keepers: tn('keeper', 'keepers', f.keepers) }),
    t('{n} soft', { n: n(f.soft) }),
  ];
  if ((f.closed_eyes ?? 0) > 0) parts.push(t('{n} closed {eyes}', { n: n(f.closed_eyes), eyes: tn('eye', 'eyes', f.closed_eyes) }));
  return parts.join(' · ');
}

/** Clamp a worker count into the pool's range, whole numbers only. */
export function clampWorkers(value, limit) {
  const n = Math.round(Number(value));
  if (!Number.isFinite(n)) return limit.current;
  return Math.min(limit.max, Math.max(limit.min, n));
}

/** Which settings key holds each pool, and what the pool does, for the worker panel. */
export const WORKER_POOLS = [
  { id: 'cull', key: 'workers', label: tx('Frames'), hint: tx('The pipeline: read to faces') },
  { id: 'detect', key: 'detect_workers', label: tx('Detector'), hint: tx('Subject detector sessions') },
  { id: 'preview', key: 'preview_workers', label: tx('Previews'), hint: tx('Previews and thumbnails') },
  { id: 'identify', key: 'analysis_workers', label: tx('Identify'), hint: tx('Vision model calls') },
];
