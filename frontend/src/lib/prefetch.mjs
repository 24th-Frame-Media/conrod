/* Which previews to warm when the frame changes. Pure, so node --test can pin the answer: the frames are the ones
   the arrows walk, nearest first, three ahead and three behind, and never one that is already on disk. */

/** The most frames warmed on each side of the current one. */
export const PREFETCH_RADIUS = 3;

/**
 * Frame ids to pull ahead of the arrows: other panes first (they are on screen already), then the next
 * `radius` frames, then the previous `radius`. `order` is the strip in shooting order, `cached` the ids whose
 * preview is already local, and `also` extra ids such as a compare pane's. A missing current frame or a zero
 * radius warms nothing.
 */
export function prefetchIds(order, currentId, { radius = PREFETCH_RADIUS, cached = new Set(), also = [] } = {}) {
  if (currentId == null || radius <= 0) return [];
  const at = order.indexOf(currentId);
  if (at < 0) return [];
  const out = [];
  const take = (id) => {
    if (id == null || id === currentId || cached.has(id) || out.includes(id)) return;
    out.push(id);
  };
  also.forEach(take);
  for (let step = 1; step <= radius; step += 1) take(order[at + step]);
  for (let step = 1; step <= radius; step += 1) take(order[at - step]);
  return out;
}
