import test from 'node:test';
import assert from 'node:assert/strict';
import { DEFAULT_PANES, PANE_COUNTS, clampFocus, keeperState, paneIds, paneState, parsePanes } from '../src/lib/comparePanes.mjs';

test('two panes is the default and the only counts are 1, 2 and 4', () => {
  assert.deepEqual(PANE_COUNTS, [1, 2, 4]);
  assert.equal(DEFAULT_PANES, 2);
  assert.equal(parsePanes('4'), 4);
  assert.equal(parsePanes('3'), 2);
  assert.equal(parsePanes(null), 2);
});

test('two-up keeps the old pair: the selected frame and the right frame, with an empty right slot if none', () => {
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3], leftId: 1, rightId: 3, count: 2 }), [1, 3]);
  assert.deepEqual(paneIds({ stackIds: [1], leftId: 1, rightId: null, count: 2 }), [1, null]);
  assert.deepEqual(paneIds({ leftId: null, count: 2 }), []);
});

test('one-up shows only the selected frame', () => {
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3], leftId: 2, rightId: 3, count: 1 }), [2]);
});

test('four-up adds the next frames of the burst after the right frame, wrapping, never repeating one', () => {
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3, 4, 5], leftId: 1, rightId: 2, count: 4 }), [1, 2, 3, 4]);
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3, 4, 5], leftId: 4, rightId: 5, count: 4 }), [4, 5, 1, 2]);
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3], leftId: 1, rightId: 3, count: 4 }), [1, 3, 2]);
  assert.deepEqual(paneIds({ stackIds: [1, 2], leftId: 1, rightId: 2, count: 4 }), [1, 2]);
});

test('a right frame equal to the left is one photo, so its slot is filled from the burst', () => {
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3], leftId: 1, rightId: 1, count: 2 }), [1, 2]);
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3], leftId: 1, rightId: 1, count: 4 }), [1, 2, 3]);
  assert.deepEqual(paneIds({ stackIds: [1], leftId: 1, rightId: 1, count: 2 }), [1, null]);
  assert.deepEqual(paneIds({ stackIds: [1], leftId: 1, rightId: 1, count: 4 }), [1]);
});

test('one, two, four and six frame stacks give honest panes at every count', () => {
  assert.deepEqual(paneIds({ stackIds: [1], leftId: 1, rightId: null, count: 1 }), [1]);
  assert.deepEqual(paneIds({ stackIds: [1], leftId: 1, rightId: null, count: 2 }), [1, null]);
  assert.deepEqual(paneIds({ stackIds: [1], leftId: 1, rightId: null, count: 4 }), [1]);

  assert.deepEqual(paneIds({ stackIds: [1, 2], leftId: 1, rightId: 2, count: 2 }), [1, 2]);
  assert.deepEqual(paneIds({ stackIds: [1, 2], leftId: 1, rightId: 2, count: 4 }), [1, 2]);

  assert.deepEqual(paneIds({ stackIds: [1, 2, 3, 4], leftId: 1, rightId: 2, count: 4 }), [1, 2, 3, 4]);
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3, 4], leftId: 3, rightId: 4, count: 4 }), [3, 4, 1, 2]);

  assert.deepEqual(paneIds({ stackIds: [1, 2, 3, 4, 5, 6], leftId: 1, rightId: 2, count: 4 }), [1, 2, 3, 4]);
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3, 4, 5, 6], leftId: 5, rightId: 6, count: 4 }), [5, 6, 1, 2]);
  assert.deepEqual(paneIds({ stackIds: [1, 2, 3, 4, 5, 6], leftId: 5, rightId: 6, count: 2 }), [5, 6]);
});

test('the focused pane stays inside the panes that exist', () => {
  assert.equal(clampFocus(3, 2), 1);
  assert.equal(clampFocus(-1, 4), 0);
  assert.equal(clampFocus(2, 4), 2);
  assert.equal(clampFocus(5, 0), 0);
});

test('the pane foot says keeper, suggested keeper, rejected or undecided', () => {
  assert.equal(paneState({ picked: 1 }, false), 'Keeper');
  assert.equal(paneState({ picked: 1 }, false, true), 'Keeper');
  assert.equal(paneState({ picked: 0 }, false, true), 'Suggested keeper');
  assert.equal(paneState({ picked: 0 }, true, true), 'Rejected');
  assert.equal(paneState({ picked: 0 }, false), 'Undecided');
  assert.equal(paneState(null, false), '');
});

test('the state key is also the pane class, and only a manual pick wears the keeper class', () => {
  assert.equal(keeperState({ picked: 1 }), 'keeper');
  assert.equal(keeperState({ picked: 0 }, { suggested: true }), 'suggested');
  assert.equal(keeperState({ picked: 0 }, { excluded: true }), 'rejected');
  assert.equal(keeperState({ picked: 0 }), 'undecided');
  assert.equal(keeperState(null), '');
  // A rejection beats a suggestion, so a culled frame never claims to be the burst's pick.
  assert.equal(keeperState({ picked: 0 }, { excluded: true, suggested: true }), 'rejected');
});
