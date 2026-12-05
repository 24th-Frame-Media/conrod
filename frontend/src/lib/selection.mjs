/* Multi-select for the Review grid. Pure, so node --test can import it. */
import { tn } from './i18n.mjs';

/** Add one frame, or remove it when already picked. */
export function toggleId(selected, id) {
  const next = new Set(selected ?? []);
  if (next.has(id)) next.delete(id);
  else next.add(id);
  return next;
}

/** Every id between the anchor and the target, in the grid's own order; an unknown end yields just that end. */
export function rangeIds(ids, anchor, target) {
  const list = ids ?? [];
  const from = list.indexOf(anchor);
  const to = list.indexOf(target);
  if (to < 0) return [];
  if (from < 0) return [target];
  const lo = Math.min(from, to);
  const hi = Math.max(from, to);
  return list.slice(lo, hi + 1);
}

/** Shift+click: add the range to what is already picked, never drop anything. */
export function addRange(selected, ids, anchor, target) {
  const next = new Set(selected ?? []);
  for (const id of rangeIds(ids, anchor, target)) next.add(id);
  return next;
}

/** Select every frame in the current filter. */
export function selectAll(ids) {
  return new Set(ids ?? []);
}

/** No frames picked. */
export function clearSelection() {
  return new Set();
}

/**
 * Drop ids the current filter no longer shows. Returns the same set when nothing
 * changed, so a React effect can skip its update.
 */
export function pruneSelection(selected, ids) {
  const current = selected ?? new Set();
  if (!current.size) return current;
  const visible = ids instanceof Set ? ids : new Set(ids ?? []);
  let changed = false;
  const next = new Set();
  for (const id of current) {
    if (visible.has(id)) next.add(id);
    else changed = true;
  }
  return changed ? next : current;
}

/** The bulk bar's count, pluralised through the active catalog. */
export function selectionCountLabel(n) {
  return tn('1 photo selected', '{n} photos selected', n, { n });
}
