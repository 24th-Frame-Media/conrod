// The import sheet's plain wording: the primary button, the reason it cannot be
// pressed, and the one line that stands in for the open shoot checklist.
// Pure, so node --test can import it.

/** "Import 1 photo", "Import 1,284 photos", or plain "Import photos" before the count is known.
 *  @param {{ count?: number|null, scanning?: boolean }} [state] */
export function importActionLabel({ count = null, scanning = false } = {}) {
  if (scanning) return 'Add to queue';
  if (count == null || !Number.isFinite(count) || count <= 0) return 'Import photos';
  const n = Math.round(count);
  return n === 1 ? 'Import 1 photo' : `Import ${n.toLocaleString('en-GB')} photos`;
}

/** Why the primary is unavailable, in plain words; null when it can be pressed.
 *  @param {{ root?: string, busy?: boolean, gapOk?: boolean }} [state] */
export function importBlockedReason({ root = '', busy = false, gapOk = true } = {}) {
  if (busy) return 'Starting the import…';
  if (!gapOk) return 'Burst gap must be between 0.1 and 60 seconds.';
  if (!String(root).trim()) return 'Choose a folder to import.';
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
  if (!parts.length) return `For ${summary.label}, Conrod will pick keepers.`;
  return `For ${summary.label}, Conrod will ${list(parts)}, and pick keepers.`;
}
