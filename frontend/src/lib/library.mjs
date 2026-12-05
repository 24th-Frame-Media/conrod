// Pure helpers for the Library redesign (docs/plans/library-redesign.md).
// Self-contained on purpose: no imports, so `node --test` can load it without a
// bundler and the grouping / filtering / label logic stays easy to pin down in
// tests. The small formatters mirror frontend/src/lib/format.ts.
import { fmtDate, fmtNumber, t, tx } from './i18n.mjs';

export const STATUS_OPTIONS = [
  { value: 'all', label: tx('All statuses') },
  { value: 'ready', label: tx('Ready to review') },
  { value: 'scanning', label: tx('Scanning') },
  { value: 'queued', label: tx('Queued') },
  { value: 'stopped', label: tx('Stopped') },
  { value: 'retry', label: tx('Some photos failed') },
];

export const SORT_OPTIONS = [
  { value: 'newest', label: tx('Newest first') },
  { value: 'oldest', label: tx('Oldest first') },
  { value: 'name', label: tx('Name A–Z') },
  { value: 'photos', label: tx('Most photos') },
];

// ── tiny formatters (mirrors of format.ts) ──
/** The count nouns, marked for the catalog tool: they reach t() through `plural()`
 *  as variables, so the extractor cannot see them at the call sites. */
export const COUNT_NOUNS = Object.freeze({
  album: tx('album'), albums: tx('albums'), copy: tx('copy'), copies: tx('copies'),
  frame: tx('frame'), frames: tx('frames'), photo: tx('photo'), photos: tx('photos'),
  setting: tx('setting'), settings: tx('settings'),
});

export const plural = (n, one, many = `${one}s`) => t('{count} {noun}', { count: fmtNumber(n), noun: t(n === 1 ? one : many) });
export const pct = (done, total) => (total > 0 ? Math.min(100, Math.round((done * 100) / total)) : 0);
export const shortDate = (unix) => fmtDate(unix * 1000);
export const hiddenCopies = (copies) => (copies ? t(' · {copies} hidden', { copies: plural(copies, 'copy', 'copies') }) : '');
export const queueLabel = (position) => {
  const n = position + 1;
  const s = n % 100 >= 11 && n % 100 <= 13 ? 'th' : (['th', 'st', 'nd', 'rd'][n % 10] ?? 'th');
  return t('Queued · {position} in line', { position: `${n}${s}` });
};
export const albumCount = (n) => plural(n, 'album');
export const groupTitle = (name, count) => t('{group} · {count}', { group: name, count: fmtNumber(count) });

// ── the album wall's scale ──
/** Cover cards never get narrower than this, whatever the thumbnail slider says. */
export const GRID_MIN = 320;
/** A lone album is capped at this many cells, then centred, so one card is not a wall. */
export const LONE_SCALE = 1.5;

/** The shortest track: the slider's cell, but never under a readable card. */
export const gridMin = (cell) => Math.max(GRID_MIN, cell);

/** The grid template the album wall uses: as many columns as fit, every one the same width. */
export const gridTemplate = (cell) =>
  `repeat(auto-fill, minmax(min(100%, max(${GRID_MIN}px, ${cell}px)), 1fr))`;

/** How many whole columns fit a content width, for measuring the card size. */
export const gridColumns = (contentWidth, cell, gap) => {
  const min = gridMin(cell);
  return Math.max(1, Math.floor((contentWidth + gap) / (min + gap)));
};

/** The width one card gets in a full row: every column is a 1fr share of the content. */
export const gridCardWidth = (contentWidth, cell, gap) => {
  const columns = gridColumns(contentWidth, cell, gap);
  return Math.round((contentWidth - gap * (columns - 1)) / columns);
};

/** The cap for a group holding one album: at most one and a half cells, centred. */
export const loneCardWidth = (cell) => cell * LONE_SCALE;

// ── state classification ──
/** One bucket per album state. The engine's queue wins over the stored status. */
export function statusBucket(job, ctx = {}) {
  const queue = ctx.queue ?? [];
  if (job.total === 0) return 'empty';
  if (job.status === 'scanning') return 'scanning';
  if (queue.includes(job.id) || job.status === 'queued') return 'queued';
  if (job.status === 'error') return 'error';
  if (job.status === 'done_errors') return 'retry';
  if (job.status === 'incomplete' || job.status === 'stopped') return 'stopped';
  if (job.status === 'indexed') return 'indexed';
  return 'done';
}

/** Needs attention is everything that is not a finished / indexed album. */
export function isAttention(job, ctx) {
  const b = statusBucket(job, ctx);
  return b !== 'done' && b !== 'indexed';
}

export function matchesSearch(job, search) {
  const q = String(search ?? '').trim().toLowerCase();
  return !q || job.label.toLowerCase().includes(q);
}

/** The status select filters both groups by bucket. */
export function matchesStatus(job, status, ctx) {
  if (!status || status === 'all') return true;
  const b = statusBucket(job, ctx);
  if (status === 'ready') return b === 'done' || b === 'indexed';
  if (status === 'scanning') return b === 'scanning' || b === 'empty';
  if (status === 'queued') return b === 'queued';
  if (status === 'stopped') return b === 'stopped';
  if (status === 'retry') return b === 'retry' || b === 'error';
  return true;
}

export function visibleJobs(jobs, options) {
  const { search = '', status = 'all', activeJob = null, queue = [] } = options || {};
  const ctx = { activeJob, queue };
  return jobs.filter((j) => matchesSearch(j, search) && matchesStatus(j, status, ctx));
}

/**
 * The one status filter's counts, in option order. The sidebar list and the
 * visible cards both use `matchesStatus`, so a count can never disagree with
 * what selecting that row shows. `all` is the reset and counts every album.
 */
export function statusCounts(jobs, ctx = {}) {
  return STATUS_OPTIONS.map((o) => ({
    ...o,
    count: jobs.filter((j) => matchesStatus(j, o.value, ctx)).length,
  }));
}

const sortCompare = (a, b, sort) => {
  if (sort === 'oldest') return a.created_at - b.created_at;
  if (sort === 'name') return a.label.localeCompare(b.label);
  if (sort === 'photos') return b.total - a.total;
  return b.created_at - a.created_at; // newest (default)
};

/**
 * Split into the two labelled rows. Needs attention keeps a fixed precedence
 * (active → empty → queue order → stopped → errors); the chosen sort breaks ties
 * inside each band and orders the Ready to review row.
 */
export function groupAlbums(jobs, options) {
  const { activeJob = null, queue = [], sort = 'newest' } = options || {};
  const ctx = { activeJob, queue };
  const attention = [], ready = [];
  for (const job of jobs) (isAttention(job, ctx) ? attention : ready).push(job);
  const rank = (job) => {
    const b = statusBucket(job, ctx);
    if (b === 'scanning') return job.id === activeJob ? 0 : 1;
    if (b === 'empty') return 2;
    if (b === 'queued') return 10 + (queue.indexOf(job.id) < 0 ? 999 : queue.indexOf(job.id));
    if (b === 'stopped') return 1000;
    return 2000; // retry / error
  };
  attention.sort((a, b) => rank(a) - rank(b) || sortCompare(a, b, sort));
  ready.sort((a, b) => sortCompare(a, b, sort));
  return { attention, ready };
}

// ── one card's whole anatomy ──
/**
 * Plain description of an album card: chip, primary action, meta line, badge,
 * placeholder and cover bar. `opts` carries the live scan numbers already
 * computed in the component (percent, stage, eta) plus queue / active context,
 * so this stays pure. Every returned object has the same keys.
 */
export function cardView(job, opts = {}) {
  const ctx = { activeJob: opts.activeJob ?? null, queue: opts.queue ?? [] };
  const bucket = statusBucket(job, ctx);
  const queuePosition = opts.queuePosition ?? ctx.queue.indexOf(job.id);
  const percent = opts.percent ?? pct(job.done, job.total);
  const left = Math.max(0, job.total - job.done);
  // A killed identify leaves a finished scan with unread subjects. That is a
  // reading stop, not a stopped scan: offer the Identify screen, never a rescan.
  const scanComplete = job.total > 0 && job.done >= job.total;
  const identifyStopped = bucket === 'stopped' && scanComplete && job.identify_resume_stage != null;
  let chip = { text: '', tone: 'ready' };
  let primary = { label: '', action: 'open', hint: '' };
  let meta = shortDate(job.created_at) + hiddenCopies(job.copies);
  let badge = job.total === 0 ? null : plural(job.total, 'photo');
  let placeholder = false, bar = false;
  let why = '';
  const scanningElsewhere = Boolean(opts.scanningElsewhere);

  switch (bucket) {
    case 'empty':
      chip = { text: t('No photos yet'), tone: 'warn' };
      primary = { label: t('Watch scan'), action: 'open', hint: '' };
      meta = t('Importing · no photos yet');
      placeholder = true;
      break;
    case 'scanning':
      chip = { text: t('Scanning · {percent}%', { percent }) + (opts.stage ? ` · ${opts.stage}` : '') + (opts.eta ? ` · ${opts.eta}` : ''), tone: 'busy' };
      primary = { label: t('Watch scan'), action: 'open', hint: '' };
      bar = true;
      break;
    case 'queued':
      chip = { text: queueLabel(queuePosition < 0 ? 0 : queuePosition), tone: 'warn' };
      primary = { label: t('Remove from queue'), action: 'unqueue', hint: '' };
      meta = t('Starts when the current scan finishes');
      break;
    case 'stopped':
      chip = identifyStopped
        ? { text: t('Identify stopped'), tone: 'warn' }
        : { text: t('Stopped at {percent}% · {frames} left', { percent, frames: plural(left, 'frame') }), tone: 'warn' };
      primary = identifyStopped
        ? { label: t('Resume identify'), action: 'identify', hint: '' }
        : scanningElsewhere
          ? { label: t('Add to queue'), action: 'resume', hint: t('Starts when the current scan finishes.') }
          : { label: t('Resume scan'), action: 'resume', hint: '' };
      break;
    case 'retry':
      chip = { text: t('{photos} could not be read', { photos: plural(job.errors ?? 0, 'photo') }), tone: 'bad' };
      primary = { label: t('Try the failed photos again'), action: 'resume', hint: '' };
      why = job.error_samples?.[0]?.trim() ?? '';
      break;
    case 'error':
      chip = { text: t('Folder not reachable'), tone: 'bad' };
      primary = { label: t('Resume scan'), action: 'resume', hint: '' };
      meta = t('Nothing already measured is lost.');
      break;
    case 'indexed':
      chip = { text: t('Ready to cull'), tone: 'ready' };
      primary = { label: t('Suggest culls'), action: 'resume', hint: '' };
      break;
    case 'done':
    default:
      chip = { text: t('Ready to review'), tone: 'ready' };
      primary = { label: t('Open review'), action: 'open', hint: '' };
      break;
  }
  return { bucket, chip, primary, meta, badge, placeholder, bar, percent, why };
}

/**
 * The card's `...` menu: the album actions the engine already exposes. Open
 * and Scan again are disabled while the album is scanning, waiting its turn,
 * or has no photos yet; Rename and Forget stay usable (Forget's confirm warns
 * about the active album and the queue). Every item is wired, never a stub.
 */
export function albumMenu(job, ctx = {}) {
  const bucket = statusBucket(job, ctx);
  const noResults = bucket === 'empty' || bucket === 'scanning' || bucket === 'queued';
  return [
    { id: 'open', label: tx('Open review'), disabled: noResults },
    { id: 'rename', label: tx('Rename album'), disabled: false },
    { id: 'rescan', label: tx('Scan again'), disabled: noResults },
    { id: 'forget', label: tx('Forget album'), danger: true, disabled: false },
  ];
}

// ── the sticky status strip ──
const ERROR_COPY = {
  folder_unreachable: (label) => t('{album} is not reachable. Is its drive connected? Then press Resume scan. Nothing already measured is lost.', { album: label }),
  disk_full: () => t("The drive with Conrod's saved previews is full. Clear them in Settings, System, then press Resume. Nothing already measured is lost."),
  exiftool_missing: () => t('ExifTool was not found, so focus points cannot be read. Cull will use the sharpest subject instead.'),
  no_gpu: () => t('No graphics card found. Conrod finds subjects on the processor instead, more slowly.'),
};
export function errorBanner(label, kind = 'folder_unreachable') {
  return (ERROR_COPY[kind] ?? ERROR_COPY.folder_unreachable)(label);
}

/** Right-hand setup wording; null when every model is ready. */
export function setupLine(setup) {
  if (!setup || !setup.needed) return null;
  return t('Setup needed: {ready} of {total} downloads ready', { ready: setup.ready, total: setup.total });
}

/**
 * The strip's left-hand work line. `scan` is the running album's live numbers
 * ({ label, percent, stage?, eta? }) or null; `queueLabels` are the waiting
 * albums in order; `error` is { label, kind } | null; `elsewhere` is true when a
 * scan runs and other unfinished albums can be queued.
 */
export function stripWork(opts = {}) {
  if (opts.error) return { text: errorBanner(opts.error.label, opts.error.kind), tone: 'bad', watch: false };
  const scan = opts.scan ?? null;
  const waiting = opts.queueLabels ?? [];
  if (scan && opts.elsewhere) {
    return { text: t('A scan is running on {album}. Other albums can be added to the queue.', { album: scan.label }), tone: 'busy', watch: true };
  }
  if (scan) {
    const bits = [t('Scanning {album}', { album: scan.label }), `${scan.percent}%`];
    if (scan.stage) bits.push(scan.stage);
    if (scan.eta) bits.push(scan.eta);
    return { text: bits.join(' · '), tone: 'busy', watch: true };
  }
  if (waiting.length) {
    return { text: t('{albums} waiting to scan · {album} starts next', { albums: plural(waiting.length, 'album'), album: waiting[0] }), tone: 'warn', watch: false };
  }
  return { text: t('No scan running'), tone: 'idle', watch: false };
}
