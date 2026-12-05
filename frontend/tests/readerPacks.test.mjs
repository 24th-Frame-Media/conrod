import test from 'node:test';
import assert from 'node:assert/strict';
import {
  PACK_AUTO, PACK_SECTION, activePackId, downloadAllIds, downloadAllLabel, missingPacks,
  packActions, packNeedsLine, packReads, packSizeWords, packsBusy, packState,
  readerOptions, readerPacks,
} from '../src/lib/aiCard.mjs';

const GB = 1e9;
const row = (pack, extra = {}) => ({
  id: `pack:${pack}`,
  pack,
  name: pack,
  reads: ['cars', 'bikes'],
  published: true,
  available: true,
  downloaded: false,
  total_bytes: 2_653_821_304,
  vramBytes: 3.5 * 2 ** 30,
  ...extra,
});

const rows = [
  row('vehicles'),
  row('people', { downloaded: true }),
  row('sport', { published: false, available: false, total_bytes: 0, name: 'Sport' }),
  row('stock', { isStock: true, downloaded: true }),
];

test('reader packs keep catalogue order, drop the stock fallback, and never show a model id', () => {
  assert.deepEqual(readerPacks(rows).map((r) => r.pack), ['vehicles', 'people', 'sport']);
  assert.deepEqual(readerPacks([]), []);
  assert.equal(PACK_SECTION.title, 'Reader packs');
  assert.match(PACK_SECTION.sub, /shoot type/);
  const all = readerPacks(rows);
  for (const r of all) assert.doesNotMatch(`${r.name} ${packReads(r)}`, /\bgguf\b|q8|quant/i);
  assert.equal(packReads(row('vehicles')), 'Reads cars and bikes.');
  assert.equal(packReads(row('people', { reads: ['people', 'faces', 'expressions', 'pets'] })), 'Reads people, faces, expressions and pets.');
  assert.equal(packReads({}), '');
});

test('pack states use the exact plain words for every state', () => {
  const vehicles = row('vehicles');
  assert.equal(packState(vehicles).word, 'Not downloaded');
  assert.equal(packState(vehicles, { install: { id: 'pack:vehicles', done: 1_061_528_522, total: 2_653_821_304 } }).word, 'Downloading 40%');
  assert.equal(packState(vehicles, { queue: ['pack:vehicles'] }).word, 'Queued');
  assert.equal(packState(vehicles, { install: { id: 'pack:vehicles', done: 1, total: 10, error: 'Not enough disk space.' } }).word, 'Download failed');
  assert.equal(packState(row('people', { downloaded: true })).word, 'Ready');
  assert.equal(packState(row('people', { downloaded: true }), { activeId: 'people' }).word, 'In use');
  assert.equal(packState(row('sport', { published: false })).word, 'Not out yet');
  assert.equal(packState(row('sport', { available: false })).word, 'Not out yet');
  assert.equal(packState(null).word, 'Not out yet');

  const progress = packState(vehicles, { install: { id: 'pack:vehicles', done: 1_061_528_522, total: 2_653_821_304 } });
  assert.equal(progress.state, 'downloading');
  assert.equal(progress.pct, 40);
  assert.match(progress.detail, /GB of .*GB · 40%/);
  assert.doesNotMatch(progress.detail, /\u2014/);
});

test('which buttons show: download, use, delete, retry, and none while not out yet', () => {
  const missing = packState(row('vehicles'));
  assert.deepEqual(packActions(row('vehicles'), missing), { download: true, use: false, remove: false, retry: false, disabled: false });
  assert.deepEqual(packActions(row('vehicles'), missing, { busy: true }), { download: true, use: false, remove: false, retry: false, disabled: true });

  const installed = packState(row('people', { downloaded: true }));
  assert.deepEqual(packActions(row('people', { downloaded: true }), installed), { download: false, use: true, remove: true, retry: false, disabled: false });

  const inUse = packState(row('people', { downloaded: true }), { activeId: 'people' });
  assert.deepEqual(packActions(row('people', { downloaded: true }), inUse), { download: false, use: false, remove: false, retry: false, disabled: false });

  const failed = packState(row('vehicles'), { install: { id: 'pack:vehicles', done: 1, total: 2, error: 'Disk full.' } });
  assert.deepEqual(packActions(row('vehicles'), failed), { download: false, use: false, remove: false, retry: true, disabled: false });

  const gone = packState(row('sport', { published: false }));
  assert.deepEqual(packActions(row('sport', { published: false }), gone), { download: false, use: false, remove: false, retry: false, disabled: false });
  assert.deepEqual(packActions(null, null), { download: false, use: false, remove: false, retry: false, disabled: false });
});

test('Download all sums only the missing published readers and carries the total', () => {
  assert.deepEqual(missingPacks(rows).map((r) => r.pack), ['vehicles']);
  assert.equal(downloadAllLabel(rows), 'Download all (2.7 GB)');
  assert.deepEqual(downloadAllIds(rows), ['pack:vehicles']);
  assert.equal(downloadAllLabel([row('people', { downloaded: true })]), 'Download all');
  assert.deepEqual(downloadAllIds([]), []);
  // The stock fallback is never in the total.
  assert.equal(downloadAllLabel([row('stock', { isStock: true, total_bytes: 9 * GB })]), 'Download all');
  assert.equal(packSizeWords(2_653_821_304), '2.7 GB');
  assert.equal(packSizeWords(640_000_000), '640 MB');
});

test('the busy rule holds while an install runs or a job waits', () => {
  assert.equal(packsBusy({}), false);
  assert.equal(packsBusy({ install: { id: 'pack:vehicles', error: null } }), true);
  assert.equal(packsBusy({ install: { id: 'pack:vehicles', error: 'Disk full.' } }), false);
  assert.equal(packsBusy({ queue: ['pack:people'] }), true);
});

test('the Reader choice names the active pack, auto included', () => {
  assert.equal(activePackId({ vlm_pack: 'auto' }, [row('vehicles', { downloaded: true })]), 'vehicles');
  assert.equal(activePackId({ vlm_pack: 'auto' }, rows), null, 'auto falls to the hidden stock model unless the default reader is installed');
  assert.equal(activePackId({ vlm_pack: 'people' }, rows), 'people');
  assert.equal(activePackId({ vlm_pack: 'sport' }, rows), 'sport');
  assert.equal(activePackId({ vlm_pack: 'gone' }, rows), null);
  assert.equal(activePackId({}, [row('vehicles', { downloaded: true })]), 'vehicles');
  assert.equal(activePackId({ vlm_pack: PACK_AUTO }, [row('vehicles', { downloaded: false })]), null);

  const options = readerOptions(rows);
  assert.deepEqual(options.map((o) => o.id), ['auto', 'vehicles', 'people']);
  assert.equal(options[0].name, 'Choose from the shoot type');
});

test('a pack size and memory line uses the shared helpers', () => {
  const line = packNeedsLine(row('vehicles'));
  assert.match(line, /^About 2\.7 GB download · needs about 3\.5 GB of video memory$/);
  assert.doesNotMatch(line, /q8|quant|gguf|\u2014/i);
  const installed = packNeedsLine(row('people', { downloaded: true }), { installed: true });
  assert.match(installed, /^Needs about 3\.5 GB of video memory$/);
});
