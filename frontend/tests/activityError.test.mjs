import assert from 'node:assert/strict';
import test from 'node:test';
import { folderOf, jobIdOfTask, splitWriteFailure } from '../src/lib/activityError.mjs';

test('a write failure keeps its file path apart from the reason, on any platform', () => {
  assert.deepEqual(
    splitWriteFailure('/mnt/photos/IMG_1.CR3: Permission denied (os error 13)'),
    { path: '/mnt/photos/IMG_1.CR3', reason: 'Permission denied (os error 13)' },
  );
  assert.deepEqual(
    splitWriteFailure('D:\\Photos\\IMG_2.CR3: Error: File not found'),
    { path: 'D:\\Photos\\IMG_2.CR3', reason: 'Error: File not found' },
  );
  assert.deepEqual(splitWriteFailure('rating only'), { path: '', reason: 'rating only' });
  assert.deepEqual(splitWriteFailure(''), { path: '', reason: '' });
});

test('the folder is the file path without its name, and a task label names its album', () => {
  assert.equal(folderOf('/mnt/photos/IMG_1.CR3'), '/mnt/photos');
  assert.equal(folderOf('D:\\Photos\\IMG_2.CR3'), 'D:\\Photos');
  assert.equal(folderOf('IMG_3.CR3'), '');
  assert.equal(jobIdOfTask({ label: 'Writing metadata · album 6' }), 6);
  assert.equal(jobIdOfTask({ label: 'Writing metadata' }), null);
});
