/* Compare shows 1, 2 or 4 photos. Two is the default and keeps its old rules: the left pane is the selected frame, the
   right pane is the one the arrow keys move. Four adds the next frames of the burst. Pure, so node --test can pin it. */
import { tx } from './i18n.mjs';

export const PANE_COUNTS = [1, 2, 4];
export const DEFAULT_PANES = 2;
export const parsePanes = (raw) => (PANE_COUNTS.includes(Number(raw)) ? Number(raw) : DEFAULT_PANES);

/**
 * The frame id for each pane, left to right. Pane 0 is the selected frame, pane 1 the right frame. A four-up fills the
 * other two from the burst in shooting order, skipping frames already shown. A right frame equal to the left one is
 * the same photo, so its slot is treated as empty and filled from the burst instead of drawn twice. A pane with
 * nothing to show is null in a two-up (it says so), and left out of a four-up.
 */
export function paneIds({ stackIds = [], leftId, rightId = null, count = DEFAULT_PANES }) {
  if (leftId == null) return [];
  if (count <= 1) return [leftId];
  const right = rightId == null || rightId === leftId ? null : rightId;
  const limit = count >= 4 ? 4 : 2;
  const shown = [leftId];
  const taken = new Set([leftId]);
  if (right != null) { shown.push(right); taken.add(right); }
  // Fill the empty slot, and the rest of a four-up, from the frames after the last pane shown, wrapping the burst.
  const start = right != null || stackIds.includes(leftId) ? right ?? leftId : null;
  const at = start == null ? -1 : stackIds.indexOf(start);
  const order = at < 0 ? stackIds : [...stackIds.slice(at + 1), ...stackIds.slice(0, at)];
  for (const id of order) {
    if (shown.length >= limit) break;
    if (!taken.has(id)) { shown.push(id); taken.add(id); }
  }
  while (shown.length < limit) shown.push(null);
  // A four-up drops every empty trailing pane; a two-up keeps its one empty slot so the pane can say so.
  if (limit >= 4) while (shown.length && shown[shown.length - 1] == null) shown.pop();
  return shown;
}

/** The focused pane, kept inside the panes that exist. */
export const clampFocus = (focus, panes) => Math.min(Math.max(0, focus), Math.max(0, panes - 1));

/**
 * The four states a frame can show, in the grid's own words: a frame picked by hand is a Keeper, the engine's
 * unaccepted best of a burst is a Suggested keeper, a rejection is Rejected, and the rest are Undecided.
 * Returns the state key (also the CSS class), or '' for no frame.
 */
export function keeperState(frame, { excluded = false, suggested = false } = {}) {
  if (!frame) return '';
  if (frame.picked) return 'keeper';
  if (excluded) return 'rejected';
  if (suggested) return 'suggested';
  return 'undecided';
}

const STATE_WORDS = {
  keeper: () => tx('Keeper'),
  suggested: () => tx('Suggested keeper'),
  rejected: () => tx('Rejected'),
  undecided: () => tx('Undecided'),
};

/** The words for the pane foot's state. `suggested` says the frame is in its burst's keeper set but not picked. */
export function paneState(frame, excluded, suggested = false) {
  const state = keeperState(frame, { excluded, suggested });
  return state ? STATE_WORDS[state]() : '';
}
