import test from 'node:test';
import assert from 'node:assert/strict';
import { canUseGrid } from '../src/lib/gridGuard.mjs';

test('the grid is usable only when the album has settled and a frame is visible', () => {
  assert.equal(canUseGrid({ loading: false, frames: [{ id: 1 }] }), true);
  assert.equal(canUseGrid({ loading: false, frames: [{ id: 1 }, { id: 2 }] }), true);
});

test('loading blocks every click and key, even when stale cards are still mounted', () => {
  assert.equal(canUseGrid({ loading: true, frames: [{ id: 1 }] }), false);
  assert.equal(canUseGrid({ loading: true, frames: [] }), false);
  assert.equal(canUseGrid({ loading: true, frames: [{ id: 1 }, { id: 2 }] }), false);
});

test('a grid with no visible frame has nothing to act on', () => {
  assert.equal(canUseGrid({ loading: false, frames: [] }), false);
  assert.equal(canUseGrid({ frames: null }), false);
  assert.equal(canUseGrid(), false);
  assert.equal(canUseGrid(null), false);
});

test('only an explicit true is loading; a missing flag means settled', () => {
  assert.equal(canUseGrid({ frames: [{ id: 1 }] }), true);
  assert.equal(canUseGrid({ loading: undefined, frames: [{ id: 1 }] }), true);
});
