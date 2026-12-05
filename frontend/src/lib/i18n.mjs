// Translation + locale runtime for the Conrod frontend.
//
// Gettext style: the English text is the key, so every existing screen keeps its
// wording when no catalog is loaded. Catalogs live in `src/locales/<code>.json`
// and are loaded on demand (one fixed `import()` per locale, never a template
// string, so Vite can split them). English has no catalog.
//
// Key conventions (see docs/i18n-glossary.md):
//   t('Settings')                        -> key "Settings"
//   t('Stop', vars, 'button')            -> key "button|Stop" (context, same
//                                           English word needing another sense)
//   tn('1 photo', '{n} photos', n, vars) -> key "1 photo|{n} photos", value
//                                           {"one": "...", "other": "..."} and
//                                           any further CLDR categories.
//   tx('Newest first')                   -> no-op marker for a data-table source
//                                           that a screen translates later with t()
// A plural key with a context is "<context>|<one>|<other>".
//
// Missing key, missing plural category, bad catalog or no catalog: the English
// text is returned, never a blank and never the key id.

export const LOCALES = Object.freeze([
  { code: 'en', name: 'English' },
  { code: 'es', name: 'Español' },
  { code: 'de', name: 'Deutsch' },
  { code: 'fr', name: 'Français' },
  { code: 'ja', name: '日本語' },
  { code: 'pt-BR', name: 'Português (Brasil)' },
  { code: 'zh-Hans', name: '简体中文' },
  { code: 'tr', name: 'Türkçe' },
]);

export const LOCALE_CODES = Object.freeze(LOCALES.map((l) => l.code));
export const AUTO = 'auto';
export const STORAGE_KEY = 'conrod.locale';

/** Every catalog the app can fetch. `en` is the source, so it has no file. */
const CATALOG_LOADERS = {
  es: () => import('../locales/es.json', { with: { type: 'json' } }),
  de: () => import('../locales/de.json', { with: { type: 'json' } }),
  fr: () => import('../locales/fr.json', { with: { type: 'json' } }),
  ja: () => import('../locales/ja.json', { with: { type: 'json' } }),
  'pt-BR': () => import('../locales/pt-BR.json', { with: { type: 'json' } }),
  'zh-Hans': () => import('../locales/zh-Hans.json', { with: { type: 'json' } }),
  tr: () => import('../locales/tr.json', { with: { type: 'json' } }),
};

const catalogCache = new Map();
const listeners = new Set();
let choice = AUTO;
let locale = 'en';
/** Counts switches so two quick picks cannot apply out of order: the last one wins. */
let localeRequest = 0;

/** Map a browser language tag to one of our locales. Anything unknown is English. */
export function normalizeLocale(tag) {
  const raw = String(tag ?? '').trim().toLowerCase().replace(/_/g, '-');
  if (!raw) return 'en';
  if (raw === 'pt-br' || raw.startsWith('pt')) return 'pt-BR';
  if (raw.startsWith('zh')) return 'zh-Hans';
  if (raw.startsWith('es')) return 'es';
  if (raw.startsWith('de')) return 'de';
  if (raw.startsWith('fr')) return 'fr';
  if (raw.startsWith('ja')) return 'ja';
  if (raw.startsWith('tr')) return 'tr';
  return 'en';
}

/** The system language, as one of our locales. */
export function detectLocale() {
  const nav = typeof navigator !== 'undefined' ? navigator : undefined;
  return normalizeLocale(nav?.language || nav?.languages?.[0] || 'en');
}

function readStoredChoice() {
  try {
    if (typeof localStorage === 'undefined') return null;
    const value = localStorage.getItem(STORAGE_KEY);
    if (value === AUTO) return AUTO;
    return LOCALE_CODES.includes(value) ? value : null;
  } catch {
    return null;
  }
}

function storeChoice(value) {
  try {
    if (typeof localStorage !== 'undefined') localStorage.setItem(STORAGE_KEY, value);
  } catch {
    // Private mode or a full quota: the choice still applies for this session.
  }
}

/** Load a catalog once. A broken or missing file is simply no catalog. */
async function ensureCatalog(code) {
  if (code === 'en') return null;
  if (catalogCache.has(code)) return catalogCache.get(code);
  const loader = CATALOG_LOADERS[code];
  if (!loader) {
    catalogCache.set(code, {});
    return {};
  }
  try {
    const mod = await loader();
    const data = mod?.default ?? mod ?? {};
    const catalog = data && typeof data === 'object' ? data : {};
    catalogCache.set(code, catalog);
    return catalog;
  } catch {
    catalogCache.set(code, {});
    return {};
  }
}

function applyDocumentLang() {
  try {
    if (typeof document !== 'undefined' && document.documentElement) {
      document.documentElement.lang = locale;
    }
  } catch {
    // No DOM (node tests, a worker): nothing to announce.
  }
}

function notify() {
  for (const fn of [...listeners]) {
    try {
      fn();
    } catch {
      // One broken subscriber must not stop the rest.
    }
  }
}

/** Subscribe to locale changes. Returns an unsubscribe function. */
export function subscribe(fn) {
  listeners.add(fn);
  return () => { listeners.delete(fn); };
}

/** The locale in use, resolved: always one of LOCALE_CODES. */
export function getLocale() {
  return locale;
}

/** What the user chose: a locale code, or 'auto' to follow the system language. */
export function getLocaleChoice() {
  return choice;
}

/**
 * Switch language. `code` is a locale code or 'auto'. The choice is kept in
 * localStorage `conrod.locale`. Its catalog is loaded before the locale and the
 * subscribers change, so the screen never switches in two steps: the select and
 * the body take the new language together. Two quick picks cannot interleave;
 * the last one wins.
 */
export function setLocale(code) {
  const next = code === AUTO ? AUTO : (LOCALE_CODES.includes(code) ? code : 'en');
  const resolved = next === AUTO ? detectLocale() : next;
  const request = ++localeRequest;
  const commit = () => {
    choice = next;
    storeChoice(next);
    if (resolved !== locale) {
      locale = resolved;
      applyDocumentLang();
    }
    notify();
  };
  // A catalog already in hand (or English, which has none) can move at once. The
  // first switch to a language has to fetch first, so nothing renders half done.
  if (resolved === 'en' || catalogCache.has(resolved)) {
    commit();
    return locale;
  }
  void ensureCatalog(resolved).then(() => {
    if (request !== localeRequest) return;
    commit();
  });
  return locale;
}

/** Fill `{name}` placeholders from `vars`. Missing values stay visible, never blank. */
export function interpolate(text, vars) {
  if (!vars) return text;
  return String(text).replace(/\{([A-Za-z0-9_]+)\}/g, (whole, name) => (
    vars[name] === undefined || vars[name] === null ? whole : String(vars[name])
  ));
}

function catalog() {
  return catalogCache.get(locale) ?? {};
}

/** Catalog key for a t() call: optional context, then the English text. */
export function keyFor(text, context) {
  return context ? `${context}|${text}` : String(text);
}

/** Catalog key for a tn() call. */
export function pluralKeyFor(one, other, context) {
  return context ? `${context}|${one}|${other}` : `${one}|${other}`;
}

/**
 * Mark English `text` for translation. This is a no-op at runtime: it returns
 * its argument unchanged. Use it in data tables whose values reach the screen
 * through `t(variable)` later, so the extractor sees the English source text.
 */
export function tx(text) {
  return text;
}

/**
 * Translate English `text`, filling `{name}` placeholders.
 * `context` disambiguates one English word with two senses ("button|Stop").
 */
export function t(text, vars, context) {
  const key = keyFor(text, context);
  const value = catalog()[key];
  const english = String(text);
  return interpolate(typeof value === 'string' ? value : english, vars);
}

/**
 * Pick a plural form with Intl.PluralRules and translate it.
 * `tn('1 photo', '{n} photos', n, { n })` uses catalog key
 * "1 photo|{n} photos" whose value is an object such as
 * {"one": "1 foto", "other": "{n} fotos"}.
 */
export function tn(one, other, n, vars, context) {
  const key = pluralKeyFor(one, other, context);
  const value = catalog()[key];
  let text;
  if (value && typeof value === 'object') {
    let category = 'other';
    try {
      category = new Intl.PluralRules(locale).select(n);
    } catch {
      category = n === 1 ? 'one' : 'other';
    }
    text = value[category] ?? value.other;
    if (typeof text !== 'string') text = n === 1 ? one : other;
  } else {
    text = n === 1 ? one : other;
  }
  return interpolate(text, vars);
}

/** Locale-aware number for display. English keeps the en-GB grouping the app has always shown. */
export function fmtNumber(n, options) {
  try {
    return new Intl.NumberFormat(locale === 'en' ? 'en-GB' : locale, options).format(Number(n) || 0);
  } catch {
    return String(n);
  }
}

/** Locale-aware date. `value` is a Date or epoch milliseconds. */
export function fmtDate(value, options) {
  const date = value instanceof Date ? value : new Date(value);
  try {
    return new Intl.DateTimeFormat(locale === 'en' ? 'en-GB' : locale, options ?? { day: 'numeric', month: 'short', year: 'numeric' }).format(date);
  } catch {
    return date.toISOString().slice(0, 10);
  }
}

/** A locale-aware list: "cars and bikes", "Autos und Motorräder", "voitures et motos". */
export function listFormat(items) {
  const list = (Array.isArray(items) ? items : []).map((item) => String(item ?? '')).filter(Boolean);
  if (!list.length) return '';
  try {
    return new Intl.ListFormat(locale === 'en' ? 'en-GB' : locale, { style: 'long', type: 'conjunction' }).format(list);
  } catch {
    return list.join(', ');
  }
}

/** Locale-aware short duration: "45 s", "2 min", "1.5 h". */
export function fmtDuration(seconds) {
  const s = Math.max(0, Number(seconds) || 0);
  if (s < 90) return `${fmtNumber(Math.ceil(s))} s`;
  if (s < 5400) return `${fmtNumber(Math.ceil(s / 60))} min`;
  return `${fmtNumber(Math.round((s / 3600) * 10) / 10)} h`;
}

/** Test seam: replace a catalog without touching the network. */
export function __setCatalogForTests(code, catalogValue) {
  catalogCache.set(code, catalogValue && typeof catalogValue === 'object' ? catalogValue : {});
  if (code === locale) notify();
}

// Initial choice: a remembered one, else the system language. The catalog for a
// non-English start loads in the background; screens show English until it lands.
const stored = readStoredChoice();
choice = stored ?? AUTO;
locale = choice === AUTO ? detectLocale() : choice;
applyDocumentLang();
void ensureCatalog(locale).then(notify);
