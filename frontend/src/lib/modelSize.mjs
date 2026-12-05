/*
 * The size choice of the built-in models, in the photographer's words: Best
 * quality or Smaller and faster, or Automatic (picks what fits the card). One
 * setting, `model_size`, for the Spotter and the Decider. The engine sends the
 * facts in `models_status.sizes` (see crates/conrod-engine/src/sizes.rs); every
 * answer below is pure so `node --test` checks it without a DOM.
 *
 * No jargon on screen: never a bit count, a file format or a precision name.
 */
import { t } from './i18n.mjs';
import { needsLine, packSizeWords, vramWords } from './aiCard.mjs';

export const SIZE_AUTO = 'auto';
/** Best first: the order a choice prefers them in, and the order they are listed. */
export const SIZES = ['best', 'small'];
/** The two models the choice applies to, by the engine's ids. */
export const SIZED_MODELS = ['spotter', 'decider'];

const arr = (value) => (Array.isArray(value) ? value : []);

/** The setting's value: `best`, `small`, else `auto` (missing or unknown words too). */
export function sizeChoice(settings) {
  const word = String((settings && settings.model_size) || '').trim().toLowerCase();
  return SIZES.includes(word) ? word : SIZE_AUTO;
}

/** The plain name of a choice. */
export function sizeName(size) {
  if (size === 'best') return t('Best quality');
  if (size === 'small') return t('Smaller and faster');
  return t('Automatic');
}

/** "Best quality (needs about 3.5 GB of video memory)": a size and what it asks of the card. */
export function sizeLabel(size, vramBytes) {
  const name = sizeName(size);
  const vram = Number(vramBytes) || 0;
  return vram > 0 ? t('{name} (needs about {size} of video memory)', { name, size: vramWords(vram) }) : name;
}

/** One model's option for a size, from the engine's `sizes.<model>.options`. */
export function sizeOption(model, size) {
  return arr(model && model.options).find((o) => o && o.size === size) || null;
}

/** The size this card holds, Best first: `best`, `small`, or null when neither fits.
 *  Unknown free memory (no card to ask) is Best, the same rule as the engine. */
export function recommendSize(freeBytes, options) {
  if (freeBytes == null || !Number.isFinite(Number(freeBytes))) return 'best';
  const free = Number(freeBytes);
  for (const size of SIZES) {
    const option = arr(options).find((o) => o && o.size === size);
    if (option && Number(option.vramBytes) <= free) return size;
  }
  return null;
}

/** The biggest need among the models for one size, so one choice can be judged
 *  for both ("needs about 4.3 GB" for Best when the Decider is the larger). */
export function largestNeed(models, size) {
  return arr(models).reduce((most, model) => {
    const option = sizeOption(model, size);
    return Math.max(most, Number(option && option.vramBytes) || 0);
  }, 0);
}

/** The size to recommend for this card when one choice covers both models. */
export function recommendForCard(freeBytes, models) {
  const options = SIZES.map((size) => ({ size, vramBytes: largestNeed(models, size) }))
    .filter((o) => o.vramBytes > 0);
  if (!options.length) return null;
  return recommendSize(freeBytes, options);
}

/** Which size a download fetches now: a fixed choice is that size, Automatic is
 *  what fits (null when nothing fits: the "not enough video memory" state). */
export function sizeToInstall(choice, model, freeBytes) {
  if (SIZES.includes(choice)) return choice;
  return recommendSize(freeBytes, model && model.options);
}

/** The install id the engine takes for one size (`install_models`). */
export function sizeRowId(modelId, size) {
  return `size:${modelId}:${size}`;
}

/** The ids a Download of one size sends: none when it is already on this PC. */
export function sizeDownloadIds(modelId, option) {
  if (!option || option.installed || !SIZES.includes(option.size)) return [];
  return [sizeRowId(modelId, option.size)];
}

/** What a download of this size fetches now: the other size may already have
 *  put a shared file on this PC, so it is the missing bytes, never the whole
 *  build again. */
export function sizeDownloadBytes(option) {
  if (!option) return 0;
  return Math.max(0, Number(option.missingBytes ?? option.downloadBytes) || 0);
}

/** What a download of this size costs now, in plain words. */
export function sizeDownloadWords(option) {
  if (!option) return '';
  if (option.installed) return t('On this PC');
  const bytes = sizeDownloadBytes(option);
  return bytes > 0 ? t('About {size} download', { size: packSizeWords(bytes) }) : '';
}

/** One size's card line: the download that will really be fetched, then what
 *  the card needs. One figure per card, from the engine's own missing bytes. */
export function sizeNeedsWords(option) {
  if (!option) return '';
  return needsLine('', {
    total_bytes: sizeDownloadBytes(option),
    vramBytes: option.vramBytes,
  });
}

/** Whether any download is running or waiting: the card's shared busy rule. */
export function sizesBusy({ install = null, queue = [] } = {}) {
  return Boolean(install && !install.error) || arr(queue).length > 0;
}

/**
 * One size of one model, as the card shows it. `state` is one of in-use,
 * installed, downloading, failed, missing, too-big; the buttons are Download
 * (or Try again), Use, and nothing while it downloads. A download is disabled
 * while any install runs, and when the card cannot hold the size.
 */
export function sizeRow(model, option, { choice = SIZE_AUTO, install = null, queue = [], recommended = null, active = true } = {}) {
  const size = option && option.size;
  const id = option && (option.progressId || sizeRowId((model && model.id) || '', size));
  const busy = sizesBusy({ install, queue });
  // `active` is the model's own switch (the Decider can be installed and off):
  // a row is "in use" only while that switch is on.
  const inUse = Boolean(active && option && option.installed && model && model.active === size);
  const base = {
    size, label: sizeLabel(size, option && option.vramBytes), download: sizeDownloadWords(option),
    selected: choice === size, recommended: recommended === size, inUse,
    pct: null, error: null,
    actions: { download: false, retry: false, use: false, disabled: false },
  };
  if (!option) return { ...base, state: 'missing' };
  if (install && install.id === id && install.error) {
    return { ...base, state: 'failed', error: String(install.error), actions: { ...base.actions, retry: true, disabled: busy } };
  }
  if (install && install.id === id) {
    const total = Number(install.total) || 0;
    const pct = total > 0 ? Math.max(0, Math.min(100, Math.round(((Number(install.done) || 0) / total) * 100))) : null;
    return { ...base, state: 'downloading', pct };
  }
  if (arr(queue).includes(id)) return { ...base, state: 'queued' };
  if (option.installed) {
    return { ...base, state: inUse ? 'in-use' : 'installed', actions: { ...base.actions, use: active && !inUse && choice !== size } };
  }
  if (option.fits === false) return { ...base, state: 'too-big' };
  return { ...base, state: 'missing', actions: { ...base.actions, download: true, disabled: busy } };
}

/** The plain word for a size row's state. */
export function sizeStateWord(row) {
  switch (row && row.state) {
    case 'in-use': return t('In use');
    case 'installed': return t('On this PC');
    case 'downloading': return row.pct == null ? t('Downloading') : t('Downloading {pct}%', { pct: row.pct });
    case 'queued': return t('Queued');
    case 'failed': return t('Download failed');
    case 'too-big': return t('Needs more video memory');
    default: return t('Not downloaded');
  }
}

/** The size the "Remove the other size" button frees: only when both sizes are
 *  on this PC, and never the one in use. Nothing is removed without it. */
export function otherSizeToRemove(model, { install = null, queue = [] } = {}) {
  const options = arr(model && model.options);
  const installed = options.filter((o) => o && o.installed).map((o) => o.size);
  if (installed.length < 2 || !SIZES.includes(model && model.active)) return null;
  const size = SIZES.find((s) => s !== model.active);
  const option = options.find((o) => o.size === size);
  const freed = Number(option && option.downloadBytes) || 0;
  return {
    size,
    label: t('Remove the other size'),
    hint: t('Frees about {size} of disk space. {name} stays.', { size: packSizeWords(freed), name: sizeName(model.active) }),
    disabled: sizesBusy({ install, queue }),
  };
}

/** The Automatic row: what it picks on this card, in plain words. */
export function autoRow(model, { choice = SIZE_AUTO, freeBytes = null } = {}) {
  const pick = model && SIZES.includes(model.active) ? model.active : sizeToInstall(SIZE_AUTO, model, freeBytes);
  const detail = pick
    ? t('Picks what fits this card. Here: {name}.', { name: sizeName(pick) })
    : t('Picks what fits this card. Neither size fits this card.');
  return { size: SIZE_AUTO, label: sizeName(SIZE_AUTO), detail, selected: choice === SIZE_AUTO };
}

/**
 * The wizard's two choices for this card, with one recommendation. Below the
 * Best need only Smaller is ready, and Best reads as needing more video memory.
 * `models` are the engine's `sizes.spotter` and `sizes.decider`.
 */
export function wizardSizeOptions(models, freeBytes, choice = SIZE_AUTO) {
  const recommended = recommendForCard(freeBytes, models);
  const known = freeBytes != null && Number.isFinite(Number(freeBytes));
  const picked = wizardSizeChoice(choice, models, freeBytes);
  return SIZES.map((size) => {
    const need = largestNeed(models, size);
    const ready = !known || need <= Number(freeBytes);
    return {
      size,
      label: sizeLabel(size, need),
      detail: ready
        ? (size === recommended && size === picked ? t('Recommended for your card') : '')
        : t('Needs more video memory than this card has free.'),
      ready,
      recommended: size === recommended && size === picked,
      selected: size === picked,
    };
  });
}

/** The radio the wizard preselects: the saved size when it still fits, else the
 *  free-memory recommendation. Automatic is resolved to the concrete size, so
 *  the recommendation always sits on the radio that is selected. */
export function wizardSizeChoice(choice, models, freeBytes) {
  const recommended = recommendForCard(freeBytes, models);
  if (SIZES.includes(choice)) {
    const known = freeBytes != null && Number.isFinite(Number(freeBytes));
    if (!known || largestNeed(models, choice) <= Number(freeBytes)) return choice;
  }
  return recommended ?? (SIZES.includes(choice) ? choice : SIZE_AUTO);
}

/**
 * The Settings card's three choices in order: Automatic, Best quality, Smaller
 * and faster. Unlike the wizard, Automatic stays its own selected row: the
 * radio follows the saved word exactly, and the recommendation is a tag on the
 * concrete size Automatic would pick. Labels carry the largest need of the two
 * models, the same figure the status line uses.
 */
export function simpleSizeOptions(models, freeBytes, choice = SIZE_AUTO) {
  const recommended = recommendForCard(freeBytes, models);
  const known = freeBytes != null && Number.isFinite(Number(freeBytes));
  const auto = {
    size: SIZE_AUTO,
    label: sizeName(SIZE_AUTO),
    detail: recommended
      ? t('Picks what fits this card. Here: {name}.', { name: sizeName(recommended) })
      : t('Picks what fits this card. Neither size fits this card.'),
    ready: true,
    recommended: false,
    selected: choice === SIZE_AUTO,
  };
  return [auto, ...SIZES.map((size) => {
    const need = largestNeed(models, size);
    const ready = !known || need <= Number(freeBytes);
    return {
      size,
      label: sizeLabel(size, need),
      detail: size === recommended
        ? t('Recommended for your card')
        : ready ? '' : t('Needs more video memory than this card has free.'),
      ready,
      recommended: size === recommended,
      selected: choice === size,
    };
  })];
}

/** The settings patch for a choice. */
export function setSize(size) {
  return { model_size: SIZES.includes(size) ? size : SIZE_AUTO };
}
