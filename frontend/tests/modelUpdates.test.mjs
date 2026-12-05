import test from 'node:test';
import assert from 'node:assert/strict';
import {
  lastCheckedLine, parseTag, quantBits, quantWords, settingsDot, updateHeadline, updateInstalling,
  updateRowState, updateWhat, updatedLine, updatesView, waitingCount,
} from '../src/lib/modelUpdates.mjs';

const newer = {
  id: 'spotter:newer:v5-q8_0:5e5e', model: 'spotter', kind: 'newer_version', name: 'Conrod Spotter',
  from: 'v4-q8_0', to: 'v5-q8_0', total_bytes: 2_750_000_000, files: [],
};
const changed = { ...newer, id: 'decider:changed:v4-q8_0:cc', model: 'decider', kind: 'changed', name: 'Conrod Decider', to: 'v4-q8_0', total_bytes: 2_165_040_512 };
const smaller = { ...newer, id: 'decider:variant:v4-q4_k_m:4b', model: 'decider', kind: 'new_variant', name: 'Conrod Decider', to: 'v4-q4_k_m', total_bytes: 1_270_000_000 };

test('tags and quantisations read as versions and bits', () => {
  assert.deepEqual(parseTag('v4-q8_0'), { version: 4, quant: 'q8_0' });
  assert.deepEqual(parseTag('v12-q4_k_m'), { version: 12, quant: 'q4_k_m' });
  assert.deepEqual(parseTag('nonsense'), { version: null, quant: null });
  assert.equal(quantBits('q4_k_m'), 4);
  assert.equal(quantBits('f16'), 16);
  assert.equal(quantBits('weird'), null);
  assert.equal(quantWords('q8_0'), '8-bit');
});

test('each kind of update has a plain headline with its size', () => {
  assert.equal(updateHeadline(newer), 'A newer Conrod Spotter is ready (2.7 GB)');
  assert.equal(updateHeadline(changed), 'A newer Conrod Decider is ready (2.1 GB)');
  assert.equal(updateHeadline(smaller), 'A smaller Conrod Decider is available (1.2 GB)');
  assert.equal(updateHeadline({ ...smaller, from: 'v4-q4_k_m', to: 'v4-q8_0' }), 'A fuller Conrod Decider is available (1.2 GB)');
});

test('the one line says what changed without jargon', () => {
  assert.equal(updateWhat(newer), 'Version 4 to version 5. Your settings stay as they are.');
  assert.match(updateWhat(changed), /improved build of the version you have/);
  assert.match(updateWhat(smaller), /^4-bit build: smaller and needs less video memory/);
  for (const u of [newer, changed, smaller]) {
    assert.ok(!/q8_0|q4_k_m|gguf|sha/i.test(updateWhat(u) + updateHeadline(u)), 'no file jargon');
    assert.ok(!(updateWhat(u) + updateHeadline(u)).includes('\u2014'), 'no em dashes');
  }
});

test('last checked reads in minutes, hours and days', () => {
  const now = 1_800_000_000_000;
  const at = (secondsAgo) => now / 1000 - secondsAgo;
  assert.equal(lastCheckedLine(null, now), 'Not checked yet');
  assert.equal(lastCheckedLine(at(20), now), 'Last checked just now');
  assert.equal(lastCheckedLine(at(60), now), 'Last checked 1 minute ago');
  assert.equal(lastCheckedLine(at(25 * 60), now), 'Last checked 25 minutes ago');
  assert.equal(lastCheckedLine(at(3 * 3600 + 100), now), 'Last checked 3 hours ago');
  assert.equal(lastCheckedLine(at(30 * 3600), now), 'Last checked yesterday');
  assert.equal(lastCheckedLine(at(4 * 86400), now), 'Last checked 4 days ago');
  assert.equal(lastCheckedLine(at(-50), now), 'Last checked just now', 'a clock ahead is not the future');
});

test('a row is ready, installing with its percent, waiting on another download, or failed', () => {
  assert.deepEqual(updateRowState(newer, null), { state: 'ready', pct: null, error: null });
  assert.deepEqual(updateRowState(newer, { id: 'update:spotter', done: 1_375_000_000, total: 2_750_000_000 }), { state: 'installing', pct: 50, error: null });
  assert.equal(updateRowState(newer, { id: 'pack:people', done: 1, total: 2 }).state, 'waiting');
  assert.equal(updateRowState(newer, { id: 'pack:people', done: 1, total: 2, error: 'x' }).state, 'ready', 'an old failure elsewhere does not block');
  const failed = updateRowState(newer, { id: 'update:spotter', done: 1, total: 2, error: 'Not enough disk space' });
  assert.equal(failed.state, 'failed');
  assert.equal(failed.error, 'Not enough disk space');
  assert.equal(updateInstalling({ id: 'update:decider', done: 0, total: 1 }), true);
  assert.equal(updateInstalling({ id: 'decider', done: 0, total: 1 }), false);
});

test('only newer and changed models wait for a dot; a variant is just offered', () => {
  assert.equal(waitingCount([newer, changed, smaller]), 2);
  assert.equal(waitingCount([smaller]), 0);
  assert.equal(waitingCount(null), 0);
  assert.equal(settingsDot({ modelUpdates: 1 }), true);
  assert.equal(settingsDot({ modelUpdates: 0 }), false);
  assert.equal(settingsDot(null), false);
});

test('the card view orders newer first, and says Updated once the list is clear', () => {
  const now = 1_800_000_000_000;
  const snapshot = { enabled: true, checking: false, checkedAt: now / 1000 - 3 * 3600, error: null, updates: [smaller, changed, newer], waiting: 2, updated: null };
  const view = updatesView(snapshot, null, now);
  assert.deepEqual(view.rows.map((r) => r.update.kind), ['newer_version', 'changed', 'new_variant']);
  assert.equal(view.checked, 'Last checked 3 hours ago');
  assert.equal(view.upToDate, false);
  assert.equal(view.updated, null);
  const done = updatesView({ ...snapshot, updates: [], updated: { model: 'spotter', name: 'Conrod Spotter', to: 'v5-q8_0', at: now / 1000 - 60 } }, null, now);
  assert.equal(done.updated, 'Updated to Conrod Spotter version 5.');
  assert.equal(done.upToDate, true);
  const old = updatesView({ ...snapshot, updates: [], updated: { model: 'spotter', name: 'Conrod Spotter', to: 'v5-q8_0', at: now / 1000 - 3 * 86400 } }, null, now);
  assert.equal(old.updated, null, 'yesterday\'s news is not repeated');
  assert.equal(updatedLine({ name: 'Conrod Decider', to: 'odd' }), 'Updated to Conrod Decider.');
  assert.equal(updatedLine(null), null);
  const failed = updatesView({ ...snapshot, updates: [], error: 'Could not reach Hugging Face to check for model updates (offline).' }, null, now);
  assert.match(failed.error, /Could not reach Hugging Face/);
  assert.equal(failed.upToDate, false);
  assert.equal(updatesView(null, null, now).checked, 'Not checked yet');
  assert.equal(updatesView({ ...snapshot, enabled: false }, null, now).enabled, false);
});
