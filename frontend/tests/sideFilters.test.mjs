import test from 'node:test';
import assert from 'node:assert/strict';
import { LABELS, SHOW_VIEWS, countOptions, facetText, frameLabel, labelCounts, showOptions, starLabel } from '../src/lib/sideFilters.mjs';

test('the Show section offers needs-a-look only where there are cars to read, or while it is on', () => {
  assert.equal(showOptions({ vehicleBrowse: false }).length, SHOW_VIEWS.length);
  assert.equal(showOptions({ vehicleBrowse: true }).at(-1).id, 'needsLook');
  assert.equal(showOptions({ vehicleBrowse: false, current: 'needsLook' }).at(-1).id, 'needsLook');
  assert.deepEqual(SHOW_VIEWS.map((v) => v.id), ['all', 'keepers', 'undecided', 'rejected', 'top3', 'review']);
});

test('star chips read Any, 1+ to 4+, and exactly 5', () => {
  assert.deepEqual([0, 1, 2, 3, 4, 5].map(starLabel), ['Any', '1+', '2+', '3+', '4+', '5']);
});

test('a frame carries the colour Lightroom gave it, else the keeper colour Conrod writes', () => {
  assert.equal(frameLabel({ catalog_label: 'Red' }, { keeper: true, pickLabel: 'Blue' }), 'red');
  assert.equal(frameLabel({}, { keeper: true, pickLabel: 'Blue' }), 'blue');
  assert.equal(frameLabel({}, { keeper: false, pickLabel: 'Blue' }), null);
  assert.equal(frameLabel({}, { keeper: true, pickLabel: 'None' }), null);
  assert.equal(frameLabel({ catalog_label: 'Pink' }, { keeper: false }), null);
  assert.equal(frameLabel(null), null);
});

test('label counts only what the data says: a colour nobody set is zero', () => {
  const frames = [{ id: 1 }, { id: 2, catalog_label: 'green' }, { id: 3 }, { id: 4, catalog_label: 'Blue' }];
  const counts = labelCounts(frames, new Set([1, 4]), 'Blue');
  assert.deepEqual(counts, { blue: 2, red: 0, yellow: 0, green: 1, purple: 0 });
  assert.deepEqual(Object.keys(counts), [...LABELS]);
  assert.equal(labelCounts(frames, new Set([1]), null).blue, 1);
});

test('option counts come from the function that would show them', () => {
  assert.deepEqual(countOptions(['a', 'b'], (o) => (o === 'a' ? 3 : 0)), { a: 3, b: 0 });
});

test('facet values read as words', () => {
  assert.equal(facetText('number', '17'), '#17');
  assert.equal(facetText('moment', 'close_racing'), 'Close racing');
  assert.equal(facetText('plate', 'TSM17'), 'TSM17');
});
