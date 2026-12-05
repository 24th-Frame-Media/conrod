import test from 'node:test';
import assert from 'node:assert/strict';
import {
  SIZE_AUTO, SIZES, autoRow, largestNeed, otherSizeToRemove, recommendForCard, recommendSize, setSize,
  sizeChoice, sizeDownloadIds, sizeDownloadWords, sizeLabel, sizeName, sizeOption, sizeRow, sizeRowId,
  sizeStateWord, sizeToInstall, sizesBusy, wizardSizeOptions,
} from '../src/lib/modelSize.mjs';

const GIB = 2 ** 30;

/** The engine's figures (crates/conrod-core/src/model_size.rs). */
const FACTS = {
  spotter: {
    best: { downloadBytes: 2_653_822_304, vramBytes: 3.5 * GIB },
    small: { downloadBytes: 1_926_805_056, vramBytes: 2.75 * GIB },
  },
  decider: {
    best: { downloadBytes: 2_984_435_328, vramBytes: 4.25 * GIB },
    small: { downloadBytes: 1_802_853_984, vramBytes: 3.3 * GIB },
  },
};
const model = (id, { installed = [], active = null, free = 12 * GIB } = {}) => {
  const facts = FACTS[id];
  return {
    id, active,
    recommended: recommendSize(free, SIZES.map((size) => ({ size, vramBytes: facts[size].vramBytes }))),
    install: null,
    options: SIZES.map((size) => ({
      size, installed: installed.includes(size),
      downloadBytes: facts[size].downloadBytes,
      missingBytes: installed.includes(size) ? 0 : facts[size].downloadBytes,
      vramBytes: facts[size].vramBytes,
      fits: facts[size].vramBytes <= free,
      progressId: `size:${id}:${size}`,
    })),
  };
};

test('the setting reads auto unless it is best or small', () => {
  assert.equal(sizeChoice({}), SIZE_AUTO);
  assert.equal(sizeChoice({ model_size: 'best' }), 'best');
  assert.equal(sizeChoice({ model_size: ' SMALL ' }), 'small');
  assert.equal(sizeChoice({ model_size: 'q4' }), 'auto', 'an unknown word is automatic');
  assert.equal(sizeChoice(null), 'auto');
  assert.deepEqual(setSize('small'), { model_size: 'small' });
  assert.deepEqual(setSize('huge'), { model_size: 'auto' });
});

test('each size says what it needs in plain words, rounded up to one decimal', () => {
  assert.equal(sizeName('best'), 'Best quality');
  assert.equal(sizeName('small'), 'Smaller and faster');
  assert.equal(sizeName('auto'), 'Automatic');
  assert.equal(sizeLabel('best', 3.5 * GIB), 'Best quality (needs about 3.5 GB of video memory)');
  assert.equal(sizeLabel('small', 2.75 * GIB), 'Smaller and faster (needs about 2.8 GB of video memory)');
  assert.equal(sizeLabel('best', 4.25 * GIB), 'Best quality (needs about 4.3 GB of video memory)');
  assert.equal(sizeLabel('small', 3.3 * GIB), 'Smaller and faster (needs about 3.3 GB of video memory)');
  assert.equal(sizeLabel('small', 0), 'Smaller and faster');
  // No jargon anywhere on screen.
  for (const text of [sizeLabel('best', GIB), sizeLabel('small', GIB), sizeName('auto')]) {
    assert.doesNotMatch(text, /Q4|Q8|quant|GGUF|bit\b/i);
    assert.ok(!text.includes('\u2014'), 'no em dashes');
  }
});

test('the recommendation follows the free video memory, Best first', () => {
  const spotter = model('spotter').options;
  const decider = model('decider').options;
  for (const [free, want] of [[12, 'best'], [6, 'best'], [4.0, 'best'], [3.4, 'small'], [2.9, 'small'], [2.0, null]]) {
    assert.equal(recommendSize(free * GIB, spotter), want, `spotter at ${free} GiB`);
  }
  for (const [free, want] of [[12, 'best'], [6, 'best'], [4.0, 'small'], [3.4, 'small'], [2.9, null], [2.0, null]]) {
    assert.equal(recommendSize(free * GIB, decider), want, `decider at ${free} GiB`);
  }
  assert.equal(recommendSize(null, decider), 'best', 'no card to ask: Best, as the engine does');
  // One choice for both: judged by the larger need.
  const both = [model('spotter'), model('decider')];
  assert.equal(largestNeed(both, 'best'), 4.25 * GIB);
  assert.equal(recommendForCard(4 * GIB, both), 'small');
  assert.equal(recommendForCard(8 * GIB, both), 'best');
  assert.equal(recommendForCard(3 * GIB, both), null);
  assert.equal(recommendForCard(4 * GIB, []), null);
});

test('a download fetches the chosen size, or what fits when automatic', () => {
  const decider = model('decider');
  assert.equal(sizeToInstall('small', decider, 12 * GIB), 'small');
  assert.equal(sizeToInstall('best', decider, 2 * GIB), 'best', 'a fixed choice is that size');
  assert.equal(sizeToInstall('auto', decider, 3.5 * GIB), 'small');
  assert.equal(sizeToInstall('auto', decider, 2 * GIB), null, 'nothing fits');
  assert.equal(sizeRowId('spotter', 'small'), 'size:spotter:small');
  assert.deepEqual(sizeDownloadIds('spotter', sizeOption(model('spotter'), 'small')), ['size:spotter:small']);
  const installed = model('spotter', { installed: ['small'], active: 'small' });
  assert.deepEqual(sizeDownloadIds('spotter', sizeOption(installed, 'small')), [], 'already on this PC');
  assert.deepEqual(sizeDownloadIds('spotter', null), []);
  // The Spotter's Smaller download skips the projector Best already put on disk.
  const shared = { ...sizeOption(model('spotter'), 'small'), missingBytes: 1_107_410_272 };
  assert.equal(sizeDownloadWords(shared), 'About 1.1 GB download');
  assert.equal(sizeDownloadWords(sizeOption(installed, 'small')), 'On this PC');
});

test('each size row says its state and offers one Download or Use button', () => {
  const both = model('spotter', { installed: ['best', 'small'], active: 'best' });
  const inUse = sizeRow(both, sizeOption(both, 'best'), { choice: 'auto' });
  assert.equal(inUse.state, 'in-use');
  assert.equal(sizeStateWord(inUse), 'In use');
  assert.deepEqual(inUse.actions, { download: false, retry: false, use: false, disabled: false });
  const other = sizeRow(both, sizeOption(both, 'small'), { choice: 'auto' });
  assert.equal(other.state, 'installed');
  assert.equal(sizeStateWord(other), 'On this PC');
  assert.equal(other.actions.use, true, 'Use picks it');
  const chosen = sizeRow(both, sizeOption(both, 'small'), { choice: 'small' });
  assert.equal(chosen.actions.use, false, 'already chosen');
  assert.equal(chosen.selected, true);

  const fresh = model('decider', { free: 3.5 * GIB });
  const best = sizeRow(fresh, sizeOption(fresh, 'best'), { recommended: fresh.recommended });
  assert.equal(best.state, 'too-big', 'Best does not fit this card');
  assert.equal(sizeStateWord(best), 'Needs more video memory');
  assert.equal(best.actions.download, false);
  const small = sizeRow(fresh, sizeOption(fresh, 'small'), { recommended: fresh.recommended });
  assert.equal(small.state, 'missing');
  assert.equal(small.recommended, true);
  assert.equal(small.actions.download, true);
  assert.equal(small.download, 'About 1.8 GB download');
});

test('downloads are disabled while any install runs, and a size shows its own progress', () => {
  const fresh = model('decider');
  const other = { id: 'pack:people', done: 10, total: 100, error: null };
  assert.equal(sizesBusy({ install: other }), true);
  assert.equal(sizesBusy({ install: { ...other, error: 'disk full' } }), false, 'a failure is not busy');
  assert.equal(sizesBusy({ queue: ['pack:vehicles'] }), true);
  const blocked = sizeRow(fresh, sizeOption(fresh, 'small'), { install: other });
  assert.equal(blocked.actions.download, true);
  assert.equal(blocked.actions.disabled, true);
  const mine = { id: 'size:decider:small', done: 450, total: 900, error: null };
  const running = sizeRow(fresh, sizeOption(fresh, 'small'), { install: mine });
  assert.equal(running.state, 'downloading');
  assert.equal(running.pct, 50);
  assert.equal(sizeStateWord(running), 'Downloading 50%');
  assert.equal(running.actions.download, false);
  const failed = sizeRow(fresh, sizeOption(fresh, 'small'), { install: { ...mine, error: 'Not enough disk space.' } });
  assert.equal(failed.state, 'failed');
  assert.equal(failed.actions.retry, true);
  assert.equal(failed.actions.disabled, false);
  const queued = sizeRow(fresh, sizeOption(fresh, 'small'), { queue: ['size:decider:small'] });
  assert.equal(queued.state, 'queued');
});

test('Remove the other size only appears with both sizes on this PC, never for the one in use', () => {
  assert.equal(otherSizeToRemove(model('spotter', { installed: ['best'], active: 'best' })), null);
  const both = model('spotter', { installed: ['best', 'small'], active: 'best' });
  const remove = otherSizeToRemove(both);
  assert.equal(remove.size, 'small');
  assert.equal(remove.label, 'Remove the other size');
  assert.match(remove.hint, /Frees about 1\.9 GB of disk space\. Best quality stays\./);
  assert.equal(remove.disabled, false);
  assert.equal(otherSizeToRemove(both, { install: { id: 'x', done: 1, total: 2 } }).disabled, true);
  const small = model('decider', { installed: ['best', 'small'], active: 'small' });
  assert.equal(otherSizeToRemove(small).size, 'best');
  assert.equal(otherSizeToRemove({ ...both, active: null }), null);
});

test('Automatic says what it picks on this card', () => {
  const fresh = model('decider', { free: 3.5 * GIB });
  assert.equal(autoRow(fresh, { freeBytes: 3.5 * GIB }).detail, 'Picks what fits this card. Here: Smaller and faster.');
  const installed = model('decider', { installed: ['best'], active: 'best' });
  assert.equal(autoRow(installed, { freeBytes: 3.5 * GIB }).detail, 'Picks what fits this card. Here: Best quality.');
  assert.match(autoRow(fresh, { freeBytes: 2 * GIB }).detail, /Neither size fits/);
  assert.equal(autoRow(fresh, { choice: 'auto' }).selected, true);
});

test('the wizard marks the size for this card and holds back Best when it does not fit', () => {
  const both = [model('spotter'), model('decider')];
  const roomy = wizardSizeOptions(both, 8 * GIB, 'auto');
  assert.deepEqual(roomy.map((o) => o.size), ['auto', 'best', 'small']);
  assert.equal(roomy[0].selected, true);
  assert.equal(roomy[1].recommended, true);
  assert.equal(roomy[1].detail, 'Recommended for your card');
  assert.equal(roomy[1].label, 'Best quality (needs about 4.3 GB of video memory)');
  assert.ok(roomy.every((o) => o.ready));

  const small = wizardSizeOptions(both, 3.6 * GIB, 'small');
  const best = small.find((o) => o.size === 'best');
  assert.equal(best.ready, false, 'only Smaller is offered as ready');
  assert.equal(best.detail, 'Needs more video memory than this card has free.');
  const smaller = small.find((o) => o.size === 'small');
  assert.equal(smaller.ready, true);
  assert.equal(smaller.recommended, true);
  assert.equal(smaller.selected, true);
  assert.equal(smaller.label, 'Smaller and faster (needs about 3.3 GB of video memory)');

  // No card to ask: everything is offered, Best recommended.
  const unknown = wizardSizeOptions(both, null);
  assert.ok(unknown.every((o) => o.ready));
  assert.equal(unknown.find((o) => o.recommended).size, 'best');
});
