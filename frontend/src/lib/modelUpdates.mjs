/*
 * Model updates in the photographer's words: the Settings card's rows ("A
 * newer Conrod Spotter is ready (2.7 GB)"), the one line on what changed, when
 * Conrod last looked, and the state of an install in flight. Pure, so
 * `node --test` imports it without a DOM.
 */
import { t, tn } from './i18n.mjs';
import { plainSize } from './aiCard.mjs';

/** `v4-q8_0` -> { version: 4, quant: 'q8_0' }; anything else -> nulls. */
export function parseTag(tag) {
  const match = /^v(\d+)-([a-z0-9_.]+)$/.exec(String(tag ?? ''));
  return match ? { version: Number(match[1]), quant: match[2] } : { version: null, quant: null };
}

/** The bits a build keeps per weight: `q4_k_m` -> 4, `q8_0` -> 8, `f16` -> 16. */
export function quantBits(quant) {
  const match = /^[qf](\d+)/.exec(String(quant ?? ''));
  return match ? Number(match[1]) : null;
}

/** "8-bit", "4-bit": how a photographer can tell two builds apart. */
export function quantWords(quant) {
  const bits = quantBits(quant);
  return bits ? t('{bits}-bit', { bits }) : String(quant ?? '');
}

/** The row's headline, with the download size. */
export function updateHeadline(update) {
  const name = update?.name || t('Conrod model');
  const size = plainSize(update?.total_bytes ?? 0);
  if (update?.kind === 'new_variant') {
    const from = quantBits(parseTag(update.from).quant);
    const to = quantBits(parseTag(update.to).quant);
    if (from && to && to < from) return t('A smaller {name} is available ({size})', { name, size });
    if (from && to && to > from) return t('A fuller {name} is available ({size})', { name, size });
    return t('Another build of {name} is available ({size})', { name, size });
  }
  return t('A newer {name} is ready ({size})', { name, size });
}

/** One plain line on what changed. */
export function updateWhat(update) {
  const from = parseTag(update?.from);
  const to = parseTag(update?.to);
  switch (update?.kind) {
    case 'changed':
      return t('An improved build of the version you have. Your settings stay as they are.');
    case 'newer_version':
      if (from.version != null && to.version != null) {
        return t('Version {from} to version {to}. Your settings stay as they are.', { from: from.version, to: to.version });
      }
      return t('A newer version. Your settings stay as they are.');
    case 'new_variant': {
      const bits = quantBits(to.quant);
      const fromBits = quantBits(from.quant);
      if (bits && fromBits && bits < fromBits) {
        return t('{bits} build: smaller and needs less video memory, and may read a little less exactly.', { bits: quantWords(to.quant) });
      }
      if (bits && fromBits && bits > fromBits) {
        return t('{bits} build: larger and needs more video memory, and may read a little more exactly.', { bits: quantWords(to.quant) });
      }
      return t('The same version, built another way.');
    }
    default:
      return '';
  }
}

/** "Last checked 3 hours ago", from seconds since 1970 and now in milliseconds. */
export function lastCheckedLine(checkedAt, nowMs = Date.now()) {
  if (!checkedAt) return t('Not checked yet');
  const seconds = Math.max(0, Math.floor(nowMs / 1000 - Number(checkedAt)));
  if (seconds < 60) return t('Last checked just now');
  const minutes = Math.floor(seconds / 60);
  if (minutes < 60) return tn('Last checked 1 minute ago', 'Last checked {n} minutes ago', minutes, { n: minutes });
  const hours = Math.floor(minutes / 60);
  if (hours < 24) return tn('Last checked 1 hour ago', 'Last checked {n} hours ago', hours, { n: hours });
  const days = Math.floor(hours / 24);
  if (days === 1) return t('Last checked yesterday');
  return tn('Last checked 1 day ago', 'Last checked {n} days ago', days, { n: days });
}

/** The install tracker row an update reports against. */
export function progressRow(update) {
  return `update:${update?.model ?? ''}`;
}

/** Is any update downloading right now (per the engine's install tracker)? */
export function updateInstalling(install) {
  return Boolean(install && !install.error && String(install.id ?? '').startsWith('update:'));
}

/**
 * One row's state: `ready` (Update button), `installing` (with pct), `failed`
 * (the engine's reason), or `waiting` (another download is running, so the
 * button is off).
 */
export function updateRowState(update, install) {
  const row = progressRow(update);
  if (install && install.id === row) {
    if (install.error) return { state: 'failed', pct: null, error: String(install.error) };
    const total = Number(install.total) || 0;
    const pct = total > 0 ? Math.min(100, Math.floor((Number(install.done) || 0) * 100 / total)) : null;
    return { state: 'installing', pct, error: null };
  }
  if (install && !install.error) return { state: 'waiting', pct: null, error: null };
  return { state: 'ready', pct: null, error: null };
}

/** "Updated to Conrod Spotter version 5." after a finished install. */
export function updatedLine(updated) {
  if (!updated?.name) return null;
  const version = parseTag(updated.to).version;
  return version != null
    ? t('Updated to {name} version {version}.', { name: updated.name, version })
    : t('Updated to {name}.', { name: updated.name });
}

/** Updates worth a dot: changed or newer models, not another build of the same one. */
export function waitingCount(updates) {
  return (Array.isArray(updates) ? updates : []).filter((u) => u && u.kind !== 'new_variant').length;
}

/** Whether the Settings entry shows its small blue dot. */
export function settingsDot(status) {
  return Number(status?.modelUpdates ?? 0) > 0;
}

/**
 * Everything the card renders from the `updates` snapshot and the install
 * tracker: the rows (newer and changed first), the last-checked line, a
 * shown error, and the "Updated to" line once the list is clear.
 */
export function updatesView(snapshot, install, nowMs = Date.now()) {
  const list = Array.isArray(snapshot?.updates) ? snapshot.updates : [];
  const order = { newer_version: 0, changed: 1, new_variant: 2 };
  const rows = [...list]
    .sort((a, b) => (order[a.kind] ?? 3) - (order[b.kind] ?? 3))
    .map((update) => ({
      id: update.id,
      update,
      headline: updateHeadline(update),
      what: updateWhat(update),
      ...updateRowState(update, install),
    }));
  const recent = snapshot?.updated && nowMs / 1000 - Number(snapshot.updated.at || 0) < 24 * 3600;
  return {
    rows,
    checking: Boolean(snapshot?.checking),
    enabled: snapshot?.enabled !== false,
    checked: lastCheckedLine(snapshot?.checkedAt, nowMs),
    error: snapshot?.error ? String(snapshot.error) : null,
    updated: rows.length === 0 && recent ? updatedLine(snapshot.updated) : null,
    upToDate: rows.length === 0 && !snapshot?.error && Boolean(snapshot?.checkedAt),
  };
}
