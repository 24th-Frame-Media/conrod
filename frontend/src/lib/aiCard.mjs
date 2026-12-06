// Pure model for the AI services & Photo helpers card (`AiSettingsCard.tsx`).
// No React and no engine calls live here: the component passes the settings
// draft and the model lists it enumerated from the engine, and every answer
// below is deterministic so it can be unit-tested. Setting names are the
// engine's wire format and must never change here.
//
// Snapshot prices are $ per million input/output tokens; one photo is estimated
// at ~900 tokens in + ~250 out. An unknown live model's price is reported as
// "varies" rather than invented.
import { t, tn, tx } from './i18n.mjs';

const arr = (value) => (Array.isArray(value) ? value : []);

/** The seven helpers, in reading order. `capability` marks the two whose
 *  models are served by configured AI services; the rest always run on this PC. */
export const HELPERS = [
  { id: 'cars-people', title: tx('Finds cars & people'), desc: tx('Spots the cars, bikes, trucks and people to check in each photo.'), keys: ['include_cars', 'include_bikes', 'include_trucks'] },
  { id: 'sharpness', title: tx('Checks sharpness'), desc: tx('Flags soft photos and helps choose the sharpest frame in a burst.'), keys: ['use_quality_score'] },
  { id: 'faces', title: tx('Finds faces'), desc: tx("Checks faces and closed eyes, so a blink can lower a portrait's rating."), keys: ['include_people'] },
  { id: 'plates', title: tx('Reads plates'), desc: tx('Finds number plates and reads their letters and numbers.'), keys: ['read_plates'] },
  { id: 'race-numbers', title: tx('Reads race numbers'), desc: tx('Reads competition numbers, and can also read signs and sponsor boards.'), keys: ['read_numbers', 'read_text'] },
  { id: 'reads-cars', title: tx('Reads subjects'), desc: tx("Tells you what the subject is: its make or name, colour and team, and confirms its number."), capability: 'vision' },
  { id: 'moments', title: tx('Spots moments'), desc: tx('Finds things like tyre smoke, a kiss or the peak of a jump, to help choose between sharp frames.'), capability: 'decision' },
];

/** The real settings keys each Photo helper switch reads and writes. */
export const SIMPLE_CONTROLS = {
  'cars-people': [
    { key: 'include_cars', label: tx('Cars') },
    { key: 'include_bikes', label: tx('Bikes') },
    { key: 'include_trucks', label: tx('Trucks') },
  ],
  sharpness: [{ key: 'use_quality_score', label: tx('Use an extra quality check to break ties') }],
  faces: [{ key: 'include_people', label: tx('Check faces and closed eyes') }],
  plates: [{ key: 'read_plates', label: tx('Read number plates') }],
  'race-numbers': [
    { key: 'read_numbers', label: tx('Read race numbers') },
    { key: 'read_text', label: tx('Also read signs and sponsor boards') },
  ],
  'reads-cars': [{ key: 'use_vlm', label: tx('Read subjects') }],
  moments: [{ key: 'identify_decision', label: tx('Judge moments') }],
};

export const IN_TOK = 900, OUT_TOK = 250;

/** The six addable services. `kind: 'key'` = API key, `kind: 'host'` = a
 *  per-host Ollama server (one card per host). `decisions` = offers a Decisions
 *  dropdown; `thinking` = offers a per-card Thinking toggle. `pM`/`cM` are
 *  $/million input/output tokens (-1 = varies, 0 = free tier). */
export const SERVICE_TYPES = {
  opencode: {
    name: tx('OpenCode'), tag: tx('Pay per photo'), dot: 'amber', kind: 'key', decisions: true, thinking: true,
    keyPlaceholder: 'Paste your OpenCode key',
    note: tx('Buy credits in the OpenCode Console. Conrod never logs your key.'),
    models: [
      { id: 'glm-5.3-flash', role: 'vision', img: true, pM: 0.15, cM: 0.5, on: true },
      { id: 'jev-1.13', role: 'decisions', img: true, pM: 0.042, cM: 0, on: true },
      { id: 'jev-1.13-free', role: 'decisions', img: true, pM: 0, cM: 0, on: false },
      { id: 'gemini-decision-1', role: 'decisions', img: true, pM: 0.1, cM: 0, on: true },
      { id: 'gpt-6-luna-decision', role: 'decisions', img: true, pM: 0.1, cM: 0, on: false },
    ],
  },
  openrouter: {
    name: tx('OpenRouter'), tag: tx('Pay per photo'), dot: 'amber', kind: 'key', decisions: true, thinking: true,
    keyPlaceholder: 'Paste your OpenRouter key',
    note: tx('One key, many model makers. The decision routers can see photos too.'),
    models: [
      { id: 'qwen/qwen2.5-vl-72b-instruct', role: 'vision', img: true, pM: 0.8, cM: 1, on: true },
      { id: 'qwen/qwen3-vl-30b-a3b-instruct', role: 'vision', img: true, pM: 0.15, cM: 0.6, on: false },
      { id: 'tencent/hy4', role: 'vision', img: true, pM: 0.417, cM: 1.2505, on: false },
      { id: 'typesafe/jev-router', role: 'decisions', img: true, pM: -1, cM: -1, on: true },
      { id: 'openrouter/auto', role: 'decisions', img: true, pM: -1, cM: -1, on: false },
      { id: 'openrouter/free', role: 'decisions', img: true, pM: 0, cM: 0, on: false },
    ],
  },
  ollama: {
    name: tx('Local Ollama'), tag: tx('Your network'), dot: 'amber', kind: 'host', decisions: false, thinking: true,
    note: tx('A host on your network. Its vision models join photo reading and moments.'),
    models: [
      { id: 'qwen3-vl:8b', role: 'vision', local: true, img: true, on: true },
      { id: 'qwen3-vl:4b', role: 'vision', local: true, img: true, on: true },
      { id: 'llava:7b', role: 'vision', local: true, img: true, on: false },
    ],
  },
  gemini: {
    name: tx('Gemini'), tag: tx('Pay per photo'), dot: 'amber', kind: 'key', decisions: true, thinking: true,
    keyPlaceholder: 'Paste your Google AI key',
    note: tx("Google's models, billed to your Google AI key. They read photos and decide."),
    models: [
      { id: 'gemini-4-hydrogen', role: 'both', img: true, pM: 1.5, cM: 7.5, on: true },
      { id: 'gemini-3.8-flash', role: 'both', img: true, pM: 0.825, cM: 4.125, on: false },
    ],
  },
  anthropic: {
    name: tx('Anthropic'), tag: tx('Pay per photo'), dot: 'amber', kind: 'key', decisions: true, thinking: true,
    keyPlaceholder: 'Paste your Anthropic key',
    note: tx('Claude models, billed to your Anthropic key. They read photos and decide.'),
    models: [
      { id: 'claude-haiku-5.5', role: 'both', img: true, pM: 0.1, cM: 0.5, on: true },
      { id: 'claude-sonnet-5.5', role: 'both', img: true, pM: 2, cM: 10, on: false },
    ],
  },
  openai: {
    name: tx('OpenAI'), tag: tx('Pay per photo'), dot: 'amber', kind: 'key', decisions: true, thinking: true,
    keyPlaceholder: 'Paste your OpenAI key',
    note: tx('GPT models, billed to your OpenAI key. They read photos and decide.'),
    models: [
      { id: 'gpt-6-luna', role: 'both', img: true, pM: 0.1, cM: 0.5, on: true },
      { id: 'gpt-6.1-terra', role: 'both', img: true, pM: 1, cM: 5, on: false },
    ],
  },
};

export const ADD_ORDER = ['opencode', 'openrouter', 'ollama', 'gemini', 'anthropic', 'openai'];
export const ADD_DESC = {
  opencode: 'Credits key · many makers', openrouter: 'One key · many makers',
  ollama: 'One card per host · vision only', gemini: 'Google AI key',
  anthropic: 'Anthropic key', openai: 'OpenAI key',
};
export const THINK_HINT = 'Models reason step by step before answering. Off keeps reads fast and cheap.';

/** The always-present built-in card: Conrod's own bundled models on this PC.
 *  `assets` names the manifest files a Download installs (exactly those, never
 *  the whole set); the decision model has its own engine installer instead. */
export const BUILTIN = {
  name: tx('On this PC'), tag: tx('Own PC'),
  note: tx('Runs on this PC. Nothing is uploaded.'),
  models: [
    {
      id: 'conrod-spotter-2b', name: tx('Conrod Spotter'), role: 'vision', group: 'Reads photos', on: true,
      // The pair and its size come from the engine row (`builtin-vision`), so the
      // Download fetches whatever the server would actually load.
      dl: null, assets: null,
    },
    { id: 'conrod-decider-local', name: tx('Conrod Decider'), role: 'decisions', group: 'Makes decisions', dl: null, on: false, assets: null },
  ],
};

/** What each local model costs, one size per model (there is no precision to pick).
 *  The engine's own rows carry the same figures (`total_bytes`, `vramBytes`);
 *  these are what a row without them falls back to. `vram` is the Rust side's
 *  `gating::VRAM_NEEDED` (decider) and `vram_fit::SPOTTER_BYTES` (spotter);
 *  `download` is the pinned pair in scripts/assets.json. */
export const LOCAL_MODEL_FACTS = {
  'conrod-spotter-2b': { download: 2_653_821_304, vram: 3.5 * 2 ** 30 },
  'conrod-decider-local': { download: 2_984_435_328, vram: 4.25 * 2 ** 30 },
};

/** The engine row id each built-in card row reads (never a fuzzy name match:
 *  a cloud "Vision model" health row is NOT the built-in vision model). */
export const BUILTIN_ROW_ID = {
  'conrod-spotter-2b': 'builtin-vision',
  'conrod-decider-local': 'decider',
};

/** One global "How work is shared" control. Its value is the engine's
 *  round_robin / least_busy / random and is written to BOTH strategy keys. */
export const SHARING = [
  { id: 'round_robin', name: tx('Round robin') },
  { id: 'least_busy', name: tx('Least busy') },
  { id: 'random', name: tx('Random') },
];
export const SHARING_HINT = 'Across every enabled service and picked model. Switched-off cards sit out.';
export function sharingValue(settings) {
  const v = String((settings && settings.vlm_strategy) || 'round_robin');
  return SHARING.some((s) => s.id === v) ? v : 'round_robin';
}
/** Pure: the settings patch for choosing a work-sharing mode. Both keys move. */
export function setSharing(value) {
  const v = SHARING.some((s) => s.id === value) ? value : 'round_robin';
  return { vlm_strategy: v, moments_strategy: v };
}

/* ---- price snapshot, indexed by the model ids the dropdowns offer ---- */
const PRICE_BY_ID = (() => {
  const out = {};
  for (const def of Object.values(SERVICE_TYPES))
    for (const m of def.models)
      if (typeof m.pM === 'number') out[m.id] = { pM: m.pM, cM: m.cM };
  return out;
})();

export function fmtUsd(v, deep) {
  if (deep) return v < 0.0001 ? v.toFixed(5) : v.toFixed(4);
  return v < 0.01 ? v.toFixed(4) : v.toFixed(2);
}
/** One picked model's cost object. */
export function photoCost(id) {
  if (PRICE_BY_ID[id] === undefined) return { varies: true }; // honest: unknown price
  const m = PRICE_BY_ID[id];
  if (m.pM === 0 && m.cM === 0) return { free: true };
  if (m.pM < 0 || m.cM < 0) return { varies: true };
  return { usd: (IN_TOK * m.pM + OUT_TOK * m.cM) / 1e6 };
}
/** A cleared "None" (or an empty free-text row) is not a picked model: it must
 *  never be billed or counted in the pool. */
export function isPicked(sel) {
  return Boolean(sel) && String(sel).trim() !== '' && sel !== 'none';
}

/** Card cost line: per photo AND per 1,000, always "est." unless free.
 *  `picked` = [{ id, local }]. A "None" is filtered out first. */
export function costLine(picked = []) {
  const chosen = picked.filter((p) => p && isPicked(p.id));
  if (!chosen.length) return t('Nothing picked yet, so no cost.');
  if (chosen.every((p) => p.local)) return t('Free. Runs on your own computer.');
  const costs = chosen.filter((p) => !p.local).map((p) => photoCost(p.id));
  if (costs.some((c) => c && c.varies)) return t('Price varies: the service picks the model for each photo.');
  const usd = costs.reduce((s, c) => s + (c && c.usd ? c.usd : 0), 0);
  if (usd === 0) return t('Free tier: $0 per photo.');
  return t('est. ${each} per photo · ${thousand} per 1,000 photos', { each: fmtUsd(usd, true), thousand: fmtUsd(usd * 1000, false) });
}

/* ---- a service card, with a per-card Thinking flag that defaults OFF ---- */
function visionModels(type) {
  const def = SERVICE_TYPES[type];
  if (!def) return [];
  return def.models.filter((m) => m.img && (m.role === 'vision' || m.role === 'both'));
}
export function decisionModels(type) {
  const def = SERVICE_TYPES[type];
  if (!def || !def.decisions) return [];
  return def.models.filter((m) => m.role === 'decisions' || m.role === 'both');
}
export function makeCard(type, opts = {}) {
  const c = {
    key: type === 'ollama' ? `ollama-${opts.hostIndex ?? 1}` : type,
    type, enabled: true, thinking: false, reasoning: false, sel: { vision: 'none', decisions: 'none' }, opts: {},
    apiKey: '', url: opts.url ?? (type === 'ollama' ? 'http://localhost:11434' : ''),
    tested: false,
  };
  const vPick = visionModels(type).find((m) => m.on) || visionModels(type)[0];
  const dPick = decisionModels(type).find((m) => m.on && m.role === 'decisions');
  if (vPick) c.sel.vision = vPick.id;
  if (dPick) c.sel.decisions = dPick.id;
  return c;
}
/** The Thinking default for every card. */
export function defaultThinking() { return false; }
function cardReady(card) {
  const def = SERVICE_TYPES[card && card.type];
  if (!def) return false;
  if (def.kind === 'key') return Boolean(card.apiKey);
  return Boolean(card.tested) || (Array.isArray(card.liveModels) && card.liveModels.length > 0);
}

/* ---- which live models fill each dropdown (all honest about gaps) ---- */
export function visionCandidates(type, live = []) {
  if (type === 'ollama') return live.filter((m) => m.vision).map((m) => ({ id: m.name, name: m.name }));
  let list = live;
  if (type === 'openrouter') {
    // Decision routers are capable models too, but they belong in the
    // Decisions dropdown, not Vision (matching the service's own model roles).
    const decisionIds = new Set(decisionModels('openrouter').map((m) => m.id));
    list = live.filter((m) => !decisionIds.has(m.id || m.name));
  }
  const out = list.map((m) => ({ id: m.id || m.name, name: m.name || m.id }));
  // A provider that cannot list models still gets its known capable ones.
  if (!out.length && SERVICE_TYPES[type]) return visionModels(type).map((m) => ({ id: m.id, name: m.id }));
  return out;
}
/**
 * `decisionLive` is the engine's own `decision_models` list: each model keeps what the engine said
 * about it (`image`: sees photos / does not / unknown, `unverified`), and `freeText` is the engine's
 * own "type the id yourself" answer, so none of it is dropped on the way to the dropdown.
 */
export function decisionCandidates(type, live = [], decisionLive = [], { freeText: engineFreeText = false } = {}) {
  const def = SERVICE_TYPES[type];
  if (!def || !def.decisions) return { models: [], freeText: false };
  const named = (m) => {
    const out = { id: m.id || m.model || m.name, name: m.name || m.id || m.model };
    if (m.image !== undefined) out.image = m.image;
    if (m.unverified !== undefined) out.unverified = m.unverified;
    return out;
  };
  // TODO(engine, backend-owned): OpenRouter's decision enumeration is a
  // decision_models command returning the same shape as OpenCode
  // ({ id/model, sees_photos, note? }); both render through this same path.
  // Until that command lands, we fall back to matching decision-capable ids
  // from the live model list, then to an honest free-text row when none match.
  if (type === 'opencode' || type === 'openrouter') {
    const ms = decisionLive.map(named);
    if (ms.length) return { models: ms, freeText: Boolean(engineFreeText) };
    if (type === 'openrouter') {
      const matches = live
        .filter((m) => /decision|decider|jev/i.test((m.id || '') + ' ' + (m.name || '')))
        .map(named);
      return { models: matches, freeText: matches.length === 0 || Boolean(engineFreeText) };
    }
    return { models: decisionModels('opencode').map((m) => ({ id: m.id, name: m.id })), freeText: false };
  }
  // gemini / anthropic / openai: every offered model both sees and decides.
  const out = live.map(named);
  return { models: out.length ? out : decisionModels(type).map((m) => ({ id: m.id, name: m.id })), freeText: false };
}

/** What a decision-model option says about itself beyond its id. */
export function decisionFlag(model) {
  if (!model) return '';
  const flags = [];
  if (model.image === false) flags.push('text only');
  if (model.unverified) flags.push('unverified');
  return flags.length ? ` (${flags.join(', ')})` : '';
}
/** The line under a picked decision model: it only says "sees photos" when the engine did. */
export function decisionMeta(model) {
  if (!model || model.image == null) return model?.unverified ? 'unverified' : '';
  const sees = model.image ? 'sees photos' : 'text only: cannot see photos';
  return model.unverified ? `${sees}, unverified` : sees;
}

/* ---- settings wire helpers (vlm_services / moments_services) ----
   TODO(engine, backend-owned): every service entry now carries a `reasoning`
   boolean (per-service thinking, default false). The backend applies it when it
   builds the VLM request; this UI only reads and writes the field on the two
   service lists. ---- */
const SERVICE_PROVIDER_OF = {
  opencode: 'opencode', openrouter: 'openrouter', ollama: 'ollama',
  gemini: 'gemini', anthropic: 'anthropic', openai: 'openai',
};
export function providerToType(provider) {
  const p = String(provider || '').toLowerCase();
  if (p === 'opencode-go') return 'opencode';
  return SERVICE_PROVIDER_OF[p] || null; // in_process / local = built-in (separate)
}
function cardKeyFor(entry) {
  const type = providerToType(entry && entry.provider);
  if (!type) return null;
  if (type === 'ollama') return String(entry.id || entry.host || 'ollama');
  return type;
}
/** Derive the added service cards from the real settings draft. One card per
 *  service type; one card per host for Ollama. */
export function cardsFromDraft(settings = {}) {
  const groups = new Map();
  const add = (s, cap) => {
    const key = cardKeyFor(s);
    if (!key) return;
    if (!groups.has(key)) groups.set(key, { key, type: providerToType(s.provider), vlm: null, moments: null });
    groups.get(key)[cap] = s;
  };
  arr(settings.vlm_services).forEach((s) => add(s, 'vlm'));
  arr(settings.moments_services).forEach((s) => add(s, 'moments'));
  return [...groups.values()].map((g) => ({
    key: g.key, type: g.type,
    apiKey: String((g.vlm || g.moments || {}).api_key || ''),
    host: String((g.vlm || g.moments || {}).host || ''),
    enabled: (g.vlm || g.moments).enabled !== false,
    // Per-service thinking: the persisted `reasoning` flag (default false).
    reasoning: Boolean((g.vlm || g.moments || {}).reasoning),
    visionSel: String((g.vlm || {}).model || 'none'),
    decisionSel: String((g.moments || {}).model || 'none'),
  }));
}
/** Add a service: seed both service lists with its default picked models. */
export function addService(settings, type, opts = {}) {
  const def = SERVICE_TYPES[type];
  const vlm = arr(settings.vlm_services), moments = arr(settings.moments_services);
  if (!def) return { vlm_services: vlm.slice(), moments_services: moments.slice() };
  const card = makeCard(type, opts);
  const id = type === 'ollama' ? (opts.id || `ollama-${Date.now()}-${Math.floor(Math.random() * 1e4)}`) : type;
  const host = type === 'ollama' ? card.url : '';
  const vRow = { id: type === 'ollama' ? id : `vlm-${type}`, provider: SERVICE_PROVIDER_OF[type], model: card.sel.vision, host, api_key: '', enabled: true, reasoning: false };
  const mRow = { id: type === 'ollama' ? id : `moments-${type}`, provider: SERVICE_PROVIDER_OF[type], model: card.sel.decisions, host, api_key: '', enabled: true, reasoning: false };
  return {
    vlm_services: [...vlm, vRow],
    moments_services: def.decisions ? [...moments, mRow] : moments.slice(),
  };
}
/** Remove a card (all its vlm + moments rows). */
export function removeService(settings, key) {
  const drop = (list) => arr(list).filter((s) => cardKeyFor(s) !== key);
  return { vlm_services: drop(settings.vlm_services), moments_services: drop(settings.moments_services) };
}
/** Patch one card's key/host/enabled or a picked model. Pure. */
export function patchService(settings, key, patch = {}) {
  const map = (list, cap) => arr(list).map((s) => {
    if (cardKeyFor(s) !== key) return s;
    const next = { ...s };
    if ('apiKey' in patch) next.api_key = String(patch.apiKey);
    if ('host' in patch) next.host = String(patch.host);
    if ('enabled' in patch) next.enabled = Boolean(patch.enabled);
    if ('reasoning' in patch) next.reasoning = Boolean(patch.reasoning);
    if (cap === 'vlm' && 'visionSel' in patch) next.model = String(patch.visionSel);
    if (cap === 'moments' && 'decisionSel' in patch) next.model = String(patch.decisionSel);
    return next;
  });
  return { vlm_services: map(settings.vlm_services, 'vlm'), moments_services: map(settings.moments_services, 'moments') };
}

/* ---- helpers: who serves each one, and the anchored popup data ---- */
const VISION_HELPER = 'reads-cars';
export const DECISION_HELPER = 'moments';
/** ctx = { builtinVision:[ids], builtinDecisions:[ids],
 *  cards:[{type,enabled,visionSel,decisionSel,apiKey,tested,liveModels}],
 *  bundled:{ helperId:[{id,ready}] } }. */
export function servingFor(helperId, ctx = {}) {
  const list = [];
  const push = (id, ready) => { if (id && !list.some((x) => x.id === id)) list.push({ id, ready: Boolean(ready) }); };
  const cards = (ctx.cards || []).filter((c) => c.enabled);
  if (helperId === DECISION_HELPER) {
    (ctx.builtinDecisions || []).forEach((id) => push(id, true));
    for (const c of cards) {
      const ready = cardReady(c);
      if (c.decisionSel && c.decisionSel !== 'none') push(c.decisionSel, ready);
      else if (c.type === 'ollama' && c.visionSel && c.visionSel !== 'none') push(c.visionSel, ready);
    }
  } else if (helperId === VISION_HELPER) {
    (ctx.builtinVision || []).forEach((id) => push(id, true));
    for (const c of cards) if (c.visionSel && c.visionSel !== 'none') push(c.visionSel, cardReady(c));
  } else {
    // Non-AI helpers run on Conrod's own bundled models, never a cloud provider.
    (ctx.bundled && ctx.bundled[helperId] ? ctx.bundled[helperId] : []).forEach((m) => push(m.id, m.ready));
  }
  return list;
}
/** Data for the compact "model in use" line + its anchored popup. */
export function modelLine(list) {
  if (!list.length) return { head: null, rest: [], all: [], noModel: true };
  const all = list.map((x) => x.id);
  return { head: all[0], rest: all.slice(1), all, noModel: false };
}
/* ── helper row status: what is true, and what to do ──────────────────────
   One to three plain words on the row, a one-line reason (hover, and small
   text whenever there is something to know), and at most one action. No model
   or engine names on the row; a service name may appear in the reason. Tones:
   'ok' (green dot), 'quiet' (grey), 'warn' (amber, a failed download only). */

/** A failure reason short enough for a small line: its first sentence, cut at a word near 60
 *  characters. The full text stays on hover. */
export function briefReason(message) {
  const text = String(message ?? '').trim();
  if (!text) return t('The download stopped. Try again.');
  // A command or file prefix ("install_models: ") says nothing to a photographer.
  const plain = text.replace(/^(?:[\w.\/-]+:\s+)+/, '') || text;
  const first = (plain.match(/^.*?[.?](?=\s|$)/) || [plain])[0].trim();
  const sentence = first.charAt(0).toUpperCase() + first.slice(1);
  if (sentence.length <= 60) return sentence;
  const cut = sentence.slice(0, 60);
  const space = cut.lastIndexOf(' ');
  return `${(space > 30 ? cut.slice(0, space) : cut.slice(0, 57)).replace(/[\s,.:;]+$/, '')}...`;
}

const offView = () => {
  const reason = t('Switched off. Conrod skips this.');
  return { word: t('Off'), tone: 'quiet', reason, hover: reason, action: null, note: false };
};
const KEEP_OPEN = () => t('Keep Conrod open while it downloads.');
const NOT_OUT = () => t('A moments helper for this PC is not out yet.');
const downloading = (pct) => (pct == null ? t('Downloading') : t('Downloading {pct}%', { pct }));
const dlLabel = (size) => (size ? t('Download {size}', { size }) : t('Download'));
const joinNames = (names) => names.length <= 1 ? (names[0] || '')
  : t('{list} and {last}', { list: names.slice(0, -1).join(', '), last: names[names.length - 1] });

/* ── video memory: the numbers on a row, and what Conrod does instead ─────
   The engine reports a per-model fit; a wanted model with no room gets one
   small line. Plain numbers only, never a model or file name. */
const VRAM_GIB = 2 ** 30;
const vramGb = (bytes) => `${((Number(bytes) || 0) / VRAM_GIB).toFixed(1)} GB`;

/** A video-memory figure rounded UP to one decimal ("4.3 GB"), so a need is never understated. */
export function vramWords(bytes) {
  const gib = (Number(bytes) || 0) / VRAM_GIB;
  return `${(Math.ceil(gib * 10 - 1e-6) / 10).toFixed(1)} GB`;
}

/** A download size in plain decimal gigabytes ("3.0 GB", "640 MB"). */
function downloadWords(bytes) {
  const b = Number(bytes) || 0;
  return b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`;
}

/** The download and video memory a local model needs, in bytes: the engine row's
 *  own figures when it has them, else [`LOCAL_MODEL_FACTS`]. */
export function localModelNeeds(id, row) {
  const facts = LOCAL_MODEL_FACTS[id] || {};
  const total = Number(row?.total_bytes) || 0;
  const vram = Number(row?.vramBytes) || 0;
  return { download: total > 0 ? total : facts.download || 0, vram: vram > 0 ? vram : facts.vram || 0 };
}

/** The one plain line under a local model, the same wording everywhere it is shown:
 *  "About 3.0 GB download · needs about 4.3 GB of video memory" (just the second
 *  half once it is installed). */
export function needsLine(id, row, { installed = false } = {}) {
  const { download, vram } = localModelNeeds(id, row);
  const parts = [];
  if (!installed && download > 0) parts.push(t('About {size} download', { size: downloadWords(download) }));
  if (vram > 0) parts.push(parts.length
    ? t('needs about {size} of video memory', { size: vramWords(vram) })
    : t('Needs about {size} of video memory', { size: vramWords(vram) }));
  return parts.join(' · ');
}

/** "Needs 3.4 GB of video memory, has 2.0 GB." One visual line on a helper row. */
export function vramNeedReason(bytes, cardBytes) {
  const need = Number(bytes) || 0;
  const card = Number(cardBytes) || 0;
  if (need > 0 && card > 0) return t('Needs {need} of video memory, has {card}.', { need: vramGb(need), card: vramGb(card) });
  if (need > 0) return t('Needs {need} of video memory, no usable graphics card.', { need: vramGb(need) });
  if (card > 0) return t('Needs more video memory, has {card}.', { card: vramGb(card) });
  return t('Needs more video memory, no usable graphics card.');
}

/** The one-sentence consequence when a built-in model does not fit. */
export function vramConsequence({ visionFits = true, decisionFits = true } = {}) {
  if (visionFits && decisionFits) return '';
  if (!visionFits && !decisionFits) {
    return t('Conrod may not run both helpers here, so it can use an online helper or read photos on the CPU (slower).');
  }
  if (!visionFits) {
    return t('Conrod may not read photos here, so it can use an online helper or the CPU (slower).');
  }
  return t('Conrod may not be able to judge moments here, so it will use an online helper if one is set up.');
}

/** The AI card's quiet warning line, or null when both built-in models fit. */
export function vramNotice(vram) {
  if (!vram) return null;
  const visionFits = vram.visionFits !== false;
  const decisionFits = vram.decisionFits !== false;
  if (visionFits && decisionFits) return null;
  const card = Number(vram.cardBytes) || 0;
  const has = card > 0 ? t('this PC has {size}.', { size: vramWords(card) }) : t('this PC has no usable graphics card.');
  const detail = [
    visionFits ? '' : t('The photo helper needs about {size} of video memory; {has}', { size: vramWords(LOCAL_MODEL_FACTS['conrod-spotter-2b'].vram), has }),
    decisionFits ? '' : t('The moment judge needs about {size} of video memory; {has}', { size: vramWords(LOCAL_MODEL_FACTS['conrod-decider-local'].vram), has }),
  ].filter(Boolean).join(' ');
  return { visionFits, decisionFits, text: vramConsequence({ visionFits, decisionFits }), detail };
}

/**
 * The status of one helper row. `f` carries only facts the card already has:
 *  - all: `on` (the row's switch);
 *  - bundled helpers: `ready`, `qualityPending` (sharpness tie-break not out yet),
 *    `install` = { running, pct, failed, size } for its missing files;
 *  - 'reads-cars': `pc` = { state: ready|off|missing|unavailable|downloading|failed, size, pct, error },
 *    `online` = [{ service, ready }];
 *  - 'moments': `pcJudge` (the decision model on this PC will answer), `online` = [{ service, ready }],
 *    `carReader` (the engine falls back to the photo reader, and it works), `unreleased`.
 * Returns { word, tone, reason, hover, action: null | { kind, label }, note }; `note` shows the reason as
 * small text; `hover` is the reason in full (a failure's whole message).
 */
export function helperView(helperId, f = {}) {
  if (!f.on) return offView();
  const online = Array.isArray(f.online) ? f.online : [];
  const readyOnline = [...new Set(online.filter((s) => s.ready).map((s) => s.service))];
  const keyless = online.find((s) => !s.ready);
  const view = (word, tone, reason, action = null, note = true, hover = reason) => ({ word, tone, reason, hover, action, note });
  const failedView = (error) => view(t('Download failed'), 'warn', briefReason(error), { kind: 'retry', label: t('Try again') }, true, String(error || '').trim() || briefReason(error));
  // A wanted model that the card cannot hold gets the real numbers, in the
  // amber warn tone. It is not a failed download, and its switch still works.
  const memoryWarn = f.vram && f.vram.fits === false && Number(f.vram.bytes) > 0
    ? view(t('Needs more memory'), 'warn', vramNeedReason(f.vram.bytes, f.vram.card))
    : null;

  if (helperId === DECISION_HELPER) {
    const later = f.unreleased ? ` ${NOT_OUT()}` : '';
    if (f.pcJudge && memoryWarn) return memoryWarn;
    if (f.pcJudge && readyOnline.length) return view(t('Ready'), 'ok', t('Judged on this PC, with {services} as backup.', { services: joinNames(readyOnline) }), null, false);
    if (f.pcJudge) return view(t('Ready'), 'ok', t('Judged on this PC.'), null, false);
    if (readyOnline.length) return view(t('Ready'), 'ok', t('Judged by {services}.', { services: joinNames(readyOnline) }), null, false);
    if (f.carReader) {
      const key = keyless ? ` ${t('Add your {service} key under Advanced to use it instead.', { service: keyless.service })}` : '';
      return view(t('Uses photo reader'), 'ok', `${t('The photo reader reads vehicles only, so it cannot judge moments reliably. Add a moments helper for reliable results.')}${later}${key}`);
    }
    if (keyless) return view(t('Needs a key'), 'quiet', t('Add your {service} key under Advanced to judge moments.', { service: keyless.service }), { kind: 'key', label: t('Add key') });
    return view(t('Skipped for now'), 'quiet', `${t('Nothing can judge moments yet. Switch on Reads subjects, or add an online helper.')}${later}`);
  }

  if (helperId === VISION_HELPER) {
    const pc = f.pc || { state: 'missing' };
    const pcReady = pc.state === 'ready';
    if (pcReady && memoryWarn) return memoryWarn;
    if (pcReady && readyOnline.length) return view(t('Ready'), 'ok', t('Reads subjects on this PC and through {services}.', { services: joinNames(readyOnline) }), null, false);
    if (pcReady) return view(t('Ready'), 'ok', t('Reads subjects on this PC.'), null, false);
    if (readyOnline.length) return view(t('Ready'), 'ok', t('Reads subjects through {services}.', { services: joinNames(readyOnline) }), null, false);
    if (pc.state === 'downloading') return view(downloading(pc.pct), 'quiet', KEEP_OPEN());
    if (pc.state === 'failed') return failedView(pc.error);
    if (keyless) return view(t('Needs a key'), 'quiet', t('Add your {service} key under Advanced to read photos.', { service: keyless.service }), { kind: 'key', label: t('Add key') });
    if (pc.state === 'off') return view('', 'quiet', t('The reader on this PC is switched off.'), { kind: 'use-pc', label: t('Use this PC') });
    if (pc.state === 'unavailable') return view(t('Online only'), 'quiet', t('This PC cannot read photos yet. An online helper can.'), { kind: 'add-helper', label: t('Add helper') });
    return view('', 'quiet', t('Reads subjects on this PC after a one-time download, or add an online helper.'), { kind: 'download', label: dlLabel(pc.size) });
  }

  // Bundled helpers: Conrod's own models on this PC.
  if (f.ready) {
    const reason = f.qualityPending ? t('Runs on this PC. The extra tie-break check is not out yet.') : t('Runs on this PC.');
    return view(t('Ready'), 'ok', reason, null, false);
  }
  const install = f.install || {};
  if (install.running) return view(downloading(install.pct), 'quiet', KEEP_OPEN());
  if (install.failed) return failedView(install.failed);
  return view('', 'quiet', t('Needs a one-time download to run on this PC.'), { kind: 'download', label: dlLabel(install.size) });
}

/* ── who is actually doing the moments (decisions) job ─────────────────────
   One source of truth for every "who serves moments" status. A cloud decision
   service (e.g. OpenCode's JEV) is ready with a key — nothing is installed on
   this PC — while the built-in local model reports its own install state. The
   "Spots moments" helper row, the This PC card's note and the identify screen's
   DECIDER node all read this, so none of them claims "not installed" while a
   cloud service is judging. Setting names are the engine's wire format. */

/** Cloud decision services, keyed by the provider ids the settings use. */
const DECISION_SERVICES = {
  opencode: 'OpenCode', openrouter: 'OpenRouter', gemini: 'Gemini',
  anthropic: 'Anthropic', openai: 'OpenAI',
};

/**
 * Who serves the moments job, in plain words. `localInstalled` is the built-in
 * local decider's install state (the This PC card's "Makes decisions" row); it
 * only matters when no cloud decision service is enabled with a picked model.
 * Returns { path, service, model, label, status, ready, others }.
 */
function cloudDecisions(settings) {
  return cardsFromDraft(settings)
    .filter((c) => c.enabled && c.decisionSel && c.decisionSel !== 'none'
      && c.decisionSel !== 'in_process' && DECISION_SERVICES[c.type])
    .map((c) => ({ service: DECISION_SERVICES[c.type], model: c.decisionSel, ready: Boolean(c.apiKey) }));
}

/** The online services judging moments, as { service, ready } (ready = has its key). */
export function decisionServices(settings = {}) {
  return cloudDecisions(settings).map(({ service, ready }) => ({ service, ready }));
}

/** Whether the moments lane's own seat on this PC is switched on. An enabled
 *  `in_process` entry asks the local decision model explicitly; an empty list with
 *  the built-in Decider on is the same seat, which is the default. */
export function localJudgeEnabled(settings = {}) {
  const list = arr(settings && settings.moments_services);
  if (list.some((s) => {
    const p = String((s && s.provider) || '').toLowerCase();
    return s && s.enabled !== false && (p === 'in_process' || p === 'local');
  })) return true;
  return Boolean(settings && settings.use_decider) && list.length === 0;
}

/** The online services reading cars, as { service, ready }, from the card context `servingFor` uses. */
export function visionServices(cards = []) {
  return (Array.isArray(cards) ? cards : [])
    .filter((c) => c && c.enabled && SERVICE_TYPES[c.type] && isPicked(c.visionSel))
    .map((c) => ({ service: SERVICE_TYPES[c.type].name, ready: cardReady(c) }));
}

export function momentsStatus(settings = {}, localInstalled = false) {
  const cloud = cloudDecisions(settings);
  if (cloud.length) {
    const first = cloud[0];
    return {
      path: 'cloud', service: first.service, model: first.model,
      label: t('{model} via {service}', { model: first.model, service: first.service }),
      status: first.ready ? t('Ready') : t('Needs a key'), ready: first.ready,
      others: cloud.slice(1).map((c) => t('{model} via {service}', { model: c.model, service: c.service })),
    };
  }
  return {
    path: 'local', service: null, model: localInstalled ? 'conrod-decider-local' : null,
    label: t('On this PC'), status: localInstalled ? t('Ready') : t('Not downloaded'),
    ready: Boolean(localInstalled), others: [],
  };
}

/* ---- pool count + one-line summary strip ---- */
export function poolCount(ctx = {}) {
  const builtinVision = (ctx.builtinVision || []).filter(isPicked);
  const builtinDecisions = (ctx.builtinDecisions || []).filter(isPicked);
  let n = builtinVision.length + builtinDecisions.length;
  let svc = n ? 1 : 0;
  for (const c of (ctx.cards || [])) {
    if (!c.enabled) continue;
    let joined = 0;
    if (isPicked(c.visionSel)) joined++;
    if (isPicked(c.decisionSel)) joined++;
    if (joined) { svc++; n += joined; }
  }
  return { n, svc };
}
export function summaryText(ctx = {}) {
  const p = poolCount(ctx);
  const routing = (SHARING.find((s) => s.id === ctx.routing) || SHARING[0]).name.toLowerCase();
  if (!p.n) return { text: t('No models in the pool. Enable a service and pick its models.'), dot: 'amber' };
  return { text: t('{models} ready across {services}, shared {routing}', { models: tn('{n} model', '{n} models', p.n, { n: p.n }), services: tn('{n} service', '{n} services', p.svc, { n: p.svc }), routing }), dot: 'ok' };
}

/* ── interpreting the REAL engine check commands ──────────────────────────
   openrouter_check / openCodeCheck / ollama_models resolve with { ok:false,
   error } on a bad key or { ok:false, online:false, error } on an offline
   host; provider_models resolves with { models:[], error }. A rejected promise
   carries the same plain reason. `ready` is true only on a clean reply, so the
   Test button can never claim "Ready" for a service that refused us. Pure, so
   the failure-surfacing behaviour is unit-testable without the engine. */
export function checkOutcome(res, err) {
  const plain = (v) => {
    if (v == null) return t('The service did not answer.');
    if (typeof v === 'string') return v.trim() || t('The service did not answer.');
    if (typeof v === 'object') {
      const field = v.error ?? v.message;
      if (field != null && String(field).trim()) return String(field).trim();
    }
    return t('The service did not answer.');
  };
  let reason = err != null ? plain(err) : null;
  if (!reason && res && typeof res === 'object') {
    const failed = res.ok === false || res.online === false
      || (typeof res.error === 'string' && res.error.trim() !== '');
    if (failed) reason = res.error ? plain(res.error) : plain(res);
  }
  return { ready: !reason, reason: reason || '' };
}

/* ── built-in rows: the engine's model manifest, not invented flags ─────────
   Each row reads its OWN engine row by stable id (`builtin-vision`, `decider`).
   `downloaded` is disk truth (the verified files exist), separate from `ready`
   (serving: the decider is downloaded but switched off, so ready=false while
   downloaded=true). A cloud service's "Vision model" health row (file:'vlm')
   can never stand in for the built-in model. `available:false` means no pinned
   source exists yet: the row says "not available yet", with no Download. */
const BUILTIN_MATCH = {
  'conrod-spotter-2b': ['vision', 'spotter', 'qwen'],
  'conrod-decider-local': ['decision', 'decider'],
};
/** Whether Conrod's built-in Qwen3-VL vision runner is enabled in `vlm_services`. */
export function builtinVisionEnabled(settings = {}) {
  const list = arr(settings && settings.vlm_services);
  if (list.length) {
    return list.some((s) => s && String(s.provider || '').toLowerCase() === 'builtin' && s.enabled !== false);
  }
  return String((settings && settings.vlm_provider) || '').toLowerCase() === 'builtin';
}

/** Return an updated `vlm_services` array with the built-in vision service enabled or disabled. */
export function setBuiltinVision(settings = {}, enabled = true) {
  const list = arr(settings && settings.vlm_services);
  const idx = list.findIndex((s) => s && String(s.provider || '').toLowerCase() === 'builtin');
  if (idx >= 0) {
    return list.map((s, i) => (i === idx ? { ...s, enabled: Boolean(enabled), model: s.model || 'conrod-spotter-2b' } : s));
  }
  if (!enabled) return list.slice();
  return [
    ...list,
    {
      id: 'vlm-builtin',
      provider: 'builtin',
      model: 'conrod-spotter-2b',
      host: '',
      api_key: '',
      key_kind: 'auto',
      enabled: true,
      reasoning: false,
    },
  ];
}

export function builtinRowStates(models = [], useDecider = false, useBuiltinVision = true) {
  const rows = Array.isArray(models) ? models : [];
  const rowFor = (id) => {
    const want = BUILTIN_ROW_ID[id];
    // Preferred: the engine's stable row id.
    const byId = rows.find((m) => m && m.id === want);
    if (byId) return byId;
    // Legacy rows (no id): match the local model row by name/file, but NEVER a
    // cloud service row (file:'vlm') or a service-labelled health row.
    const needles = BUILTIN_MATCH[id];
    return rows.find((m) => {
      if (!m || m.id || String(m.file || '') === 'vlm') return false;
      const name = String(m.name || '').toLowerCase();
      const file = String(m.file || '').toLowerCase();
      return needles.some((n) => name.includes(n) || file.includes(n));
    });
  };
  const stateOf = (id) => {
    const row = rowFor(id);
    const downloaded = Boolean(row && (row.downloaded ?? row.ready));
    const available = !row || row.available !== false;
    return { downloaded, available };
  };
  const vision = stateOf('conrod-spotter-2b');
  const decision = stateOf('conrod-decider-local');
  return {
    'conrod-spotter-2b': {
      downloaded: vision.downloaded,
      on: vision.downloaded && Boolean(useBuiltinVision),
      available: vision.available,
    },
    'conrod-decider-local': {
      downloaded: decision.downloaded,
      on: decision.downloaded && Boolean(useDecider),
      available: decision.available,
    },
  };
}

/* ── the plain choice view: On this PC / Other helper ──────────────────────
   The default Settings card shows two choices in photographer words. Every
   model id, dropdown, sharing mode and per-service switch stays behind the
   Advanced disclosure; the answers below are the only default-view copy. */

export const PC_CHOICE = {
  title: tx('On this PC'),
  cost: tx('Free. Nothing leaves your computer.'),
};
export const ONLINE_CHOICE = {
  title: tx('Other helper'),
  cost: tx('Paid per photo for an online service. A service on this PC is free.'),
};

/** Which choice is doing the work: both may run at once (work is shared). */
export function choiceState({ pc = false, online = false } = {}) {
  if (pc && online) return 'both';
  if (online) return 'online';
  if (pc) return 'pc';
  return 'none';
}
/** One plain line for the state above. No model names. `pcInstalled` says the
 *  built-in models are on disk but their switch is off, so "nothing is set up"
 *  would be wrong. `helpers` are the active "other helper" rows, so the line
 *  names the source actually picked instead of assuming it is online. */
export function choiceLine(state, { pcInstalled = false, helpers = [] } = {}) {
  const active = (Array.isArray(helpers) ? helpers : []).filter((h) => h && h.name);
  const names = joinNames(active.map((h) => String(h.name)));
  const allLocal = active.length > 0 && active.every((h) => h.local);
  switch (state) {
    case 'pc': return t('Photos are read on this PC.');
    case 'online':
      if (!names) return t('Photos are read by your online helper.');
      return allLocal
        ? t('Photos are read by {helper} on this PC.', { helper: names })
        : t('Photos are read by {helper}.', { helper: names });
    case 'both':
      return names
        ? t('Photos are read on this PC and by {helper}.', { helper: names })
        : t('Photos are read on this PC and by your online helper.');
    default: return pcInstalled
      ? t('The helper on this PC is downloaded but switched off.')
      : t('Nothing is set up yet. Pick one of the two below.');
  }
}

/** A short, rounded download size for the plain card (2.6 GB, 430 MB). */
export function plainSize(bytes) {
  const b = Number(bytes) || 0;
  if (b >= 1e9) return `${(Math.floor(b / 1e8) / 10).toFixed(1)} GB`;
  return `${Math.round(b / 1e6)} MB`;
}

/** The plain state of the built-in model on this PC. `action` tells the card
 *  which one control to show: download / retry / the on-off switch / none. */
export function pcChoice({ downloaded = false, on = false, available = true, running = false, failed = null, size = null, progress = null, vram = '', both = false } = {}) {
  // `vram` is a plain figure such as "3.5 GB" (see vramWords); without it the line says nothing about memory.
  // `both` says the figure covers the Spotter and the Decider, so no smaller single-model number appears.
  const memory = vram
    ? (both ? t('needs up to {vram} with both models', { vram }) : t('needs about {vram} of video memory', { vram }))
    : '';
  const sizeLine = [size ? t('About {size} download', { size }) : t('Free to use'), memory].filter(Boolean).join(' · ');
  if (running) return {
    state: 'busy', status: t('Downloading'),
    detail: [size ? t('About {size}', { size }) : '', progress].filter(Boolean).join(' · ') || t('Keep Conrod open.'),
    action: 'none',
  };
  if (downloaded) return { state: 'ready', status: on ? t('Ready on this PC') : t('Downloaded, switched off'), detail: memory, action: 'switch' };
  if (available === false) return { state: 'unavailable', status: t('Not out yet'), detail: t('The online helper does this job for now.'), action: 'none' };
  if (failed) return { state: 'failed', status: t('Download failed'), detail: String(failed), action: 'retry' };
  return { state: 'missing', status: t('Not downloaded'), detail: sizeLine, action: 'download' };
}

/** True for an Ollama-style host on this machine: localhost, 127.x or ::1. */
export function isLoopbackHost(host) {
  const raw = String(host || '').trim().toLowerCase();
  if (!raw) return false;
  const bare = raw.replace(/^[a-z]+:\/\//, '');
  const name = bare.startsWith('[')
    ? bare.slice(1, bare.indexOf(']'))
    : bare.split('/')[0].split(':')[0];
  return name === 'localhost' || name === '::1' || name === '0.0.0.0' || /^127\./.test(name);
}

/** The plain rows for the Online helper card: service name and its cost line,
 *  with the model ids left out. `active` means at least one enabled service is
 *  set up (key or host) and has a model picked, so it can do the work. `local`
 *  marks a host on this PC, never called online. */
export function onlineChoice(cards = []) {
  const services = (Array.isArray(cards) ? cards : [])
    .filter((c) => c && SERVICE_TYPES[c.type])
    .map((c) => {
      const def = SERVICE_TYPES[c.type];
      const picks = [];
      if (isPicked(c.visionSel)) picks.push({ id: c.visionSel, local: c.type === 'ollama' });
      if (def.decisions && isPicked(c.decisionSel)) picks.push({ id: c.decisionSel, local: false });
      const setUp = def.kind === 'host' ? Boolean(c.host) : Boolean(c.apiKey);
      return {
        key: c.key,
        name: def.name,
        local: c.type === 'ollama' && isLoopbackHost(c.host),
        cost: picks.length ? costLine(picks) : t('Nothing picked yet, so no cost.'),
        needsKey: !setUp,
        active: c.enabled !== false && picks.length > 0 && setUp,
      };
    });
  return { services, active: services.some((s) => s.active) };
}

/** Honest download progress from the engine's real byte counts. `total` of 0
 *  (or missing) is truly unknown: an indeterminate bar, never a fake percent. */
export function downloadProgress(done, total) {
  const d = Number(done) || 0;
  const totalBytes = Number(total) || 0;
  const gb = (b) => (b / 2 ** 30).toFixed(b < 10 * 2 ** 30 ? 2 : 1);
  if (totalBytes <= 0) return { known: false, pct: null, label: t('Downloading…') };
  const pct = Math.max(0, Math.min(100, Math.round((d / totalBytes) * 100)));
  return { known: true, pct, label: t('{done} GB of {total} GB · {percent}%', { done: gb(d), total: gb(totalBytes), percent: pct }) };
}

/* ── reader packs: the Settings list, in plain photographer words ───────────
   A pack row is the engine's `pack_row` (`models_status.catalogue`): name,
   `reads`, size, video memory, published flag and disk truth. Everything below
   is pure so the same labels and button rules are unit-tested. The stock model
   never appears here: it is the fallback, not a reader a photographer picks. */

export const PACK_AUTO = 'auto';
export const PACK_SECTION = {
  title: tx('Reader packs'),
  sub: tx("Each reader is trained for one kind of subject. Conrod picks one from the album's shoot type."),
};

/** The reader rows, in catalogue order, with the stock fallback removed. */
export function readerPacks(rows = []) {
  return arr(rows).filter((row) => row && row.pack && row.isStock !== true);
}

/** "Reads cars, motorcycles, trucks and buses." The row's own subject nouns. */
export function packReads(row) {
  const names = packReadNames(row);
  return names.length ? t('Reads {names}.', { names: joinNames(names) }) : '';
}

/** What a reader reads, as plain words ("cars and bikes"), so a screen can put
 *  them into its own translated sentence. The engine's nouns are English wire
 *  words; the known ones are translated here, anything else is left as it is. */
const READ_NOUNS = {
  cars: tx('cars'),
  motorcycles: tx('motorcycles'),
  trucks: tx('trucks'),
  buses: tx('buses'),
  people: tx('people'),
  faces: tx('faces'),
  expressions: tx('expressions'),
  pets: tx('pets'),
  athletes: tx('athletes'),
  ball: tx('ball'),
  horse: tx('horse'),
  rider: tx('rider'),
  'horse and rider': tx('horse and rider'),
  birds: tx('birds'),
  mammals: tx('mammals'),
  rooms: tx('rooms'),
  exteriors: tx('exteriors'),
  defects: tx('defects'),
  anything: tx('anything'),
};

export function packReadNames(row) {
  return arr(row && row.reads).filter(Boolean).map((name) => {
    const word = String(name);
    const known = READ_NOUNS[word];
    return known === undefined ? word : t(known);
  });
}

/** The Download all button's two parts, so a screen can translate the label. */
export function downloadAllParts(rows = []) {
  const total = missingPacks(rows).reduce((sum, row) => sum + (Number(row.total_bytes) || 0), 0);
  return { size: total > 0 ? packSizeWords(total) : '' };
}

/** A pack's size in one decimal of decimal GB ("2.7 GB", "640 MB"). */
export function packSizeWords(bytes) {
  const b = Number(bytes) || 0;
  return b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : `${Math.round(b / 1e6)} MB`;
}

/** The size and memory line under a pack, from the same helpers as the built-in
 *  rows: "About 2.7 GB download · needs about 3.4 GB of video memory". */
export function packNeedsLine(row, { installed = false } = {}) {
  return needsLine((row && (row.pack || row.id)) || '', row, { installed });
}

/** The pack that will read right now: the Settings choice when it is installed,
 *  else the default reader the engine uses (the vehicles pair when present). */
export function activePackId(settings = {}, rows = []) {
  const list = readerPacks(rows);
  const word = String((settings && settings.vlm_pack) || '').trim();
  if (word && word.toLowerCase() !== PACK_AUTO) {
    return list.some((row) => row.pack === word) ? word : null;
  }
  const fallback = list.find((row) => row.pack === 'vehicles' && row.downloaded);
  return fallback ? fallback.pack : null;
}

/** One pack's plain state. `install` is `models_status.install` (the active
 *  download), `queue` its waiting row ids. Words match the Settings copy:
 *  Not out yet, Queued, Downloading 42%, Not downloaded, Ready, In use,
 *  Download failed. */
export function packState(row, { install = null, queue = [], activeId = null } = {}) {
  if (!row) return { state: 'unavailable', word: t('Not out yet'), pct: null, detail: '', inUse: false };
  if (row.published === false || row.available === false) {
    return { state: 'unavailable', word: t('Not out yet'), pct: null, detail: '', inUse: false };
  }
  if (install && install.id === row.id && install.error) {
    return { state: 'failed', word: t('Download failed'), pct: null, detail: briefReason(install.error), inUse: false };
  }
  if (install && install.id === row.id) {
    const prog = downloadProgress(install.done, install.total);
    const pct = prog.known ? prog.pct : null;
    return {
      state: 'downloading',
      word: pct == null ? t('Downloading') : t('Downloading {pct}%', { pct }),
      pct,
      detail: prog.label,
      inUse: false,
    };
  }
  if (arr(queue).includes(row.id)) {
    return { state: 'queued', word: t('Queued'), pct: null, detail: '', inUse: false };
  }
  if (row.downloaded) {
    const inUse = Boolean(activeId) && row.pack === activeId;
    return { state: inUse ? 'in-use' : 'installed', word: inUse ? t('In use') : t('Ready'), pct: null, detail: '', inUse };
  }
  return { state: 'missing', word: t('Not downloaded'), pct: null, detail: '', inUse: false };
}

/** Whether any install is running or waiting: the shared busy rule. */
export function packsBusy({ install = null, queue = [] } = {}) {
  return Boolean(install && !install.error) || arr(queue).length > 0;
}

/** Which buttons a pack row shows. A download or a retry starts work, so the
 *  card disables it while another install is running. Delete stays available
 *  for an installed pack that is not the one reading. */
export function packActions(row, view, { busy = false } = {}) {
  const state = view && view.state;
  const none = { download: false, use: false, remove: false, retry: false, disabled: false };
  if (!row || state === 'unavailable' || state === 'downloading' || state === 'queued') return none;
  if (state === 'failed') return { ...none, retry: true, disabled: busy };
  if (state === 'installed' || state === 'in-use') {
    return { ...none, use: state !== 'in-use', remove: state !== 'in-use', disabled: false };
  }
  return { ...none, download: true, disabled: busy };
}

/** The published readers still missing, for Download all. */
export function missingPacks(rows = []) {
  return readerPacks(rows).filter((row) => row.published !== false && row.available !== false && !row.downloaded);
}

/** "Download all (2.7 GB)", or plain "Download all" when nothing is missing. */
export function downloadAllLabel(rows = []) {
  const total = missingPacks(rows).reduce((sum, row) => sum + (Number(row.total_bytes) || 0), 0);
  return total > 0 ? t('Download all ({size})', { size: packSizeWords(total) }) : t('Download all');
}

/** The row ids Download all sends, in catalogue order. */
export function downloadAllIds(rows = []) {
  return missingPacks(rows).map((row) => row.id);
}

/** The Reader control's options: automatic first, then every published reader. */
export function readerOptions(rows = []) {
  return [
    { id: PACK_AUTO, name: t('Choose from the shoot type') },
    ...readerPacks(rows)
      .filter((row) => row.published !== false && row.available !== false)
      .map((row) => ({ id: row.pack, name: row.name || row.pack })),
  ];
}
