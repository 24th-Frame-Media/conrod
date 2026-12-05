// Pure logic behind the first-run setup wizard: which shoot types to offer, how the answers turn into the
// photographer's profile (`user_profile` in the global settings), when the wizard opens by itself, and the
// summary it ends on. The engine owns the order the profile is applied in (album override, then the profile's
// default for the shoot type, then the type's own policy; see `Lanes::resolve_with`); this builds the profile and
// previews its effect with the same rules. Pure, so node --test can import it.
import { applyOverrides, defaultSummary, READ_KEYS } from './presetPolicy.mjs';
import { t } from './i18n.mjs';

/**
 * What the wizard offers, grouped exactly as the Import sheet groups it (types.ts `PROFILE_GROUPS`): the same
 * Motorsport / Vehicles / Portraits / Events & sport / Mixed headings, hints, names and order, so a photographer
 * learns one list. The group's own id is its general preset and comes first in `choices`.
 *
 * Auto is deliberately left out. It is an album state ("no type chosen yet"), and the decision model's
 * suggestion only sets the type of that one album; the engine's profile (`user_profile.rs`) accepts only real
 * presets, so an Auto entry in `shoots` would be carried as an unknown type instead of doing anything. The
 * Import sheet still offers Auto per album.
 */
export const WIZARD_GROUPS = [
  { id: 'motorsport', title: 'Motorsport', hint: 'Numbers, pans and moments', choices: [
    { id: 'motorsport', title: 'Motorsport', hint: 'Numbers, pans and moments' },
    { id: 'motorsport-track', title: 'Track days', hint: 'Road cars on a circuit' },
    { id: 'motorsport-rally', title: 'Rallies', hint: 'Stages, service parks, spectators' },
    { id: 'motorsport-bike-road', title: 'Bike racing', hint: 'Road and circuit racing, numbers on the fairing' },
    { id: 'motorsport-bike-dirt', title: 'Motocross', hint: 'Dirt tracks, jumps, mud and dust' },
    { id: 'motorsport-drift', title: 'Drifting', hint: 'Sideways cars, tyre smoke, tandem runs' },
    { id: 'motorsport-drag', title: 'Drag racing', hint: 'Launches, burnouts and the finish line' },
    { id: 'motorsport-burnouts', title: 'Burnouts', hint: 'Smoke, crowds, comps' },
    { id: 'motorsport-bike-stunt', title: 'Bike stunts', hint: 'Wheelies, stoppies and tricks' },
  ] },
  { id: 'heavy-vehicle', title: 'Vehicles', hint: 'Trucks, buses and heavy gear', generalTitle: 'Heavy vehicles', choices: [
    { id: 'heavy-vehicle', title: 'Heavy vehicles', hint: 'Trucks, buses and heavy gear' },
    { id: 'motorsport-meet', title: 'Meet (Cars)', hint: 'Parked cars or bikes, owners and badges' },
    { id: 'motorsport-bike-meet', title: 'Meet (Bikes)', hint: 'Parked bikes, owners and badges' },
    { id: 'auto-dealer', title: 'Dealership stock', hint: 'One car at a time, clean and sharp' },
    { id: 'rail', title: 'Trains', hint: 'Locomotives, rolling stock and stations' },
    { id: 'maritime', title: 'Boats', hint: 'Boats, harbours and crews' },
    { id: 'aviation', title: 'Aviation', hint: 'Air shows and spotting' },
  ] },
  { id: 'portrait', title: 'Portraits', hint: 'People and pets, faces on', choices: [
    { id: 'portrait', title: 'Portraits', hint: 'People and pets, faces on' },
    { id: 'portrait-group', title: 'Group photos', hint: 'Everyone looking at once' },
    { id: 'portrait-couple', title: 'Couple photos', hint: 'Two people, one moment' },
    { id: 'portrait-pets', title: 'Pets', hint: 'Eyes, play and expression' },
  ] },
  { id: 'event', title: 'Events & sport', hint: 'Crowds, action, stage and arenas', choices: [
    { id: 'event', title: 'Events & sport', hint: 'Crowds, action, stage and arenas' },
    { id: 'event-shows', title: 'Live shows (performers)', hint: 'Performers, animals and prizes, not car shows' },
    { id: 'event-parties', title: 'Parties', hint: 'Candids and celebrations' },
    { id: 'wedding', title: 'Weddings', hint: 'Couple, guests, expressions' },
    { id: 'concert', title: 'Concerts', hint: 'Stage light, dark frames are fine' },
    { id: 'sport-field', title: 'Field sports', hint: 'Football, rugby, cricket' },
    { id: 'sport-court', title: 'Court sports', hint: 'Basketball, netball, volleyball' },
    { id: 'sport-cycling', title: 'Cycling', hint: 'Riders, bikes and the race' },
    { id: 'sport-action', title: 'Action sports', hint: 'Riders, boards and tricks' },
    { id: 'sport-rodeo', title: 'Rodeo', hint: 'Rider and animal' },
    { id: 'sport-equestrian', title: 'Equestrian', hint: 'Horse and rider' },
  ] },
  { id: 'mix', title: 'Mixed', hint: 'Street, landscape, wildlife, property', choices: [
    { id: 'mix', title: 'Mixed', hint: 'Street, landscape, wildlife, property' },
    { id: 'street', title: 'Street', hint: 'City life and candid moments' },
    { id: 'landscape', title: 'Landscape', hint: 'Horizon, foreground, sky' },
    { id: 'nature-macro', title: 'Macro', hint: 'Close-ups of insects and small details' },
    { id: 'wildlife-birds', title: 'Birds', hint: 'Animals and birds in flight' },
    { id: 'wildlife-mammals', title: 'Mammals', hint: 'Eyes, movement and behaviour' },
    { id: 'astro', title: 'Astro', hint: 'Stars, meteors, aurora' },
    { id: 'property-listing', title: 'Property listing', hint: 'Rooms and exteriors' },
    { id: 'property-report', title: 'Condition report', hint: 'Every detail, nothing culled for taste' },
  ] },
];

const CHOICES = WIZARD_GROUPS.flatMap((g) => g.choices);
export const WIZARD_PRESETS = CHOICES.map((c) => c.id);

/** The plain name of a shoot type the wizard offers (the id itself for any other). */
export function choiceTitle(id) {
  return CHOICES.find((c) => c.id === id)?.title ?? id;
}

/**
 * Motorsport types where riders, crew and a crowd are around the vehicles and faces stay off by default: the
 * wizard asks who is in the pictures. The two meets are left out because faces are already part of those types.
 */
export const PEOPLE_PRESETS = [
  'motorsport', 'motorsport-track', 'motorsport-rally', 'motorsport-burnouts',
  'motorsport-drift', 'motorsport-drag',
  'motorsport-bike-road', 'motorsport-bike-dirt', 'motorsport-bike-stunt',
];

/** The three answers to "who is in your pictures". `around` is Conrod's own default for these types. */
export const PEOPLE_ANSWERS = [
  { id: 'none', title: 'Just the cars', hint: 'Skip people altogether. Fastest.' },
  { id: 'around', title: 'Pit lane, paddock and crowd', hint: 'Finds people, but leaves faces alone. The usual choice.' },
  { id: 'faces', title: 'Drivers and crew too', hint: 'Find faces and eyes, and suggest names.' },
];

/** How readers are named on the wizard screen. The engine's own rows say "Race numbers" or "Jersey numbers" per type. */
export const READ_LABELS = {
  numbers: 'Race and jersey numbers',
  plates: 'Number plates',
  make_model: 'Make and model',
  sponsors: 'Sponsors and livery',
  names: 'Names, from faces',
};

export { READ_KEYS };

/** The first run's stored answer, or an empty one. Anything else in `settings.user_profile` is ignored. */
export function profileOf(settings) {
  const raw = settings && typeof settings === 'object' ? settings.user_profile : null;
  return raw && typeof raw === 'object' && !Array.isArray(raw) ? raw : {};
}

const flags = (value) => {
  const out = {};
  if (value && typeof value === 'object' && !Array.isArray(value)) {
    for (const [key, on] of Object.entries(value)) if (typeof on === 'boolean') out[key] = on;
  }
  return out;
};

/** The profile's switches for one shoot type: what applies to every type, then what it says for this one. */
export function profileDefaults(profile, preset) {
  const p = profileOf({ user_profile: profile });
  const by = p.presets && typeof p.presets === 'object' ? p.presets[preset] : null;
  return { ...flags(p.all), ...flags(by) };
}

/** The wizard opens by itself only on a fresh install: no finished profile, no albums, and What's New never seen. */
export function shouldAutoOpenWizard({ profile, albums, whatsNewSeen }) {
  if (profileOf({ user_profile: profile }).done === true) return false;
  return albums === 0 && (whatsNewSeen == null || whatsNewSeen === '');
}

const summaryFor = (preset, overrides) => applyOverrides(defaultSummary(preset), overrides);

/** Readers that are on across the chosen types, with the people answers applied: what the screen prefills. */
export function prefilledReads(selected, people = {}) {
  const on = Object.fromEntries(READ_KEYS.map((key) => [key, false]));
  for (const preset of selected) {
    const set = peopleSwitches(preset, people[preset]);
    for (const row of summaryFor(preset, set).reads) if (row.on) on[row.key] = true;
  }
  return on;
}

/** Which of the chosen types a reader can do anything for: a plate needs a car, a name needs a face. */
export function readerApplies(selected, key, people = {}) {
  return selected.filter((preset) => {
    const row = summaryFor(preset, peopleSwitches(preset, people[preset])).reads.find((r) => r.key === key);
    return row && !row.blocked;
  });
}

function peopleSwitches(preset, answer) {
  if (!PEOPLE_PRESETS.includes(preset)) return {};
  if (answer === 'none') return { people: false };
  if (answer === 'faces') return { faces: true };
  return {};
}

const cloneValue = (value) => {
  if (Array.isArray(value)) return value.map(cloneValue);
  if (value && typeof value === 'object') return Object.fromEntries(Object.entries(value).map(([k, v]) => [k, cloneValue(v)]));
  return value;
};
const objectOf = (value) => (value && typeof value === 'object' && !Array.isArray(value) ? cloneValue(value) : {});

/**
 * The profile the wizard saves. `selected` is in the order chosen, the default type first. `reads` holds only
 * the readers the photographer changed (true/false); an untouched one follows each type. A reader is changed only
 * where it can work (a plate needs a car), so a wedding never gets a plate switch.
 *
 * `existing` is the stored profile. The wizard owns only the answers it asked: `done`, its shoot list, the
 * default it can name, `blur`, the moments switch, and the per-type switches of the types it offers. Everything
 * else is carried through untouched, so a newer build's shoot types, their `presets` entries and unknown root
 * keys survive a re-run (the engine does the same in `user_profile.rs`). A known type the photographer removed
 * loses its entry: that part of the list is the wizard's.
 */
export function buildProfile({ selected, people = {}, reads = {}, blur = null, momentsRank = true }, existing = {}) {
  const prior = profileOf({ user_profile: existing });
  const shoots = [...new Set(selected.filter((id) => WIZARD_PRESETS.includes(id)))];
  // Types this build does not offer are not ours to drop: a newer build wrote them, or they are the Auto state.
  const carried = Array.isArray(prior.shoots)
    ? prior.shoots.filter((id) => typeof id === 'string' && id !== '' && !WIZARD_PRESETS.includes(id) && !shoots.includes(id))
    : [];
  const presets = objectOf(prior.presets);
  for (const preset of WIZARD_PRESETS) if (!shoots.includes(preset)) delete presets[preset];
  for (const preset of shoots) {
    const set = peopleSwitches(preset, people[preset]);
    const base = summaryFor(preset, set);
    for (const key of READ_KEYS) {
      if (typeof reads[key] !== 'boolean') continue;
      const row = base.reads.find((r) => r.key === key);
      if (row && !row.blocked && row.on !== reads[key]) set[key] = reads[key];
    }
    if (Object.keys(set).length) presets[preset] = set;
    else delete presets[preset];
  }
  const profile = { ...cloneValue(prior), done: true };
  const everyShoot = [...shoots, ...carried];
  // The photographer's new first choice wins; with none, a default this build cannot name rides along.
  const keptDefault = typeof prior.default_preset === 'string' && !WIZARD_PRESETS.includes(prior.default_preset) ? prior.default_preset : null;
  const defaultPreset = shoots[0] ?? keptDefault;
  if (everyShoot.length) profile.shoots = everyShoot;
  else delete profile.shoots;
  if (defaultPreset) profile.default_preset = defaultPreset;
  else delete profile.default_preset;
  if (typeof blur === 'string' && ['critical', 'strict', 'moderate', 'lenient'].includes(blur)) profile.blur = blur;
  else delete profile.blur;
  const all = objectOf(prior.all);
  if (momentsRank === false) all.moments_rank = false;
  else delete all.moments_rank;
  if (Object.keys(all).length) profile.all = all;
  else delete profile.all;
  if (Object.keys(presets).length) profile.presets = presets;
  else delete profile.presets;
  return profile;
}

/** The wizard's starting answers when it is opened again from Settings: what the saved profile says. */
export function answersFromProfile(profile) {
  const p = profileOf({ user_profile: profile });
  const selected = Array.isArray(p.shoots) ? p.shoots.filter((id) => WIZARD_PRESETS.includes(id)) : [];
  const people = {};
  for (const preset of selected) {
    if (!PEOPLE_PRESETS.includes(preset)) continue;
    const set = profileDefaults(p, preset);
    people[preset] = set.people === false ? 'none' : set.faces === true ? 'faces' : 'around';
  }
  // A reader differs from the types' own defaults: it counts as changed, with the value the profile gives it.
  const reads = {};
  for (const key of READ_KEYS) {
    const own = selected.some((preset) => summaryFor(preset, peopleSwitches(preset, people[preset])).reads.some((r) => r.key === key && r.on));
    const mine = selected.some((preset) => summaryFor(preset, { ...peopleSwitches(preset, people[preset]), ...profileDefaults(p, preset) }).reads.some((r) => r.key === key && r.on));
    if (own !== mine) reads[key] = mine;
  }
  return {
    selected,
    defaultId: typeof p.default_preset === 'string' && selected.includes(p.default_preset) ? p.default_preset : selected[0] ?? null,
    people,
    reads,
    blur: typeof p.blur === 'string' ? p.blur : null,
    momentsRank: flags(p.all).moments_rank !== false,
  };
}

/** The shoot types in the order saved: the default first, then the rest as chosen. */
export function orderSelected(selected, defaultId) {
  if (!defaultId || !selected.includes(defaultId)) return [...selected];
  return [defaultId, ...selected.filter((id) => id !== defaultId)];
}

/** One plain line per shoot type for the last screen: what Conrod will look for and read there. */
export function summaryLines(profile) {
  const p = profileOf({ user_profile: profile });
  // Only the types this wizard offered and the photographer picked: carried newer-build types are not previewed here.
  const shoots = Array.isArray(p.shoots) ? p.shoots.filter((id) => WIZARD_PRESETS.includes(id)) : [];
  return shoots.map((preset) => {
    const s = summaryFor(preset, profileDefaults(p, preset));
    const names = (rows) => rows.filter((r) => r.on).map((r) => t(r.label).toLowerCase());
    return {
      preset,
      title: choiceTitle(preset),
      looks: names(s.detects),
      reads: names(s.reads),
      moments: s.moments.detect.on ? (s.moments.rank.on ? 'spots moments and lets them lift frames' : 'spots moments, never lifts frames') : '',
      blur: p.blur ?? s.blur,
    };
  });
}

/** "a, b and c" */
export function listWords(items) {
  if (items.length <= 1) return items.join('');
  return t('{list} and {last}', { list: items.slice(0, -1).join(', '), last: items[items.length - 1] });
}
