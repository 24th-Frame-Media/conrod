// Pure words for when the vision model is not asked: the identify screen's header, the VISION node and the worker cards,
// plus the album's own vision switch. The engine sends `model: null` and a `vision_off_reason` instead of a model name.

import { t, tx } from './i18n.mjs';
/** Why vision is off: the album chose it, Settings has it off, no service is switched on, or this shoot type has nothing to ask. */
export const VISION_OFF_REASONS = ['album', 'settings', 'no_service', 'lanes'];

/** The reason an identify snapshot carries, or null when vision is on (or the snapshot predates the field). */
export function visionOffReason(live) {
  const reason = live?.vision_off_reason;
  return VISION_OFF_REASONS.includes(reason) ? reason : null;
}

/**
 * A vision model as a photographer reads it: a friendly name (`Qwen3-VL`), not the file or tag (`qwen3-vl:8b-instruct-q4_K_M`).
 * Unknown names keep their base name with provider suffix and tag stripped.
 */
export function visionModelWords(model) {
  const raw = String(model ?? '').trim();
  if (!raw) return '';
  const base = raw.replace(/\s+via\s+.+$/i, '').trim();
  return /qwen3[-.]?vl/i.test(base) ? 'Qwen3-VL'
    : /qwen2\.5vl/i.test(base) ? 'Qwen2.5-VL'
      : /qwen/i.test(base) ? 'Qwen'
        : base.replace(/:[^/]+$/, '') || base;
}

const HEADER = {
  album: tx('vision model off for this album'),
  settings: tx('vision model off in Settings'),
  no_service: tx('no vision service set up'),
  lanes: tx('this type of shoot does not ask the vision model'),
};

/** The header's line while a run goes on without vision. */
export function visionHeader(reason) {
  return t('Reading plates and numbers: {reason}', { reason: HEADER[reason] ?? HEADER.album });
}

const NODE = { album: tx('off for this album'), settings: tx('off in Settings'), no_service: tx('no service set up'), lanes: tx('not used here') };

/** The VISION node's subtitle when vision is off. */
export function visionNodeSub(reason) {
  return NODE[reason] ?? NODE.album;
}

const WHY = {
  album: tx('You turned vision off for this album, so Conrod reads plates and numbers only. Details, colour and team stay blank.'),
  settings: tx('Vision is switched off in Settings, so Conrod reads plates and numbers only. Details, colour and team stay blank.'),
  no_service: tx('No vision service is switched on in Settings, so Conrod reads plates and numbers only. Details, colour and team stay blank.'),
  lanes: tx('This type of shoot has nothing to ask the vision model.'),
};

/** What a vision worker's card says in place of "Make not read" and the prompt: `{ title, why, action }`, with the button, if any. */
export function visionLaneWords(reason) {
  const action = reason === 'album' || reason === 'settings'
    ? { id: 'album', label: tx('Turn vision on for this album') }
    : reason === 'no_service' ? { id: 'service', label: tx('Set up a vision service') } : null;
  return { title: tx('Vision off'), why: WHY[reason] ?? WHY.album, action };
}

/**
 * The album's own vision choice from its stored settings: true or false when it set one, null while it follows the
 * Settings switch. (`albumSetting` cannot tell: it would answer with the global one.)
 */
export function albumVisionChoice(job) {
  let stored;
  try { stored = job?.settings_json ? JSON.parse(job.settings_json) : null; } catch { stored = null; }
  if (!stored || typeof stored !== 'object' || stored.vlm_inherit == null) return null;
  return typeof stored.use_vlm === 'boolean' ? stored.use_vlm : null;
}

/** Whether vision runs for an album: its own choice, else the Settings switch. */
export function albumVisionOn(job, globals) {
  const own = albumVisionChoice(job);
  return own ?? globals?.use_vlm !== false;
}

/** The album switch's caption for its own choice (true, false, or null to follow Settings): what it does now, and where that comes from. */
export function albumVisionHint(own, globals) {
  const model = String(globals?.vlm_services?.find?.((s) => s.enabled)?.model || globals?.vlm_model || '').trim();
  if (own === true) return globals?.use_vlm === false ? t('On for this album, although it is off in Settings.') : t('On for this album.');
  if (own === false) return t('Off for this album. Conrod reads plates and numbers only.');
  return globals?.use_vlm === false ? t('Off in Settings, so off here. Switch it on to use it for this album only.') : model ? t('Follows Settings: on, using {model}.', { model }) : t('Follows Settings: on.');
}

/** The choice a ticked or cleared switch means: the same as Settings is no choice (null), anything else is the album's own. */
export function nextAlbumVision(checked, globalOn) {
  return checked === globalOn ? null : checked;
}
