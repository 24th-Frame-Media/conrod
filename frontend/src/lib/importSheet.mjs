// The import sheet's plain wording: the primary button, the reason it cannot be
// pressed, and the one line that stands in for the open shoot checklist.
// Pure, so node --test can import it.

import { getLocale, listFormat, t } from './i18n.mjs';
import { albumSetting } from './album.mjs';

/** "Import 1 photo", "Import 1,284 photos", or plain "Import photos" before the count is known.
 *  @param {{ count?: number|null, scanning?: boolean }} [state] */
export function importActionLabel({ count = null, scanning = false } = {}) {
  if (scanning) return t('Add to queue');
  if (count == null || !Number.isFinite(count) || count <= 0) return t('Import photos');
  const n = Math.round(count);
  return n === 1 ? t('Import 1 photo') : t('Import {count} photos', { count: n.toLocaleString('en-GB') });
}

/** Why the primary is unavailable, in plain words; null when it can be pressed.
 *  @param {{ root?: string, busy?: boolean, gapOk?: boolean }} [state] */
export function importBlockedReason({ root = '', busy = false, gapOk = true } = {}) {
  if (busy) return t('Starting the import…');
  if (!gapOk) return t('Burst gap goes from 0.1 to 60 s.');
  if (!String(root).trim()) return t('Choose a folder to import.');
  return null;
}

/** A row's label as a sentence fragment: translated first, then tidied. Only
 *  English is lowercased and gets "&" spelled out; every other language keeps
 *  its own capitalisation. A parenthetical, such as "(from faces)", is dropped. */
const plain = (label) => {
  const word = t(label).replace(/\s*\(.*?\)\s*/g, ' ').trim();
  return getLocale() === 'en' ? word.toLowerCase().replace(/\s*&\s*/g, ' and ') : word;
};

/** One plain sentence for the collapsed checklist, built from the rows that are on. */
export function policySentence(summary) {
  if (!summary || !Array.isArray(summary.detects) || !Array.isArray(summary.reads)) return '';
  const on = (rows) => rows.filter((row) => row.on && !row.blocked).map((row) => plain(row.label));
  const looks = on(summary.detects);
  const reads = on(summary.reads);
  const parts = [];
  if (looks.length) parts.push(t('look for {items}', { items: listFormat(looks) }));
  if (reads.length) parts.push(t('read {items}', { items: listFormat(reads) }));
  if (summary.moments?.detect?.on) parts.push(t('spot moments'));
  if (!parts.length) return t('For {type}, Conrod will pick keepers.', { type: t(summary.label) });
  return t('For {type}, Conrod will {what}, and pick keepers.', { type: t(summary.label), what: listFormat(parts) });
}

/**
 * What a scan will write into the files while it runs. `autoApply` is the gate
 * the engine uses before it starts the write pass; `rating`, `label` and
 * `picks` are the three switches the import sheet offers as one tick box.
 * `colour` is the pick label's colour from Settings.
 */
export function writeTargets({ autoApply = true, rating = true, label = true, picks = true, colour = 'Blue' } = {}) {
  return { autoApply, rating, label, picks, colour: String(colour || 'Blue').toLowerCase() };
}

/**
 * The honest promise printed before a scan and after it finishes. It names
 * exactly what lands in the XMP sidecar, and says nothing is written when the
 * switches or the auto-apply gate are off. Translated here, so callers render
 * it directly instead of wrapping it in t().
 */
export function writePromise(options) {
  const { autoApply, rating, label, picks, colour } = writeTargets(options);
  if (!autoApply || (!rating && !label && !picks)) {
    return t('Conrod will not write anything to your files as it scans. Your RAW files are never changed.');
  }
  if (rating && label) {
    return t("Conrod will write a star rating and a {colour} pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.", { colour });
  }
  if (rating) {
    return t("Conrod will write a star rating into each file's XMP sidecar as it scans. Your RAW files are never changed.");
  }
  if (label) {
    return t("Conrod will write a {colour} pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.", { colour });
  }
  return t("Conrod will write a pick keyword into each file's XMP sidecar as it scans. Your RAW files are never changed.");
}

/** The same promise for an album that already exists, from its own settings then the global defaults. */
export function writePromiseFor(job, globals) {
  return writePromise({
    autoApply: albumSetting(job, 'auto_apply', globals) !== false,
    rating: albumSetting(job, 'write_rating', globals) !== false,
    label: albumSetting(job, 'write_label', globals) !== false,
    picks: albumSetting(job, 'mark_burst_picks', globals) !== false,
    colour: albumSetting(job, 'pick_label', globals) ?? 'Blue',
  });
}

/** The import sheet's one tick starts on only when the saved defaults would write all three. */
export function writesOnImport(settings = {}) {
  return settings.auto_apply !== false
    && settings.write_rating !== false
    && settings.write_label !== false
    && settings.mark_burst_picks !== false;
}
