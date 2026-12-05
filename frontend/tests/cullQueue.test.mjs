import test from 'node:test';
import assert from 'node:assert/strict';
import { createCullQueue, pressFrame } from '../src/lib/cullQueue.mjs';

const frames = Array.from({ length: 150 }, (_, i) => ({ id: i + 1, rejected: 0 }));

/** One album and cursor, driven the way the Review verb drives it: read now, apply now, move on now. */
function fakeModel() {
  let at = frames[0].id;
  const decided = [];
  const press = (values) => {
    const done = pressFrame({
      at,
      values,
      apply: (id, next) => { decided.push({ id, ...next }); frames[id - 1].rejected = next.rejected ? 1 : 0; },
      next: (id) => { at = id + 1; return at; },
    });
    return done;
  };
  return { press, decided, at: () => at, reset: () => { at = frames[0].id; decided.length = 0; } };
}

test('100 sequential presses make 100 decisions while the first save is still in flight', async () => {
  const model = fakeModel();
  const saved = [];
  let release;
  const gate = new Promise((resolve) => { release = resolve; });
  const queue = createCullQueue({ save: async (id) => { await gate; saved.push(id); } });

  for (let i = 0; i < 100; i += 1) {
    const done = model.press({ rejected: true });
    queue.enqueue(done.id, { rejected: true });
  }

  assert.equal(model.decided.length, 100, 'every press reached the model');
  assert.equal(new Set(model.decided.map((d) => d.id)).size, 100, 'no press replayed onto an earlier frame');
  assert.equal(queue.pending, 100, 'the saves are queued, not lost');
  assert.equal(saved.length, 0, 'nothing has been stored yet: the save is genuinely in flight');

  release();
  await queue.drain();
  assert.deepEqual(saved, model.decided.map((d) => d.id), 'all decisions reach the engine in press order');
  assert.equal(queue.pending, 0);
});

test('a failed save does not stop the queue', async () => {
  const errors = [];
  const saved = [];
  const queue = createCullQueue({
    save: async (id) => { if (id === 2) throw new Error('engine busy'); saved.push(id); },
    onError: (error) => errors.push(String(error)),
  });
  queue.enqueue(1, { rejected: true });
  queue.enqueue(2, { rejected: true });
  queue.enqueue(3, { rejected: true });
  await queue.drain();
  assert.deepEqual(saved, [1, 3]);
  assert.equal(errors.length, 1);
  assert.equal(queue.pending, 0);
});

test('a press with nothing selected does nothing, and one press decides one frame', () => {
  assert.equal(pressFrame({ at: null, values: { rejected: true } }), null);
  const decided = [];
  const done = pressFrame({
    at: 7,
    values: { picked: true },
    apply: (id, values) => decided.push({ id, values }),
    next: (id) => id + 1,
  });
  assert.deepEqual(done, { id: 7, next: 8 });
  assert.deepEqual(decided, [{ id: 7, values: { picked: true } }]);
});
