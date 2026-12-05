// Pure wording for the progress page (scan and identify): the photographer's names for each step,
// the one header sentence, the words under the status dot, and the time-left phrase.
// No engine or DOM here, so node --test can import it.
import { fmtNumber, t, tx } from './i18n.mjs';

/**
 * Each scan/ingest stage id as the page names it for a photographer. The ids are the engine's
 * (`read`…`pick`, `identify:*`); the words are the review's glossary. `done` is not a step, but
 * the header sentence uses it once the run has finished.
 */
export const STEP_NAMES = Object.freeze({
  read: tx('Reading photos'),
  detect: tx('Finding subjects'),
  sharpness: tx('Checking sharpness'),
  faces: tx('Finding faces'),
  'identify:ocr': tx('Reading numbers'),
  'identify:decision': tx('Spotting moments'),
  'identify:vision': tx('Naming subjects'),
  identify: tx('Naming subjects'),
  vision: tx('Naming subjects'),
  decider: tx('Spotting moments'),
  group: tx('Grouping bursts'),
  pick: tx('Picking keepers'),
  done: tx('All photos read'),
  starting: tx('Getting ready'),
});

/** The identify-only flow row uses its own node ids (identifyFlow's FLOW_NODES), so it gets its own names. */
export const IDENTIFY_STEP_NAMES = Object.freeze({
  load: tx('Opening photos'),
  crop: tx('Cropping each subject'),
  read: tx('Reading numbers'),
  vision: tx('Naming subjects'),
  decider: tx('Spotting moments'),
  'entry list': tx('Checking entries'),
  result: tx('Finished'),
});

/**
 * The strip lights the one stage the run is on. The engine can keep several stage counters moving at once
 * (frames overlap stages), so the strip cannot trust every stage's own state; it follows the header's stage
 * and marks the stages before it done, the stage after it pending. A finished run marks them all done.
 */
export function stepStripStates(steps, currentId) {
  const list = Array.isArray(steps) ? steps : [];
  if (currentId === 'done') return list.map((step) => (step.off ? step : { ...step, state: 'done' }));
  if (currentId === 'starting' || !currentId) return list.map((step) => (step.off ? step : { ...step, state: 'pending' }));
  const at = list.findIndex((step) => step.id === currentId);
  if (at < 0) return list;
  return list.map((step, i) => {
    if (step.off) return step;
    // A stage that failed or was skipped keeps that word: only the overlap of healthy stages is collapsed.
    if (step.state === 'failed' || step.state === 'skipped') return step;
    const state = i < at ? 'done' : i === at ? 'active' : 'pending';
    return step.state === state ? step : { ...step, state };
  });
}

const RUNNING = new Set(['scan', 'group', 'pick', 'vision', 'peaks']);

/**
 * The photographer's name for a stage or flow node, or '' when this page has no name for it.
 * `mode` is 'identify' for the standalone identification screen, otherwise the import screen.
 * The other map is the fallback, so the identify header can still name an `identify:*` stage.
 */
export function stepName(id, mode = 'import') {
  if (!id) return '';
  const key = String(id);
  const first = mode === 'identify' ? IDENTIFY_STEP_NAMES : STEP_NAMES;
  const second = mode === 'identify' ? STEP_NAMES : IDENTIFY_STEP_NAMES;
  return t(first[key] ?? first[key.toLowerCase()] ?? second[key] ?? second[key.toLowerCase()] ?? '');
}

/**
 * The steps strip's rows, from the page's own node list: every node but the trailing DONE card,
 * each carrying its photographer name and state. `mode` picks the identify-only names.
 */
export function photoSteps(nodes, mode = 'import') {
  return (Array.isArray(nodes) ? nodes : [])
    .filter((node) => node && node.id !== 'done')
    .map((node) => ({
      id: String(node.id),
      name: stepName(node.id, mode) || String(node.label ?? ''),
      state: node.state ?? 'pending',
      off: Boolean(node.off),
    }));
}

const num = (v) => fmtNumber(Math.max(0, Math.round(Number(v) || 0)));

/**
 * The header sentence: "<step> · <done> of <total> · <time left>", dropping the parts it does not have.
 * e.g. "Checking sharpness · 40 of 100 · about 2 min left".
 */
export function heroSentence({ step = '', done = 0, total = 0, left = '' } = {}) {
  const parts = [];
  if (step) parts.push(step);
  if (Number(total) > 0) parts.push(t('{done} of {total}', { done: num(done), total: num(total) }));
  if (left) parts.push(left);
  return parts.join(' · ');
}

/**
 * The line in the workers panel before any worker has a photo in hand: what the scan is doing instead,
 * with its count, e.g. "Reading photos · 120 of 1,284". `step` is the snapshot's stage id.
 */
export function waitingLine({ step = 'read', done = 0, total = 0 } = {}) {
  return heroSentence({ step: stepName(step) || STEP_NAMES.read, done, total });
}

/**
 * One calm line about where the photos are, shown only when that changes how they are read:
 * a hard drive or another computer is read one photo at a time. '' for a fast drive or no answer yet.
 */
export function driveNote(drive) {
  if (drive === 'slow') return t('Your photos are on a hard drive, so Conrod reads them one at a time to keep it steady.');
  if (drive === 'network') return t('Your photos are on another computer, so Conrod reads them one at a time.');
  return '';
}

/** The ETA line in photographer words: "about 2 min left", "almost done", "Working out time left". */
export function leftWords(label) {
  const text = String(label ?? '').trim();
  if (!text) return '';
  return text === 'estimating…' ? t('Working out time left') : text;
}

/** The word beside the status dot, in the same voice as the sentence. */
export function statusWord(phase, paused = false) {
  if (paused && RUNNING.has(phase) && phase !== 'starting') return t('Paused');
  switch (phase) {
    case 'starting': return t('Getting ready');
    case 'scan': return t('Scanning');
    case 'group':
    case 'pick':
    case 'vision':
    case 'peaks': return t('Working');
    case 'done': return t('Complete');
    case 'stopped': return t('Stopped');
    case 'error': return t('Failed');
    default: return t('Ready');
  }
}
