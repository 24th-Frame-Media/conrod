/* How a subject's read stands against the album's entry list, in plain words. Pure, so node --test can pin it.
   The engine reconciles every subject with the imported entry list (`conrod_core::reconcile`): a listed number
   takes the entry's make, model, team and drivers and keeps the model's own read as `read_*`; a number the list
   does not have is marked `not_listed` and its confidence is capped. This module turns those marks into words. */
import { t } from './i18n.mjs';

const text = (v) => (typeof v === 'string' && v.trim() !== '' ? v.trim() : null);

/** The model string without the make in front of it ("Chevrolet Chevelle" next to a make of "Chevrolet" is "Chevelle"). */
export function modelWithoutMake(make, model) {
  const m = text(model);
  const k = text(make);
  if (!m || !k) return m;
  if (m.toLowerCase() === k.toLowerCase()) return null;
  const head = m.slice(0, k.length);
  const rest = m.slice(k.length);
  if (head.toLowerCase() === k.toLowerCase() && /^[^\p{L}\p{N}]/u.test(rest)) return rest.replace(/^[^\p{L}\p{N}]+/u, '') || null;
  return m;
}

/** "Make Model", with the make said once even when the model repeats it. */
export function vehicleName(make, model) {
  return [text(make), modelWithoutMake(make, model)].filter(Boolean).join(' ');
}

/** `confirmed`, `not_listed`, or null (no list, or no number). */
export function entryState(attrs) {
  const state = attrs?.entry;
  return state === 'confirmed' || state === 'not_listed' ? state : null;
}

/** The fields where the model's read contradicted the entry list. */
export function entryConflicts(attrs) {
  return Array.isArray(attrs?.entry_conflict) ? attrs.entry_conflict.filter((f) => typeof f === 'string') : [];
}

/** The car as the model read it, before the entry list filled it in. */
export function readVehicle(attrs) {
  const make = 'read_make' in (attrs ?? {}) ? attrs.read_make : attrs?.make;
  const model = 'read_model' in (attrs ?? {}) ? attrs.read_model : attrs?.model;
  return vehicleName(make, model);
}

/** What the model read for one field, when the entry list replaced it with something else; else null. */
export function readAlternative(attrs, field) {
  if (!entryConflicts(attrs).includes(field)) return null;
  return text(attrs?.[`read_${field}`]);
}

/**
 * The small note beside a subject: `kind` is `confirmed`, `conflict` or `not_listed`; `label` is the badge and
 * `title` the tooltip. Null when there is no entry list to check against.
 */
export function entryNote(attrs) {
  const state = entryState(attrs);
  if (state === 'not_listed') {
    return { kind: 'not_listed', label: t('Not in the entry list'), title: t('This number is not in the entry list, so the read is unsure. Check it, or correct the number.') };
  }
  if (state !== 'confirmed') return null;
  const conflicts = entryConflicts(attrs);
  if (conflicts.includes('make') || conflicts.includes('model')) {
    const read = readVehicle(attrs);
    return { kind: 'conflict', label: t('Entry list'), title: read ? t('Car from the entry list. The model read it as {read}.', { read }) : t('Car from the entry list.') };
  }
  return { kind: 'confirmed', label: t('Entry list'), title: t('Confirmed by the entry list.') };
}

/** The confidence words for a subject: the entry list when it confirms the car, "not sure" when it does not, else null (show the percentage). */
export function entryConfidence(attrs) {
  const state = entryState(attrs);
  if (state === 'confirmed') return t('entry list');
  if (state === 'not_listed') return t('not sure');
  return null;
}

const makeKey = (name) => (text(name) ?? '').split(/\s+/)[0].toLowerCase();

/** A race number without leading zeros, so a read of 02 and a read of 2 are one number. */
export function numberKey(n) {
  const s = text(n);
  if (!s) return null;
  return /^\d+$/.test(s) ? String(Number(s)) : s;
}

/**
 * Every car each race number was seen on in the album. `listed` is the entry-list car (null when the number is
 * not in the list); `others` are the other cars read under the same number, one per make, which are not in the
 * entry list. `rows` are attribute objects (already parsed), each with `race_number`.
 */
export function numberCars(rows) {
  const out = new Map();
  for (const attrs of rows ?? []) {
    const number = numberKey(attrs?.race_number);
    if (!number) continue;
    const info = out.get(number) ?? { listed: null, others: [], unsure: true };
    const state = entryState(attrs);
    if (state === 'confirmed') {
      info.unsure = false;
      info.listed = info.listed ?? (vehicleName(attrs.make, attrs.model) || null);
    }
    const read = state === 'confirmed' ? (entryConflicts(attrs).includes('make') ? readVehicle(attrs) : null) : vehicleName(attrs.make, attrs.model);
    if (state !== 'confirmed' && state !== 'not_listed') info.unsure = false;
    if (read && !info.others.some((o) => makeKey(o) === makeKey(read))) info.others.push(read);
    out.set(number, info);
  }
  // A read of the listed make is the listed car, not another one.
  for (const info of out.values()) {
    if (info.listed) info.others = info.others.filter((o) => makeKey(o) !== makeKey(info.listed));
  }
  return out;
}

/** How many different cars a number was seen on. */
export function carCount(info) {
  return info ? (info.listed ? 1 : 0) + info.others.length : 0;
}

/** The Numbers facet's line for one number: the entry-list car first, then how many others were read under it. */
export function numberWho(info) {
  if (!info) return '';
  if (info.listed) {
    return info.others.length ? t('{car}, +{n} not in the entry list', { car: info.listed, n: info.others.length }) : info.listed;
  }
  if (!info.others.length) return '';
  return info.others.length > 1 ? `${info.others[0]} +${info.others.length - 1}` : info.others[0];
}

/** The inspector's warning when one number was read on more than one car in this album; else null. */
export function sharedNumberNote(number, info) {
  const n = carCount(info);
  if (n < 2) return null;
  const others = info.others.join(', ');
  return info.listed
    ? t('#{number} was read on {n} different cars in this album. The entry list has it as {car}; {others} are not in the entry list.', { number, n, car: info.listed, others })
    : t('#{number} was read on {n} different cars in this album, and none is in the entry list.', { number, n });
}
