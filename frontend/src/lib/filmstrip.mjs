/* What the bottom filmstrip shows: the current burst, and a few bursts either side of it. Pure, so node --test can pin it. */

/** The slice of bursts to draw: from `before` bursts back to `after` ahead, kept inside the list. */
export function burstWindow(count, index, before = 2, after = 3) {
  if (count <= 0) return { from: 0, to: 0 };
  const at = Math.min(count - 1, Math.max(0, index));
  return { from: Math.max(0, at - before), to: Math.min(count, at + after + 1) };
}

/** "Burst 1 · 5 frames · 1 keeper": the head line over the current burst. */
export function burstHead({ burst, frames, keepers }) {
  const n = frames === 1 ? '1 frame' : `${frames.toLocaleString()} frames`;
  const k = keepers === 0 ? 'No keeper' : keepers === 1 ? '1 keeper' : `${keepers} keepers`;
  return `Burst ${burst.toLocaleString()} · ${n}${frames > 1 ? ` · ${k}` : ''}`;
}

/** Where the filmstrip scrolls to keep a thumb in view: null when it is already fully showing. */
export function scrollToShow(left, width, viewLeft, viewWidth, margin = 8) {
  if (left < viewLeft) return Math.max(0, left - margin);
  if (left + width > viewLeft + viewWidth) return left + width - viewWidth + margin;
  return null;
}
