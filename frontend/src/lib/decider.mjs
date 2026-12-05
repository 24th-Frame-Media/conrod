// Pure logic for the decision model's two surfaces: the DECIDER node of the ingest flowchart (and its lane) and the
// Settings card. The engine fills `DeciderLive` / `DeciderStatus`; see crates/conrod-engine/src/decider.rs.
import { t, tx } from './i18n.mjs';

/** States in which the model cannot run on this machine as things stand: the node is drawn dimmed. */
const UNAVAILABLE = new Set(['off', 'not_installed', 'installing', 'no_gpu', 'no_vram']);

const WORDS = {
  off: tx('off'), not_installed: tx('not downloaded'), installing: tx('installing'), no_gpu: tx('no GPU'), no_vram: tx('low VRAM'),
  ready: tx('ready'), loading: tx('loading'), running: tx('deciding'), error: tx('error'),
};

/** The short word for a state, as the node's subline. */
export function deciderWord(state) {
  return WORDS[state] ?? 'off';
}

/** Does the decision model have anything to show in the workers grid: it is awake, or it answered something. */
export function deciderActive(live) {
  if (!live) return false;
  return live.state === 'running' || live.state === 'loading' || live.busy > 0 || live.recent.length > 0 || live.current != null;
}

/** A decision model feed with nothing in flight: a finished run never shows "1 live". */
export function settleDecider(live) {
  if (!live) return live ?? null;
  const awake = live.state === 'running' || live.state === 'loading';
  return { ...live, busy: 0, queued: 0, current: null, state: awake ? 'ready' : live.state };
}

/**
 * The decision model's feed for ONE album. `decider-progress` is a single global
 * slot with no job id, so it can only describe the run that is happening now:
 *  - the identify snapshot of this album carries its own copy, which always wins;
 *  - a global event belongs to this album only when the event names it, or (older
 *    engines send no job id) when this album is the one running (its scan is the
 *    active job, or its identify operation is in flight). Album B never shows
 *    album A's lane;
 *  - once this album's run has ended nothing in the feed is live any more.
 */
export function deciderForJob({ perJob = null, global = null, jobId = null, activeJob = null, identifying = false, ended = false } = {}) {
  let live = null;
  if (perJob) live = perJob;
  else if (global) {
    const named = global.job_id ?? null;
    if (named != null) live = named === jobId ? global : null;
    else if (jobId != null && (identifying || activeJob === jobId)) live = global;
  }
  return ended ? settleDecider(live) : live;
}

/** "420 ms" under a second, "1.3 s" above; '' for nothing. */
export function msWords(ms) {
  if (ms == null || !Number.isFinite(ms)) return '';
  return ms < 1000 ? `${Math.round(ms)} ms` : `${(ms / 1000).toFixed(1)} s`;
}

/**
 * The DECIDER node of the flowchart, in the shape of the other nodes (see ingest.mjs `scanNode`).
 *
 * `serving` is the cloud decision service actually doing the moments job; when set, the node
 * names it instead of the local model's install state (see identifyFlow.mjs `deciderStepNode`).
 *
 * `phase` is the identify run's run-level phase: the tick waits for it to finish, so a lane that is
 * between frames — or still comparing bursts — never checks off early.
 */
export function deciderNode(live, serving = null, phase = null) {
  const cloud = Boolean(serving);
  const state = live?.state ?? 'off';
  const busy = (live?.busy ?? 0) > 0 || state === 'loading' || state === 'running';
  const answered = live?.done ?? 0;
  const off = !cloud && UNAVAILABLE.has(state) && !busy && answered === 0;
  // The box says what the model is for; the file and speed live in the meta line and the tooltip.
  const sub = cloud ? serving : off ? `Moments · ${deciderWord(state)}` : 'Moments';
  const frames = answered > 0 || busy ? `${answered.toLocaleString('en-GB')} frames` : '';
  const failed = live?.errors > 0 ? `${live.errors.toLocaleString('en-GB')} failed` : '';
  const meta = off ? '' : [frames, failed, live?.avg_ms ? msWords(live.avg_ms) : ''].filter(Boolean).join(' · ');
  const title = cloud ? serving : [sub, live?.message, live?.device, live?.model].filter(Boolean).join(' · ');
  const run = phase && typeof phase === 'object' && (phase.name === 'moments' || phase.name === 'peaks') ? phase : null;
  // A phase the run never finished (stopped, or failed) must not pulse forever:
  // the node stays pending until the run is continued.
  const tick = run ? (run.state === 'done' ? 'done' : run.state === 'stopped' ? 'pending' : 'active') : busy ? 'active' : answered > 0 ? 'done' : 'pending';
  return {
    id: 'decider', number: '', label: tx('Decider'), sub, meta, title,
    state: tick, off, filter: 'decider',
  };
}

/** A probability as "87%"; under 1% as "<1%". */
export function percent(p) {
  const v = Math.max(0, Math.min(1, Number(p) || 0)) * 100;
  return v > 0 && v < 1 ? '<1%' : `${Math.round(v)}%`;
}

/** The tone of an answer's bar: a confident one is good, a coin toss is neutral. */
export function barTone(p) {
  return p >= 0.8 ? 'good' : p >= 0.6 ? 'warn' : 'none';
}

/** Bytes as "5.9 GB" / "640 MB". */
export function sizeWords(bytes) {
  const b = Number(bytes) || 0;
  return b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`;
}

/** The settings card's headline: tone, title and detail for a status. */
export function statusLine(status) {
  if (!status) return { tone: 'idle', title: t('Checking…'), detail: '' };
  const gpu = status.gpu;
  switch (status.state) {
    case 'no_gpu': return { tone: 'bad', title: t('Not on this PC'), detail: status.message };
    case 'no_vram': return { tone: 'bad', title: t('Not enough graphics memory'), detail: status.message };
    case 'error': return { tone: 'bad', title: t('Failed'), detail: status.message };
    case 'installing': {
      const pct = status.install && status.install.total > 0 ? Math.round((status.install.done / status.install.total) * 100) : 0;
      return { tone: 'warn', title: t('Installing… {percent}%', { percent: pct }), detail: status.install ? t('{done} of {total}', { done: sizeWords(status.install.done), total: sizeWords(status.install.total) }) : '' };
    }
    case 'not_installed': return { tone: 'idle', title: t('Not downloaded'), detail: t('{size} to download', { size: sizeWords(status.download_bytes) }) };
    case 'off': return { tone: 'idle', title: t('Off'), detail: status.installed ? t('Installed. Turn it on below.') : t('Download it, then turn it on.') };
    default: return { tone: 'ok', title: status.state === 'running' ? t('Running') : t('Ready'), detail: gpu?.name ?? '' };
  }
}

/** Can the Install button be offered: something is missing, nothing is installing, and the GPU can hold it. */
export function canInstall(status) {
  if (!status) return false;
  if (status.state === 'no_gpu' || status.state === 'no_vram' || status.state === 'installing') return false;
  return Boolean(status.needs_install);
}