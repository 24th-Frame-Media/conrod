import test from 'node:test';
import assert from 'node:assert/strict';
import {
  addRange, clearSelection, pruneSelection, rangeIds, selectAll, selectionCountLabel, toggleId,
} from '../src/lib/selection.mjs';
import { bulkChanges, bulkPlan } from '../src/lib/bulk.mjs';

test('a plain pick toggles one frame and leaves the input set alone', () => {
  const first = new Set([4]);
  const added = toggleId(first, 7);
  assert.deepEqual([...added], [4, 7]);
  assert.deepEqual([...first], [4], 'the previous selection is not mutated');
  assert.deepEqual([...toggleId(added, 4)], [7]);
});

test('a shift range runs from the anchor to the target in either direction', () => {
  const ids = [10, 11, 12, 13, 14];
  assert.deepEqual(rangeIds(ids, 11, 13), [11, 12, 13]);
  assert.deepEqual(rangeIds(ids, 13, 11), [11, 12, 13]);
  assert.deepEqual(rangeIds(ids, 12, 12), [12]);
  assert.deepEqual(rangeIds(ids, null, 13), [13], 'no anchor yet means just the target');
  assert.deepEqual(rangeIds(ids, 11, 99), [], 'a target outside the filter adds nothing');
});

test('shift+click adds the range without dropping earlier picks', () => {
  const picked = new Set([10, 14]);
  const next = addRange(picked, [10, 11, 12, 13, 14], 11, 13);
  assert.deepEqual([...next].sort((a, b) => a - b), [10, 11, 12, 13, 14]);
  assert.deepEqual([...picked], [10, 14]);
});

test('select all and clear are the two ends of the selection', () => {
  assert.deepEqual([...selectAll([3, 5, 8])], [3, 5, 8]);
  assert.equal(clearSelection().size, 0);
});

test('a filter change prunes hidden frames and keeps the same set when nothing changed', () => {
  const picked = new Set([3, 5, 8]);
  const pruned = pruneSelection(picked, [3, 8, 11]);
  assert.deepEqual([...pruned], [3, 8]);
  assert.equal(pruneSelection(pruned, new Set([3, 8, 11])), pruned, 'an unchanged set is reused');
  assert.equal(pruneSelection(new Set(), []).size, 0);
});

test('the bulk plan carries the same mark values for every selected id', () => {
  const values = { picked: true, rejected: false };
  assert.deepEqual(bulkChanges([4, 9], values), [
    { id: 4, values },
    { id: 9, values },
  ]);
  const frames = [{ id: 4, manual_stars: 2, rejected: 1, picked: 0 }];
  const plan = bulkPlan(frames, [4, 9], { stars: 5 });
  assert.deepEqual(plan.map((change) => change.id), [4, 9]);
  assert.deepEqual(plan[0].restore, { stars: 2 });
  assert.deepEqual(plan[1].restore, { stars: null }, 'a frame outside the filter restores to no stars');
});

test('the bulk bar says one photo and then n photos', () => {
  assert.equal(selectionCountLabel(1), '1 photo selected');
  assert.equal(selectionCountLabel(3), '3 photos selected');
  assert.equal(selectionCountLabel(0), '0 photos selected');
});
