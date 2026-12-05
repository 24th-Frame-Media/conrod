/* Undo and redo for culling decisions. Pure, so node --test can import it. */

/**
 * The values that put a frame back the way it was, for only the keys the change touched:
 * stars go back to the manual rating (or none), reject and pick to their flags.
 */
export function capture(frame, values) {
  const restore = {};
  if ('stars' in values) restore.stars = frame?.manual_stars ?? null;
  if ('rejected' in values) restore.rejected = Boolean(frame?.rejected);
  if ('picked' in values) restore.picked = Boolean(frame?.picked);
  return restore;
}

/** How many decisions one visit can step back through. A cull of 300 frames must fit; 500 costs little memory. */
export const UNDO_LIMIT = 500;

/** True when the history is full, so the next decision makes the oldest one un-undoable. */
export function atLimit(past, limit = UNDO_LIMIT) {
  return (past?.length ?? 0) >= limit;
}

/** Keep at most `limit` entries; the newest is last. At the cap the oldest decision is dropped, never the newest. */
export function record(past, entry, limit = UNDO_LIMIT) {
  const next = [...(past ?? []), entry];
  return next.length > limit ? next.slice(next.length - limit) : next;
}

/**
 * One undo step for several frames at once. `group` names the batch, so the
 * whole bulk action comes back with one Ctrl+Z instead of one step per frame.
 */
export function recordBatch(past, changes, { id, group = null, limit = UNDO_LIMIT } = {}) {
  const list = changes ?? [];
  if (!list.length) return past ?? [];
  return record(past, { id: id ?? list[0].id, group, changes: list }, limit);
}

/** Take the newest entry off `past` and park it on `future` for redo. */
export function undo(past, future) {
  if (!past?.length) return null;
  const entry = past[past.length - 1];
  return { entry, past: past.slice(0, -1), future: record(future, entry) };
}

/** Put the newest undone entry back, for both lists. */
export function redo(past, future) {
  if (!future?.length) return null;
  const entry = future[future.length - 1];
  return { entry, past: record(past, entry), future: future.slice(0, -1) };
}
