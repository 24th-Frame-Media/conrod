import test from 'node:test';
import assert from 'node:assert/strict';
import { PREFETCH_RADIUS, prefetchIds } from '../src/lib/prefetch.mjs';

const strip = Array.from({ length: 20 }, (_, i) => i + 1);

test('the next three frames come before the previous three, nearest first', () => {
  assert.equal(PREFETCH_RADIUS, 3);
  assert.deepEqual(prefetchIds(strip, 10), [11, 12, 13, 9, 8, 7]);
});

test('a frame at an edge warms only the side that exists', () => {
  assert.deepEqual(prefetchIds(strip, 1), [2, 3, 4]);
  assert.deepEqual(prefetchIds(strip, 19), [20, 18, 17, 16]);
});

test('the current frame and the cached ones are never ordered again', () => {
  assert.deepEqual(prefetchIds(strip, 10, { cached: new Set([9, 11, 13]) }), [12, 8, 7]);
});

test('nothing is warmed without a current frame, off the strip, or at radius zero', () => {
  assert.deepEqual(prefetchIds(strip, null), []);
  assert.deepEqual(prefetchIds(strip, 99), []);
  assert.deepEqual(prefetchIds(strip, 10, { radius: 0 }), []);
});

test('the other compare panes come first and an empty lane is skipped', () => {
  assert.deepEqual(prefetchIds(strip, 10, { also: [15, null, 10, 15] }), [15, 11, 12, 13, 9, 8, 7]);
});
