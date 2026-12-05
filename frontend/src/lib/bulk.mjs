/* The change list a bulk bar action sends for the frames the user selected. Pure, for node --test. */
import { capture } from './undo.mjs';

/** One change per frame, each carrying the same mark values. */
export function bulkChanges(ids, values) {
  return (ids ?? []).map((id) => ({ id, values: { ...values } }));
}

/** A bulk change list plus the restore values captured before the optimistic patch. */
export function bulkPlan(frames, ids, values) {
  const byId = new Map((frames ?? []).map((frame) => [frame.id, frame]));
  return bulkChanges(ids, values).map((change) => ({
    ...change,
    restore: capture(byId.get(change.id) ?? null, change.values),
  }));
}
