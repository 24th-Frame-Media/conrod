/* Panel layout state for the one-shell frame: which of the sidebar, the inspector and the filmstrip show, and how
   wide they are, per mode. Pure, so node --test can pin it. The defaults follow the window; a person's own toggle
   or drag always wins and is remembered per mode. */

export const LAYOUT_MODES = ['library', 'grid', 'loupe', 'compare', 'settings', 'progress'];
export const PANELS = ['side', 'insp', 'strip'];

/** Which panels a mode can have at all. */
const APPLICABLE = {
  library: ['side'],
  grid: ['side', 'insp'],
  loupe: ['side', 'insp', 'strip'],
  compare: ['side', 'insp', 'strip'],
  settings: ['side'],
  progress: ['side'],
};

export const SIDE_MIN = 200;
/** The sidebar is the same width on every screen and every window size unless the person drags it. */
export const SIDE_DEFAULT = 248;
export const INSP_MIN = 280;
export const STRIP_MIN = 88;
/** Below this window width the layout is compact; from LARGE_WIDTH up it steps up once. */
export const COMPACT_WIDTH = 1600;
export const LARGE_WIDTH = 2400;

export const panelsOf = (mode) => APPLICABLE[mode] ?? APPLICABLE.library;

export const sideMax = (vw) => Math.max(248, Math.round(vw * 0.25));
export const inspMax = (vw) => Math.max(320, Math.round(vw * 0.3));
export const stripMax = (vh) => Math.max(STRIP_MIN, Math.round(vh * 0.25));

const clamp = (n, lo, hi) => Math.min(hi, Math.max(lo, Math.round(n)));
export const clampSide = (w, vw) => clamp(w, SIDE_MIN, sideMax(vw));
export const clampInsp = (w, vw) => clamp(w, INSP_MIN, inspMax(vw));
export const clampStrip = (h, vh) => clamp(h, STRIP_MIN, stripMax(vh));

/** What shows, and how big, when the person has not chosen yet. */
export function defaultsFor(mode, vw, vh) {
  const compact = vw < COMPACT_WIDTH;
  const large = vw >= LARGE_WIDTH;
  const viewing = mode === 'loupe' || mode === 'compare';
  const panels = panelsOf(mode);
  return {
    sideHidden: viewing,
    inspHidden: !panels.includes('insp') || (mode === 'grid' && compact),
    stripHidden: !panels.includes('strip'),
    sideW: clampSide(SIDE_DEFAULT, vw),
    inspW: clampInsp(large ? 360 : compact && viewing ? 288 : 320, vw),
    stripH: clampStrip(large ? 140 : compact ? 96 : 120, vh),
  };
}

/** The stored choices (only what the person changed) laid over the defaults, widths clamped to the window. */
export function resolveLayout(mode, vw, vh, stored) {
  const base = defaultsFor(mode, vw, vh);
  const s = stored ?? {};
  const panels = panelsOf(mode);
  return {
    sideHidden: panels.includes('side') && typeof s.sideHidden === 'boolean' ? s.sideHidden : base.sideHidden,
    inspHidden: !panels.includes('insp') ? true : typeof s.inspHidden === 'boolean' ? s.inspHidden : base.inspHidden,
    stripHidden: !panels.includes('strip') ? true : typeof s.stripHidden === 'boolean' ? s.stripHidden : base.stripHidden,
    sideW: typeof s.sideW === 'number' ? clampSide(s.sideW, vw) : base.sideW,
    inspW: typeof s.inspW === 'number' ? clampInsp(s.inspW, vw) : base.inspW,
    stripH: typeof s.stripH === 'number' ? clampStrip(s.stripH, vh) : base.stripH,
  };
}

export const layoutKey = (mode) => `conrod.layout.${mode}`;

/** Read stored choices back, dropping anything that is not the right shape. */
export function parseLayout(raw) {
  if (!raw) return {};
  let data;
  try { data = JSON.parse(raw); } catch { return {}; }
  if (!data || typeof data !== 'object') return {};
  const out = {};
  for (const key of ['sideHidden', 'inspHidden', 'stripHidden']) if (typeof data[key] === 'boolean') out[key] = data[key];
  for (const key of ['sideW', 'inspW', 'stripH']) if (typeof data[key] === 'number' && Number.isFinite(data[key])) out[key] = data[key];
  return out;
}

const HIDDEN = { side: 'sideHidden', insp: 'inspHidden', strip: 'stripHidden' };

/** Flip one panel. A panel the mode does not have is left alone. */
export function togglePanel(mode, resolved, panel) {
  if (!panelsOf(mode).includes(panel)) return {};
  return { [HIDDEN[panel]]: !resolved[HIDDEN[panel]] };
}

/**
 * The backslash key: if any panel shows, hide them all and remember which; if none show, bring back the same set
 * (or every panel the mode has when nothing was remembered). Returns the patch and the new `away` memory.
 */
export function toggleAll(mode, resolved, away) {
  const panels = panelsOf(mode);
  const shown = panels.filter((p) => !resolved[HIDDEN[p]]);
  if (shown.length > 0) {
    return { patch: Object.fromEntries(shown.map((p) => [HIDDEN[p], true])), away: shown };
  }
  const back = (away ?? []).filter((p) => panels.includes(p));
  const set = back.length > 0 ? back : panels;
  return { patch: Object.fromEntries(set.map((p) => [HIDDEN[p], false])), away: null };
}

/** The layout mode for a page: the album pages follow the review view. */
export function layoutMode(page, view) {
  if (page === 'Library') return 'library';
  if (page === 'Settings') return 'settings';
  if (page === 'Scan' || page === 'Identify') return 'progress';
  return view === 'loupe' ? 'loupe' : view === 'compare' ? 'compare' : 'grid';
}

/** The inspector sits over the photos instead of beside them, in a compact window's grid. */
export const inspectorOverlays = (mode, vw) => mode === 'grid' && vw < COMPACT_WIDTH;

/** Sidebar sections remember open or closed per mode: Library and Loupe keep their own. */
export const sectionKey = (mode, id) => `conrod.side.${mode}.${id}`;
export const parseSectionOpen = (raw, fallback) => (raw === '1' ? true : raw === '0' ? false : fallback);

/** Thumbnail width steps for the size slider, in px. Albums open on 340, bursts on 280. */
export const CELL_STEPS = [200, 240, 280, 340, 420];
export const DEFAULT_CELL = { albums: 340, bursts: 280 };

/** The step nearest a stored width, so an old or odd value still lands on the slider. */
export function cellIndex(width) {
  let best = 0;
  for (let i = 1; i < CELL_STEPS.length; i++) if (Math.abs(CELL_STEPS[i] - width) < Math.abs(CELL_STEPS[best] - width)) best = i;
  return best;
}

/** One + or - press: the next width up or down, held at the ends. */
export function stepCell(width, delta) {
  const i = Math.min(CELL_STEPS.length - 1, Math.max(0, cellIndex(width) + Math.sign(delta)));
  return CELL_STEPS[i];
}

export const parseCell = (raw, fallback) => {
  const n = Number(raw);
  return Number.isFinite(n) && n > 0 ? CELL_STEPS[cellIndex(n)] : fallback;
};
