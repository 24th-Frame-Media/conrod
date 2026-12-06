// The shape of the Settings page: tabs, sections, field labels and the small pure
// helpers the page needs (search, dirty state, per-album override counts).
// Setting names are the engine's wire format and must never change here.

import { tx } from './i18n.mjs';
export const TABS = [
  { id: 'culling', label: tx('Culling'), hint: tx('What counts as a keeper') },
  { id: 'identification', label: tx('Identification'), hint: tx('Plates, numbers and photo reading') },
  { id: 'workflow', label: tx('Workflow'), hint: tx('The order Conrod reads in'), hidden: true },
  { id: 'metadata', label: tx('Metadata'), hint: tx('What is written next to your files') },
  { id: 'lightroom', label: tx('Lightroom'), hint: tx('Stars, picks and labels in your files') },
  { id: 'system', label: tx('System'), hint: tx('Downloads, saved previews and library data') },
  { id: 'about', label: tx('About'), hint: tx('App updates, this library and album overrides') },
];

/** The tabs a photographer sees. Hidden tabs live under System > Advanced. */
export function visibleTabs() {
  return TABS.filter((tab) => !tab.hidden);
}

/**
 * The section list on the left of the Settings page. Every old tab id still opens the right section (`aliases`),
 * so a link or a remembered tab from before keeps working. Section ids are the engine-free names the page shows.
 */
export const NAV = [
  { id: 'culling', label: tx('Culling'), hint: tx('What counts as a keeper'), aliases: ['culling'] },
  { id: 'new-imports', label: tx('New imports'), hint: tx('What a new album starts with'), aliases: [] },
  { id: 'photo-reading', label: tx('AI models'), hint: tx('What reads your photos, and what it reads'), aliases: ['car-names', 'photo-reading', 'identification'] },
  { id: 'files', label: tx('Files and metadata'), hint: tx('What is written next to your files'), aliases: ['metadata'] },
  { id: 'lightroom', label: tx('Lightroom'), hint: tx('Stars, picks and labels in your files'), aliases: ['lightroom'] },
  { id: 'maintenance', label: tx('Maintenance'), hint: tx('Downloads, saved previews and library data'), aliases: ['system'] },
  { id: 'about', label: tx('About Conrod'), hint: tx('Updates, set up, this library and album overrides'), aliases: ['about'] },
  { id: 'advanced', label: tx('Advanced'), hint: tx('Step order and developer options'), aliases: ['workflow'] },
];

/** A section whose home differs from its old tab's. */
const SECTION_NAV = { 'new-scans': 'new-imports' };

/** The section list entry for an id: a new id, or an old tab id. Unknown ids fall back to the first. */
export function resolveNav(id) {
  return NAV.find((n) => n.id === id) ?? NAV.find((n) => n.aliases.includes(id)) ?? NAV[0];
}

/** Which section-list entry shows a settings group. */
export function navOfSection(section) {
  return resolveNav(SECTION_NAV[section.id] ?? section.tab).id;
}

/** Unsaved-change counts per section-list entry, so each entry can show its own dot. */
export function dirtyNav(draft, saved) {
  const counts = Object.fromEntries(NAV.map((n) => [n.id, 0]));
  for (const key of dirtyKeys(draft, saved)) {
    const section = sectionOf.get(key);
    const nav = section ? navOfSection(section) : EXTRA_KEY_TABS[key] ? resolveNav(EXTRA_KEY_TABS[key]).id : null;
    if (nav) counts[nav] += 1;
  }
  return counts;
}

/** Default order of the three Identify stages: OCR, then Decision, then Vision. */
export const DEFAULT_IDENTIFY_ORDER = ['ocr', 'decision', 'vision'];

/** One line shown wherever parallel identify is offered: sequential is the default, and why. */
export const PARALLEL_NOTE = tx('Reading all at once can change results. One after another is the default.');

/** Normalise a configured Identify stage order into a valid 3-stage permutation of ['ocr', 'decision', 'vision']. */
export function normalizeIdentifyOrder(order) {
  const out = [];
  if (Array.isArray(order)) {
    for (const raw of order) {
      const key = String(raw ?? '').trim().toLowerCase().replace(/^identify:/, '');
      if (DEFAULT_IDENTIFY_ORDER.includes(key) && !out.includes(key)) out.push(key);
    }
  }
  for (const def of DEFAULT_IDENTIFY_ORDER) {
    if (!out.includes(def)) out.push(def);
  }
  return out;
}

/** Move `stage` up (`delta = -1`) or down (`delta = 1`) in the Identify stage order. */
export function moveIdentifyStage(order, stage, delta) {
  const list = normalizeIdentifyOrder(order);
  const from = list.indexOf(stage);
  const to = from + delta;
  if (from < 0 || to < 0 || to >= list.length) return list;
  const next = [...list];
  [next[from], next[to]] = [next[to], next[from]];
  return next;
}

/** Fields in page order. `kind` picks the control; `album` marks a per-album override. */
export const FIELDS = {
  // ── culling ──
  blur_strictness: {
    label: tx('Blur strictness'), kind: 'segmented', album: true,
    hint: tx('How much softness to accept before a photo is rated soft or culled. Moderate suits long-lens and heat-haze shots; strict flags any softness.'),
    options: [{ id: 'critical', name: tx('Critical') }, { id: 'strict', name: tx('Strict') }, { id: 'moderate', name: tx('Moderate') }, { id: 'lenient', name: tx('Lenient') }],
  },
  burst_gap: {
    label: tx('Burst gap'), kind: 'number', album: true, unit: 's',
    hint: tx('Photos taken closer together than this form one burst.'),
  },
  sharp_at: {
    label: tx('Sharp at'), kind: 'number',
    hint: tx('A subject scoring at or above this counts as sharp.'),
  },
  blurred_below: {
    label: tx('Blurred below'), kind: 'number',
    hint: tx('A subject scoring below this is treated as blurred.'),
  },
  auto_reject_below_stars: {
    label: tx('Auto-reject below (stars)'), kind: 'number',
    hint: tx('0 never rejects on its own.'),
  },
  cull_blurred: {
    label: tx('Cull blurred frames'), kind: 'toggle',
    hint: tx('Marked as culled. Nothing is deleted.'),
  },
  cull_exposure: {
    label: tx('Cull blown or crushed frames'), kind: 'toggle',
    hint: tx('Photos blown out or crushed to black beyond what a raw file can recover are marked as culled. Nothing is deleted. Night, stage and high-key shoots are exempt.'),
  },
  scan_profile: {
    label: tx('Default shoot type'), kind: 'profile', album: true,
    hint: tx('The import sheet starts on this. Each album can choose another.'),
  },
  include_cars: { label: tx('Cars'), kind: 'toggle' },
  include_bikes: { label: tx('Bikes'), kind: 'toggle' },
  include_trucks: { label: tx('Trucks'), kind: 'toggle' },
  include_people: {
    label: tx('People'), kind: 'toggle',
    hint: tx('Find people for culling, faces and crowds.'),
  },
  detect_conf: {
    label: tx('Detection confidence'), kind: 'number',
    hint: tx('Lower finds more vehicles, and more false ones.'),
  },
  min_box_fraction: {
    label: tx('Smallest subject'), kind: 'number',
    hint: tx('As a fraction of the frame. Smaller values find more distant subjects.'),
  },
  max_vehicles_per_frame: {
    label: tx('Vehicles per frame'), kind: 'number',
    hint: tx('Ignore extra subjects beyond this in one frame.'),
  },

  // ── identification ──
  moments_backend: {
    label: tx('Judge moments with'), kind: 'segmented',
    hint: tx('The vision model names what it sees but cannot say how sure it is, so its moments are marked unverified. A moments helper gives real odds, on this PC or online, as set under Advanced.'),
    options: [{ id: 'vlm', name: tx('Vision model') }, { id: 'decider', name: tx('Decision model') }],
  },
  moments_threshold: {
    label: tx('Moment confidence'), kind: 'number', album: true,
    hint: tx('A moment must be this likely (0.5 to 1) before it is shown as sure or can make a frame a stronger pick. Below it, down to 0.5, it shows as maybe and never changes which frame is kept.'),
  },
  moments_transport: {
    label: tx('Where it runs'), kind: 'segmented',
    hint: tx('Local uses this PC’s graphics card, with no account or internet. OpenCode sends each question to JEV, its decision model, in the cloud, charged per use to your OpenCode credits. OpenRouter sends them to a smaller decision model.'),
    options: [{ id: 'auto', name: tx('Auto') }, { id: 'in_process', name: tx('Local (this PC)') }, { id: 'opencode', name: tx('OpenCode (JEV)') }, { id: 'openrouter', name: tx('OpenRouter') }],
  },
  moments_openrouter_model: { label: tx('OpenRouter model'), kind: 'text', hint: tx('Model id used for the decision model through OpenRouter.') },
  moments_openrouter_key: { label: tx('OpenRouter key'), kind: 'text', hint: tx('Shared with an OpenRouter vision service if you add one. Stored in your settings file; never written to logs.') },
  moments_opencode_model: {
    label: tx('JEV model'), kind: 'segmented',
    hint: tx('JEV is OpenCode’s decision model and reads a photo as well as text. Paid is charged to your Console credits ($0.042 per million input tokens; output free). Free costs nothing but OpenCode only allows it after you turn on free endpoints that train on request data; the paid model works straight away.'),
    options: [{ id: 'jev-1.13-free', name: tx('JEV Free') }, { id: 'jev-1.13', name: tx('JEV Paid') }],
  },
  moments_opencode_key: { label: tx('OpenCode key'), kind: 'text', hint: tx('The OpenCode Console key, charged per use to your pay-as-you-go credits. Do not paste an OpenCode Go coding-subscription key. Leave blank to reuse the key of an OpenCode vision service. Stored in your settings file; never written to logs.') },
  read_plates: {
    label: tx('Read number plates'), kind: 'toggle', album: true,
    hint: tx('Reads the letters and numbers on plates.'),
  },
  read_numbers: {
    label: tx('Read race numbers'), kind: 'toggle', album: true,
    hint: tx('Competition numbers wherever they appear.'),
  },
  read_text: {
    label: tx('Read other text'), kind: 'toggle',
    hint: tx('Signage, sponsor boards and anything else in frame.'),
  },
  read_action: {
    label: tx('Read action'), kind: 'toggle', album: true,
    hint: tx('Dust, tyre smoke, airborne, flames and contact, read by the vision model.'),
  },
  use_vehicle_classifier: {
    label: tx('Read make and model on this PC'), kind: 'toggle',
    hint: tx('A small local model names the car from its shape. It fills a blank model and agrees with the vision model; it never overwrites a plate or badge reading.'),
  },
  use_known_vehicles: {
    label: tx('Use known vehicles'), kind: 'toggle',
    hint: tx('Fill blanks from cars you have met before.'),
  },
  normalise_names: {
    label: tx('Tidy make and model names'), kind: 'toggle',
    hint: tx('Fixes spelling and capitals, so the same car is written the same way.'),
  },
  entry_list: {
    label: tx('Entry list'), kind: 'text',
    hint: tx('Optional CSV or JSON (number, team, drivers, make, model, sponsors). Team and drivers are filled from the car number instead of guessed.'),
  },
  vlm_strategy: {
    label: tx('Load balancing'), kind: 'segmented',
    hint: tx('How work is shared between your online helpers.'),
    options: [{ id: 'least_busy', name: tx('Least busy') }, { id: 'round_robin', name: tx('Round robin') }, { id: 'random', name: tx('Random') }],
  },
  moments_strategy: {
    label: tx('How work is shared'), kind: 'segmented',
    hint: tx('How moment questions are spread across the enabled services. Least busy uses the shortest queue; round robin takes turns.'),
    options: [{ id: 'least_busy', name: tx('Least busy') }, { id: 'round_robin', name: tx('Round robin') }, { id: 'random', name: tx('Random') }],
  },
  moments_vlm_fallback: {
    label: tx('Use the vision model if no moment service answers'), kind: 'toggle',
    hint: tx('When every moment service fails, let the vision model judge the frame. Its readings stay unverified.'),
  },
  use_vlm: {
    label: tx('Read subjects'), kind: 'toggle',
    hint: tx('Ask a vision model what the subject is: make or name, colour and team.'),
  },
  vlm_reasoning: {
    label: tx('Thinking'), kind: 'toggle',
    hint: tx('Some models think step by step before answering. Off keeps photo reading fast and cheap. Not all services support this.'),
  },
  use_decider: {
    label: tx('Use the decision model'), kind: 'toggle',
    hint: tx('Judges moments on this PC. When it is off, or the graphics card is too small, scans run as they would without it.'),
  },
  use_quality_score: {
    label: tx('Break ties by quality'), kind: 'toggle',
    hint: tx('Scores each subject for quality, only to break a tie between equally sharp photos. Needs its own small download.'),
  },
  vlm_timeout: { label: tx('Timeout'), kind: 'number', unit: 's', hint: tx('Give up on one request after this long.') },
  vlm_max_retries: { label: tx('Retries'), kind: 'number', hint: tx('How many times to retry a failed request.') },
  vlm_input_edge: {
    label: tx('Longest image edge'), kind: 'number', unit: 'px',
    hint: tx('Photos are made smaller to fit this before they are sent.'),
  },
  // Developer overrides. Shown only under System → Developer options.
  vlm_override_model: {
    label: tx('Spotter model'), kind: 'text',
    hint: tx('Local GGUF path or a file name already in the model folder. Empty uses the built-in model.'),
  },
  vlm_override_mmproj: {
    label: tx('Spotter mmproj'), kind: 'text',
    hint: tx('The vision projector that matches the spotter override.'),
  },
  vlm_override_prompt: {
    label: tx('Spotter prompt file'), kind: 'text',
    hint: tx('A text prompt file for the spotter. The file replaces the built-in prompt.'),
  },
  vlm_override_name: {
    label: tx('Spotter display name'), kind: 'text',
    hint: tx('Optional name shown in the status line.'),
  },
  decider_override_model: {
    label: tx('Decider model'), kind: 'text',
    hint: tx('Local GGUF path for the in-process decision model. Empty uses the built-in Conrod Decider.'),
  },
  decider_override_mmproj: {
    label: tx('Decider mmproj'), kind: 'text',
    hint: tx('The vision projector that matches the decider override.'),
  },
  decider_override_name: {
    label: tx('Decider display name'), kind: 'text',
    hint: tx('Optional name shown in the status line.'),
  },

  // ── workflow ──
  identify_parallel: {
    label: tx('Run OCR, Decider and Vision at the same time'), kind: 'toggle',
    hint: tx('Runs CPU OCR, the decision model and the vision model concurrently when your hardware allows it. On a single GPU that fits only one local model at a time, CPU OCR still runs in parallel while Decider and Vision take turns. Parallel can change results and is slower to verify.'),
  },
  identify_order: {
    label: tx('Identify stage order'), kind: 'workflow',
    hint: tx('Order in which OCR, Decider and Vision run sequentially (and the GPU handoff order when a card runs local models serially).'),
  },

  // ── metadata ──
  write_rating: { label: tx('Write star rating'), kind: 'toggle', hint: tx('An XMP rating that Lightroom reads.') },
  write_label: { label: tx('Write colour label'), kind: 'toggle' },
  write_caption: { label: tx('Write caption'), kind: 'toggle' },
  write_plate_keyword: { label: tx('Write plate as a keyword'), kind: 'toggle' },
  write_sidecar_for_raw: { label: tx('Write sidecars next to RAW files'), kind: 'toggle' },
  keyword_prefix: { label: tx('Keyword prefix'), kind: 'text', hint: tx('Prepended to every keyword Conrod writes.') },
  overwrite_rating: { label: tx('Overwrite existing stars'), kind: 'toggle', hint: tx('Off keeps the rating already in the file.') },
  overwrite_label: { label: tx('Overwrite existing colour labels'), kind: 'toggle' },
  overwrite_caption: { label: tx('Overwrite existing captions'), kind: 'toggle' },
  close_to_tray: { label: tx('Keep running in the tray when closed'), kind: 'toggle', hint: tx('Only if your desktop shows a tray icon; there is no tray on GNOME by default.') },
  check_model_updates: {
    label: tx('Check for model updates once a day'), kind: 'toggle',
    hint: tx('Conrod only asks huggingface.co, where its models come from, for the list of model files. Nothing about you or your photos is sent. Check now works even when this is off.'),
  },

  // ── applied automatically ──
  auto_apply: {
    label: tx('Apply stars and picks automatically'), kind: 'toggle',
    hint: tx('When an album finishes, write its stars and its suggested picks to the files. With this on, the same write also happens during the scan, not only on export. A pick flag cannot live in an XMP file, so the pick is written as a colour label (Blue by default) that Lightroom reads on Metadata, Read Metadata from File, or when the photos are imported.'),
  },
  pick_label: {
    label: tx('Colour for suggested picks'), kind: 'segmented',
    hint: tx('Lightroom shows this colour on the frames Conrod suggests keeping. None leaves the colour label alone.'),
    options: [
      { id: 'None', name: tx('None') }, { id: 'Red', name: tx('Red') }, { id: 'Yellow', name: tx('Yellow') },
      { id: 'Green', name: tx('Green') }, { id: 'Blue', name: tx('Blue') }, { id: 'Purple', name: tx('Purple') },
    ],
  },

  // ── lightroom ──
  lightroom_bridge: {
    label: tx('Install the Conrod Bridge plug-in'), kind: 'toggle',
    hint: tx('Copies the plug-in into Lightroom Classic and keeps it current. Optional: Conrod reads and writes the files without it.'),
  },
};

// Each definition carries its own key, so rows and search results are self-describing.
for (const [key, field] of Object.entries(FIELDS)) field.key = key;

/** Page order. `advanced` sections are folded until opened. */
export const SECTIONS = [
  {
    id: 'culling', tab: 'culling', title: tx('Culling'),
    hint: tx('How soft a frame may be before it is rated soft or culled.'),
    keys: ['blur_strictness', 'burst_gap', 'cull_blurred', 'cull_exposure'],
  },
  {
    id: 'new-scans', tab: 'culling', title: tx('New albums'),
    hint: tx('Where the import sheet starts.'),
    keys: ['scan_profile'],
  },
  {
    id: 'detection-tuning', tab: 'culling', title: tx('Detection tuning'), advanced: true,
    hint: tx('Scores and fractions for rare cases. Blur strictness covers everyday use.'),
    keys: ['sharp_at', 'blurred_below', 'auto_reject_below_stars', 'detect_conf', 'min_box_fraction', 'max_vehicles_per_frame'],
  },
  {
    id: 'ai-models', tab: 'identification', title: tx('Photo helpers'),
    hint: tx('What Conrod finds, checks and reads in your photos.'),
     keys: [
      'include_cars', 'include_bikes', 'include_trucks',
      'read_plates', 'read_numbers', 'read_text', 'include_people',
      'use_quality_score', 'use_vlm', 'vlm_reasoning', 'read_action', 'vlm_strategy',
      'use_decider', 'moments_transport', 'moments_strategy', 'moments_vlm_fallback',
      'moments_openrouter_model', 'moments_openrouter_key',
      'moments_opencode_model', 'moments_opencode_key',
      'check_model_updates',
    ],
  },
  {
    id: 'vehicle-classifier', tab: 'identification', title: tx('Make and model on this PC'),
    hint: tx('A small local model names the car from its shape. It fills a blank model and agrees with the vision model; it never overwrites a plate or badge reading.'),
    keys: ['use_vehicle_classifier'],
  },
  {
    id: 'moments-tuning', tab: 'identification', title: tx('Moment confidence'), advanced: true,
    hint: tx('How sure a moment must be before it is shown as sure or can make a frame a stronger pick.'),
    keys: ['moments_threshold'],
  },
  {
    id: 'known-fill', tab: 'identification', title: tx('Known vehicles and names'),
    hint: tx('Fill in what Conrod could not read, without overwriting a fresh reading.'),
    keys: ['use_known_vehicles', 'normalise_names', 'entry_list'],
  },
  {
    id: 'vision-limits', tab: 'identification', title: tx('Vision limits'), advanced: true,
    hint: tx('Only worth changing when a helper is slow or turns away large photos.'),
    keys: ['vlm_timeout', 'vlm_max_retries', 'vlm_input_edge'],
  },
  {
    id: 'identify-workflow', tab: 'workflow', title: tx('Reading order'),
    hint: tx('Choose the order numbers, moments and subjects are read in, or read them all at once.'),
    keys: ['identify_parallel', 'identify_order'],
  },
  {
    id: 'metadata-write', tab: 'metadata', title: tx('What Conrod writes'),
    hint: tx('Stars, labels and captions go into XMP sidecars, or into the file, during a scan and on export. Your originals are never modified.'),
    keys: ['write_rating', 'write_label', 'write_caption', 'write_plate_keyword', 'write_sidecar_for_raw', 'keyword_prefix'],
  },
  {
    id: 'metadata-overwrite', tab: 'metadata', title: tx('Overwrite existing metadata'), advanced: true,
    hint: tx('Off keeps whatever is already in the file.'),
    keys: ['overwrite_rating', 'overwrite_label', 'overwrite_caption'],
  },
  {
    id: 'desktop', tab: 'metadata', title: tx('Desktop'),
    keys: ['close_to_tray'],
  },
  {
    id: 'auto-apply', tab: 'lightroom', title: tx('Write stars, picks and colour labels to your photos'),
    hint: tx('Conrod writes its stars and its suggested picks into the files you already have, so Lightroom sees them with or without the plug-in. Never over your own stars or labels.'),
    keys: ['auto_apply', 'pick_label'],
  },
  {
    id: 'lightroom', tab: 'lightroom', title: tx('Lightroom plug-in'),
    hint: tx('Optional. Adds live flags and labels inside Lightroom Classic without re-reading metadata. Conrod reads and writes the files fine without it.'),
    keys: ['lightroom_bridge'],
  },
];

/** Settings an album can carry its own value for, in the order the sidebar lists them. */
export const OVERRIDABLE = [
  { key: 'scan_profile', label: tx('Shoot type') },
  { key: 'blur_strictness', label: tx('Blur strictness') },
  { key: 'burst_gap', label: tx('Burst gap') },
  { key: 'read_plates', label: tx('Number plates') },
  { key: 'read_numbers', label: tx('Race numbers') },
  { key: 'read_action', label: tx('Action effects') },
  { key: 'moments_threshold', label: tx('Moment confidence') },
];

/** Whole objects and thin keys that behave like one field on the page, and the tab they dirty. */
const EXTRA_KEY_TABS = {
  vlm_services: 'identification',
  moments_services: 'identification',
  model_size: 'identification',
  // Changed from the AI card, but not a row of its own on the page.
  vlm_pack: 'identification',
  identify_decision: 'identification',
};

const sectionOf = new Map();
for (const section of SECTIONS) for (const key of section.keys) sectionOf.set(key, section);

export function tabById(id) {
  return TABS.find((tab) => tab.id === id) ?? null;
}

export function keyTab(key) {
  return sectionOf.get(key)?.tab ?? EXTRA_KEY_TABS[key] ?? null;
}

export function fieldsOf(sectionId) {
  const section = SECTIONS.find((s) => s.id === sectionId);
  return (section?.keys ?? []).map((key) => FIELDS[key]).filter(Boolean);
}

export function sameValue(a, b) {
  if (a === b) return true;
  if (typeof a !== typeof b) return false;
  if (a && b && typeof a === 'object') {
    try { return JSON.stringify(a) === JSON.stringify(b); } catch { return false; }
  }
  return false;
}

/** Every key whose draft value differs from the saved one. */
export function dirtyKeys(draft, saved) {
  const keys = new Set([...Object.keys(draft ?? {}), ...Object.keys(saved ?? {})]);
  return [...keys].filter((key) => !sameValue(draft?.[key], saved?.[key]));
}

/** Unsaved-change counts per tab, so each tab can show its own dot. */
export function dirtyTabs(draft, saved) {
  const counts = Object.fromEntries(TABS.map((tab) => [tab.id, 0]));
  for (const key of dirtyKeys(draft, saved)) {
    const tab = keyTab(key);
    if (tab) counts[tab] += 1;
  }
  return counts;
}

/** Search every field by name, key, hint and the section it lives in. */
export function searchFields(query) {
  const needle = String(query ?? '').trim().toLowerCase();
  if (!needle) return [];
  const out = [];
  for (const section of SECTIONS) {
    const tab = tabById(section.tab);
    const where = [section.title, section.hint, tab?.label].filter(Boolean).join(' ').toLowerCase();
    for (const key of section.keys) {
      const field = FIELDS[key];
      if (!field) continue;
      const haystack = [key, field.label, field.hint, where].filter(Boolean).join(' ').toLowerCase();
      if (haystack.includes(needle)) {
        out.push({ key, label: field.label, tab: section.tab, section: section.id, sectionTitle: section.title });
      }
    }
  }
  return out;
}

function ownAlbumValue(job, key) {
  let own;
  try { own = job?.settings_json ? JSON.parse(job.settings_json)[key] : undefined; } catch { own = undefined; }
  if (own !== undefined) return own;
  if (job && Object.prototype.hasOwnProperty.call(job, key)) return job[key];
  return undefined;
}

/** How many albums carry their own value for each overridable default. */
export function albumOverrideCounts(jobs, settings) {
  const list = Array.isArray(jobs) ? jobs : [];
  return OVERRIDABLE.map(({ key, label }) => {
    let count = 0;
    for (const job of list) {
      const own = ownAlbumValue(job, key);
      if (own === undefined) continue;
      if (!sameValue(own, settings?.[key])) count += 1;
    }
    return { key, label, count };
  });
}
