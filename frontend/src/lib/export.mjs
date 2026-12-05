/* The export sheet's numbers. Pure, so node --test can import it. */

/** What the album holds, in the words the export sheet shows above the write. */
import { t } from './i18n.mjs';
export function exportSummary(frames, keeperIds) {
  const list = Array.isArray(frames) ? frames : [];
  const keepers = keeperIds instanceof Set ? keeperIds : new Set(keeperIds ?? []);
  let keeper = 0;
  let rejected = 0;
  let undecided = 0;
  for (const f of list) {
    if (keepers.has(f.id)) keeper += 1;
    else if (f.rejected) rejected += 1;
    else undecided += 1;
  }
  return { total: list.length, keepers: keeper, rejected, undecided };
}

/**
 * The line above the buttons: what actually lands in the files. Stars and labels follow the settings;
 * the sheet only promises what the writer always does.
 */
export function exportLine(summary) {
  const n = (v) => (v ?? 0).toLocaleString('en-US');
  return t('{photos} photos · {keepers} keepers · {rejected} rejected · {undecided} undecided', { photos: n(summary.total), keepers: n(summary.keepers), rejected: n(summary.rejected), undecided: n(summary.undecided) });
}

/**
 * What the writer actually does with each kind of frame, in one line. Undecided frames are
 * not skipped: every finished frame gets its measured stars and colour label, and only
 * keepers and hand picks carry a Pick.
 */
export function exportRule() {
  return t('Keepers get their stars and a Pick. Rejected frames are marked Reject. Undecided frames keep their measured stars and colour label.');
}
