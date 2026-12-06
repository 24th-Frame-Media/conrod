import test from 'node:test';
import assert from 'node:assert/strict';
import { allFramesFailed, failedFrames } from '../src/review.mjs';

const frame = (id, status, extra = {}) => ({ id, status, path: `/photos/${id}.jpg`, ...extra });

test('an album where every frame failed is the all-failed case', () => {
  const frames = [frame(1, 'error'), frame(2, 'error'), frame(3, 'error')];
  assert.equal(allFramesFailed(frames), true);
  assert.equal(failedFrames(frames).length, 3);
});

test('one readable frame means the album is not all-failed', () => {
  assert.equal(allFramesFailed([frame(1, 'error'), frame(2, 'done')]), false);
  assert.equal(allFramesFailed([frame(1, 'error'), frame(2, 'queued')]), false);
});

test('an empty album is not the all-failed case', () => {
  assert.equal(allFramesFailed([]), false);
  assert.deepEqual(failedFrames([]), []);
});

test('failedFrames keeps every failed path, in album order', () => {
  const frames = [frame(1, 'done'), frame(2, 'error'), frame(3, 'error'), frame(4, 'queued')];
  assert.deepEqual(failedFrames(frames).map((f) => f.path), ['/photos/2.jpg', '/photos/3.jpg']);
});
