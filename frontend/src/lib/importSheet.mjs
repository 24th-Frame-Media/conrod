// The import sheet's plain wording: the primary button, the reason it cannot be
// pressed, and the one line that stands in for the open shoot checklist.
// Pure, so node --test can import it.

import { t } from './i18n.mjs';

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

const list = (items) => (items.length < 2 ? items.join('') : `${items.slice(0, -1).join(', ')} and ${items[items.length - 1]}`);
const plain = (label) => String(label).toLowerCase().replace(/\s*&\s*/g, ' and ').replace(/\s*\(.*?\)\s*/g, ' ').trim();

/** One plain sentence for the collapsed checklist, built from the rows that are on. */
export function policySentence(summary) {
  if (!summary || !Array.isArray(summary.detects) || !Array.isArray(summary.reads)) return '';
  const on = (rows) => rows.filter((row) => row.on && !row.blocked).map((row) => plain(row.label));
  const looks = on(summary.detects);
  const reads = on(summary.reads);
  const parts = [];
  if (looks.length) parts.push(`look for ${list(looks)}`);
  if (reads.length) parts.push(`read ${list(reads)}`);
  if (summary.moments?.detect?.on) parts.push('spot moments');
  if (!parts.length) return t('For {type}, Conrod will pick keepers.', { type: t(summary.label) });
  return t('For {type}, Conrod will {what}, and pick keepers.', { type: t(summary.label), what: list(parts) });
}
