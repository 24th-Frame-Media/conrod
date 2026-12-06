// What a judge saw in a frame (the engine stores it as JSON on the image), split the way ranking splits it:
// a moment that reaches the album's threshold is sure and may lift the frame; below it, down to 0.5, it is
// only a "maybe". Pure, so node --test can import it.
import { t } from './i18n.mjs';

export const DEFAULT_THRESHOLD = 0.85;
export const MAYBE_FLOOR = 0.5;

/** The stored verdict, or an empty one for anything unreadable. */
export function parseVerdict(stored) {
  const empty = { backend: '', readings: [], strength: null, peak: null };
  if (typeof stored !== 'string' || !stored) return empty;
  try {
    const v = JSON.parse(stored);
    if (!v || typeof v !== 'object') return empty;
    const readings = Array.isArray(v.readings)
      ? v.readings.filter((r) => r && typeof r.tag === 'string' && Number.isFinite(r.p)).map((r) => ({ tag: r.tag, p: r.p, calibrated: Boolean(r.calibrated) }))
      : [];
    return { backend: String(v.backend ?? ''), readings, strength: Number.isFinite(v.strength) ? v.strength : null, peak: Number.isFinite(v.peak) ? v.peak : null };
  } catch { return empty; }
}

/** A threshold the engine would accept: 0.5 to 1, else the default. */
export function thresholdOf(value) {
  const n = Number(value);
  return Number.isFinite(n) && n >= MAYBE_FLOOR && n <= 1 ? n : DEFAULT_THRESHOLD;
}

/** The tag's plain name: the preset's label when it has one, else the tag made readable. */
export function labelOf(tag, vocabulary = []) {
  const known = vocabulary.find((m) => m.key === tag);
  if (known) return known.label;
  const words = String(tag).replace(/_/g, ' ');
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/** Sure moments, maybes, and the peak flag of one frame. `judged` separates a frame
 *  nobody asked about (moments null or unreadable) from one a judge answered with
 *  no moment at all (backend saved, no readings). */
export function momentsOf(stored, vocabulary = [], threshold = DEFAULT_THRESHOLD) {
  const verdict = parseVerdict(stored);
  const bar = thresholdOf(threshold);
  const shape = (r) => ({ tag: r.tag, label: labelOf(r.tag, vocabulary), p: r.p, calibrated: r.calibrated });
  const sorted = [...verdict.readings].sort((a, b) => b.p - a.p);
  const sure = sorted.filter((r) => r.p >= bar).map(shape);
  const maybe = sorted.filter((r) => r.p >= MAYBE_FLOOR && r.p < bar).map(shape);
  const judged = verdict.backend !== '';
  return {
    sure,
    maybe,
    peak: verdict.peak != null,
    backend: verdict.backend,
    judged,
    none: judged && sure.length === 0 && maybe.length === 0 && verdict.peak == null,
  };
}

/** Why a frame ranks higher, in the photographer's words, or '' when no moment raises it. `rankOn` is the album's switch;
 *  a tag the album ranks on is preferred, but a confident tag outside the request list still lifts: a meet album
 *  ranks on both vehicle vocabularies while its request list is only the album preset's own, so a car-meet frame
 *  lifted by `bike_detail` must still explain itself. */
export function liftNote(stored, vocabulary, threshold, rankOn) {
  if (!rankOn) return '';
  const { sure, peak } = momentsOf(stored, vocabulary, threshold);
  const weightOf = (tag) => vocabulary.find((v) => v.key === tag)?.weight ?? 0;
  const counted = sure.filter((m) => vocabulary.some((v) => v.key === m.tag));
  // An unknown tag has no weight to compare, so the sure list's own order (highest p first) decides.
  const pool = counted.length ? counted : sure;
  const best = pool.length ? pool.reduce((a, b) => (weightOf(b.tag) > weightOf(a.tag) ? b : a)) : null;
  const bits = [];
  if (best) bits.push(t(best.label).toLowerCase());
  if (peak) bits.push(t('peak of the burst'));
  return bits.length ? t('This makes the frame a stronger pick: {reasons}', { reasons: bits.join(', ') }) : '';
}

/** One frame's confident tags, for the facet list. */
export function sureTags(stored, threshold = DEFAULT_THRESHOLD) {
  return momentsOf(stored, [], threshold).sure.map((m) => m.tag);
}

/** One line for a tooltip or chip: "First kiss 96%" and, when the judge is only a vision model, "(unverified)". */
export function describe(moment) {
  return t('{moment} {percent}%{unverified}', { moment: t(moment.label), percent: Math.round(moment.p * 100), unverified: moment.calibrated ? '' : ` ${t('(unverified)')}` });
}
