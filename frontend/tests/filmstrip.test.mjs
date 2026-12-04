import test from 'node:test';
import assert from 'node:assert/strict';
import { burstHead, burstWindow, scrollToShow } from '../src/lib/filmstrip.mjs';

test('the strip shows the current burst with two before and three after, kept inside the album', () => {
  assert.deepEqual(burstWindow(13, 5), { from: 3, to: 9 });
  assert.deepEqual(burstWindow(13, 0), { from: 0, to: 4 });
  assert.deepEqual(burstWindow(13, 12), { from: 10, to: 13 });
  assert.deepEqual(burstWindow(2, 9), { from: 0, to: 2 });
  assert.deepEqual(burstWindow(0, 0), { from: 0, to: 0 });
});

test('the head line counts frames and keepers', () => {
  assert.equal(burstHead({ burst: 1, frames: 5, keepers: 1 }), 'Burst 1 · 5 frames · 1 keeper');
  assert.equal(burstHead({ burst: 2, frames: 4, keepers: 0 }), 'Burst 2 · 4 frames · No keeper');
  assert.equal(burstHead({ burst: 3, frames: 3, keepers: 2 }), 'Burst 3 · 3 frames · 2 keepers');
  assert.equal(burstHead({ burst: 4, frames: 1, keepers: 1 }), 'Burst 4 · 1 frame');
});

test('the strip scrolls only when the thumb is cut off', () => {
  assert.equal(scrollToShow(100, 80, 0, 500), null);
  assert.equal(scrollToShow(20, 80, 50, 500), 12);
  assert.equal(scrollToShow(480, 80, 0, 500), 68);
});
