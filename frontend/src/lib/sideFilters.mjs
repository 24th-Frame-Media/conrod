import { tx } from './i18n.mjs';
/* What the Review sidebar offers to filter by, and the counts behind each choice. Pure, so node --test can pin it. */

/**
 * The photo views, in the order the Show section lists them. `needsLook` is only offered where there are cars to read.
 * Keepers, Undecided and Rejected are a partition of the album: a frame is in exactly one of them. Keepers includes
 * the engine's suggested burst picks, as its label says, so Undecided does not count those again.
 */
export const SHOW_VIEWS = [
  { id: 'all', label: tx('All photos'), hint: tx('Every photo in this album') },
  { id: 'keepers', label: tx('Keepers (incl. suggested)'), hint: tx("Photos you kept, plus the engine's suggested pick in each burst. Undecided does not count either.") },
  { id: 'undecided', label: tx('Undecided'), hint: tx('No keeper, suggested pick or rejection yet') },
  { id: 'rejected', label: tx('Rejected'), hint: tx('Photos you rejected, or the engine culled') },
  { id: 'top3', label: tx('Top 3 per burst'), hint: tx('The three best-ranked frames of every burst') },
];
const NEEDS_LOOK = { id: 'needsLook', label: tx('Needs a look'), hint: tx('Photos with a vehicle that has no number or plate read, or a shaky group match') };

export function showOptions({ vehicleBrowse = false, current = 'all' } = {}) {
  return vehicleBrowse || current === 'needsLook' ? [...SHOW_VIEWS, NEEDS_LOOK] : SHOW_VIEWS;
}

/** Star chips: Any, 1+, 2+, 3+, 4+, and exactly 5. */
export const STAR_STEPS = [0, 1, 2, 3, 4, 5];
export const starLabel = (n) => (n === 0 ? 'Any' : n === 5 ? '5' : `${n}+`);

/** The five Lightroom colour labels, Conrod's keeper blue first. */
const LABEL_NAMES = { blue: tx('Blue'), red: tx('Red'), yellow: tx('Yellow'), green: tx('Green'), purple: tx('Purple') };
export const LABELS = ['blue', 'red', 'yellow', 'green', 'purple'];
export const labelName = (id) => LABEL_NAMES[id] ?? id.charAt(0).toUpperCase() + id.slice(1);

/** The colour a frame carries: the label read back from Lightroom, else the keeper colour Conrod writes for a keeper. */
export function frameLabel(frame, { keeper = false, pickLabel = null } = {}) {
  const read = typeof frame?.catalog_label === 'string' ? frame.catalog_label.trim().toLowerCase() : '';
  if (LABELS.includes(read)) return read;
  const pick = typeof pickLabel === 'string' ? pickLabel.trim().toLowerCase() : '';
  return keeper && LABELS.includes(pick) ? pick : null;
}

/** How many frames carry each colour. Only what the data says: a colour nobody set counts 0. */
export function labelCounts(frames, keepers, pickLabel) {
  const counts = Object.fromEntries(LABELS.map((l) => [l, 0]));
  for (const f of frames) {
    const label = frameLabel(f, { keeper: keepers?.has?.(f.id) ?? false, pickLabel });
    if (label) counts[label] += 1;
  }
  return counts;
}

/** One count per option, from a function that counts the frames an option would show. */
export const countOptions = (options, countFor) => Object.fromEntries(options.map((o) => [o, countFor(o)]));

/** The word for a facet value in its list. */
export function facetText(kind, value) {
  if (kind === 'number') return `#${value}`;
  if (kind === 'subject' || kind === 'moment') {
    const text = String(value).replace(/_/g, ' ');
    return text.charAt(0).toUpperCase() + text.slice(1);
  }
  return String(value);
}
