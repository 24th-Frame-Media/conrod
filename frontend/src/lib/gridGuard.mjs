/**
 * Whether the review grid can take pointer or key input. A loading album has
 * no trustworthy frame list yet: cards under the overlay may be stale, and a
 * key aimed at a guessed frame must not decide anything. A grid with no visible
 * frame has nothing to act on either.
 */
export function canUseGrid(input) {
  if (!input) return false;
  const { loading = false, frames = [] } = input;
  return loading !== true && Array.isArray(frames) && frames.length > 0;
}
