// One readiness model for the whole app: the health badge, its popover and Library's Setup card
// all read these helpers. A model row's `file` is "vlm" when it is a vision service (Ollama,
// OpenRouter, …), not a file Library's "Install missing" can fetch.
import { t, tx } from './i18n.mjs';

const VISION = 'vlm';

/** Group the engine's model rows by what can be done about them. */
export function modelGroups(models = []) {
  const local = [];
  const optional = [];
  const vision = [];
  for (const model of models ?? []) {
    if (model?.file === VISION) vision.push(model);
    else if (model?.optional) optional.push(model);
    else local.push(model);
  }
  return { local, optional, vision };
}

/** The rows Library's "Install missing" may fetch: Conrod's own required models, never a vision service. */
export function installableModels(models = []) {
  return modelGroups(models).local.filter((model) => !model.ready);
}

/** A row's short state word, in the same words everywhere. */
export function modelWord(model) {
  if (model?.file === VISION && /disabled in settings/i.test(model.detail ?? '')) return t('Off in Settings');
  if (model?.ready) return t('Ready');
  if (model?.optional) return t('Optional');
  if (model?.file === VISION) return t('Unavailable');
  return t('Not downloaded');
}

/** The task label without its album suffix, as the title bar has always shown it. */
export function workLabel(label = '') {
  if (label.startsWith('Identifying')) return t('Identifying');
  if (label.startsWith('Grouping')) return t('Grouping');
  if (label.startsWith('Culling')) return t('Culling');
  if (label.startsWith('Loading')) return t('Loading');
  // Tolerate a stray U+00C2 before the middle dot: a double-encoded separator
  // (\u00c2\u00b7) once shipped in task labels and must not leak into the badge.
  return label.replace(/\s*(?:\u00c2?\u00b7|\u2013|-)\s*album\s+\d+$/i, '');
}

const visionDetail = (rows) => {
  const off = rows.find((row) => /disabled in settings/i.test(row.detail ?? ''));
  if (off) return t('Vision is switched off in Settings; Conrod reads plates and numbers only.');
  const missing = rows.find((row) => !row.ready);
  return missing?.detail ? t('Photo reading is not working: {reason}', { reason: missing.detail }) : t('Nothing is set up to read photos.');
};

/** The task labels the engine uses for a per-file XMP write: that failure belongs to its album, not setup. */
const FILE_WRITE_TASK = /^(Writing metadata|Applying stars and picks)\b/i;

/** A failed per-file write task: stars or a label for one frame could not be written. */
export function isFileWriteFailure(task) {
  return task?.state === 'failed' && FILE_WRITE_TASK.test(task.label ?? '');
}

const SKIPPED_TASK = /^Skipped\b/i;

/** A per-file failure belongs to its album: an unreadable photo or a failed XMP write
 *  must not paint the whole app red after the album is forgotten. */
export function isPerFileFailure(task) {
  return isFileWriteFailure(task) || (task?.state === 'failed' && SKIPPED_TASK.test(task.label ?? ''));
}

/**
 * `{ tone, label, detail }`: task state first (Running, Paused, Error), then setup. Missing
 * required models are "Setup needed"; a vision service that is off or down is the amber
 * "Ready · photos not read". Optional models never change the badge. A per-file XMP write
 * failure is not a setup failure and not a run-wide failure: it stays on the album's row.
 */
export function healthStatus({ tasks = [], models = [] } = {}) {
  // A running scan outranks a parked stage: a paused identify queue must not
  // make the whole app badge say Paused while photos are being read.
  const active = (tasks ?? []).find((task) => task.state === 'running')
    ?? (tasks ?? []).find((task) => task.state === 'paused');
  if (active) {
    return {
      tone: active.state === 'paused' ? 'warn' : 'busy',
      label: active.state === 'paused' ? 'Paused' : workLabel(active.label),
      detail: active.detail || active.error || '',
    };
  }
  const failed = (tasks ?? []).find((task) => task.state === 'failed' && !isPerFileFailure(task));
  if (failed) return { tone: 'error', label: tx('Failed'), detail: failed.error || failed.label || '' };

  const groups = modelGroups(models);
  const missing = groups.local.filter((model) => !model.ready);
  if (missing.length) {
    return {
      tone: 'warn',
      label: tx('Setup needed'),
      detail: `${missing.length} of ${groups.local.length} models are not downloaded yet. Get them from Library, Setup.`,
    };
  }
  const visionOff = groups.vision.length > 0 && !groups.vision.some((model) => model.ready && !/disabled in settings/i.test(model.detail ?? ''));
  if (visionOff) return { tone: 'warn', label: tx('Ready · photos not read'), detail: visionDetail(groups.vision) };
  return { tone: 'ok', label: tx('Ready'), detail: '' };
}
