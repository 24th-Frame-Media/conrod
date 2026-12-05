import test from 'node:test';
import assert from 'node:assert/strict';
import {
  orderStages, stageStatus, readyQueue, bottleneck, overallFraction, overallEta, waitingText, workersOf, workerCounts, formatDuration, formatRate,
  pushEtaSample, etaStable, etaLabel, etaRemaining, estimateEta, overallCount, percent, summaryLine, clampWorkers,
} from '../src/lib/scan.mjs';

const st = (id, o = {}) => ({ id, label: id, model: '', device: 'CPU', workers_total: 2, workers_busy: 0, queue_len: 0, done: 0, total: 100, rate_per_s: 0, eta_s: null, ...o });

test('stages are shown in flow order whatever order the engine sends', () => {
  assert.deepEqual(orderStages([st('pick'), st('read'), st('mystery'), st('faces'), st('detect')]).map((s) => s.id), ['read', 'detect', 'faces', 'pick', 'mystery']);
  assert.deepEqual(orderStages(null), []);
});

test('stage status: off, pending, active, done', () => {
  assert.equal(stageStatus(st('read')), 'pending');
  assert.equal(stageStatus(st('read', { workers_busy: 1 })), 'active');
  assert.equal(stageStatus(st('read', { done: 40 })), 'active');
  assert.equal(stageStatus(st('read', { done: 100 })), 'done');
  assert.equal(stageStatus(st('read', { done: 100, workers_busy: 1 })), 'active', 'still busy is not done');
  assert.equal(stageStatus(st('group', { total: 0 })), 'pending', 'an empty stage with workers has not started');
  assert.equal(stageStatus(st('faces', { total: 0, workers_total: 0 })), 'off', 'no workers and nothing to do: not part of this shoot');
  assert.equal(stageStatus(undefined), 'pending');
});

test('the backlog in front of a stage is what upstream finished and it has not taken', () => {
  const o = [st('read', { done: 80 }), st('detect', { done: 30 }), st('sharpness', { done: 30 })];
  assert.equal(readyQueue(o, 0), 0, 'the first stage is a source');
  assert.equal(readyQueue(o, 1), 50);
  assert.equal(readyQueue(o, 2), 0);
  const skip = [st('detect', { done: 60 }), st('faces', { total: 0, workers_total: 0 }), st('identify', { done: 10, total: 40 })];
  assert.equal(readyQueue(skip, 2), 30, 'an off stage is skipped for its upstream');
  assert.equal(readyQueue([st('a', { done: 100 }), st('b', { total: 20, done: 0 })], 1), 20, 'bounded by its own total');
  const wait = [st('identify', { total: 40, done: 10 }), st('group', { total: 100, done: 0 })];
  assert.equal(readyQueue(wait, 1), 0, 'grouping waits for every frame, so nothing queues yet');
  assert.equal(readyQueue([st('identify', { total: 40, done: 40 }), st('group', { total: 100, done: 0 })], 1), 100);
});

test('the bottleneck is the biggest backlog; a tie goes to the slower stage; small backlogs are just flow', () => {
  const big = { total: 1000 };
  const jam = [
    st('read', { ...big, done: 400 }), st('detect', { ...big, done: 120, workers_busy: 2, rate_per_s: 40 }),
    st('sharpness', { ...big, done: 118, workers_busy: 1, rate_per_s: 39 }), st('faces', { ...big, done: 118 }),
  ];
  assert.equal(bottleneck(jam), 'detect');
  assert.equal(bottleneck(jam.map((s) => ({ ...s, done: s.id === 'read' ? 100 : 98 }))), null, 'a backlog of two is not a jam');
  const tie = [st('read', { done: 100 }), st('a', { done: 0, rate_per_s: 50 }), st('b', { done: 0, rate_per_s: 12 })];
  assert.equal(bottleneck([st('read', { done: 100 }), st('detect', { done: 0, rate_per_s: 50 })]), 'detect');
  assert.equal(bottleneck(tie.slice(0, 2)), 'a');
  assert.equal(bottleneck([st('read', { done: 100 }), st('detect', { done: 50, rate_per_s: 40 }), st('sharpness', { done: 0, rate_per_s: 12 })]), 'sharpness', 'the slower of two equal backlogs');
  assert.equal(bottleneck([st('read', { done: 100 }), st('detect', { done: 50, rate_per_s: 40 }), st('sharpness', { done: 0, rate_per_s: 0 })]), 'detect', 'an unknown rate counts as fast');
  assert.equal(bottleneck([st('read', { done: 100 }), st('detect', { done: 0, workers_total: 0, total: 0 })]), null, 'a stage with no workers is not running');
  assert.equal(bottleneck(null), null);
  // at the very start nothing has finished upstream, so nothing is a bottleneck
  assert.equal(bottleneck([st('read'), st('detect'), st('sharpness')]), null);
});

test('with workers that carry a frame through every stage, the stage most of them are inside is the bottleneck', () => {
  const flat = [st('read', { done: 50 }), st('detect', { done: 50 }), st('sharpness', { done: 50 })];
  const lane = (stage, i, state = 'busy') => ({ stage, worker_index: i, state, waiting_for: null, file: 'a.CR3', step: 's', ms_in_step: 1 });
  assert.equal(bottleneck(flat, [lane('detect', 0), lane('detect', 1), lane('detect', 2, 'waiting'), lane('read', 3), lane('sharpness', 4)]), 'detect');
  assert.equal(bottleneck(flat, [lane('detect', 0), lane('read', 1)]), null, 'one worker is not a pile-up');
  assert.equal(bottleneck(flat, [lane('detect', 0), lane('detect', 1), lane('read', 2), lane('read', 3)]), null, 'a tie is not a bottleneck');
  assert.equal(bottleneck(flat, [lane('read', 0, 'idle'), lane('read', 1, 'idle')]), null, 'idle workers do not count');
});

test('overall progress and ETA come from every stage, not the one the header names', () => {
  const stages = [
    st('read', { done: 100 }), st('detect', { done: 40, workers_busy: 2, eta_s: 30 }),
    st('sharpness', { done: 20, workers_busy: 1, eta_s: 12 }), st('faces', { total: 0, workers_total: 0 }),
  ];
  assert.equal(overallFraction(stages), (1 + 0.4 + 0.2) / 3, 'an off stage does not drag the bar');
  assert.equal(overallFraction([]), 0);
  assert.equal(overallEta(stages), 30, 'the slowest running stage decides');
  assert.equal(overallEta([...stages, st('identify', { done: 5, workers_busy: 1, eta_s: null })]), null, 'a running stage with no ETA yet means no honest ETA');
  assert.equal(overallEta([st('read', { done: 100 })]), null, 'nothing running');
  assert.equal(overallEta(null), null);
});

test("the engine's weighted overall wins over the per-stage mean, and the fallback stays", () => {
  const stages = [st('read', { done: 100 }), st('detect', { done: 40, workers_busy: 2, eta_s: 30 })];
  const overall = { done: 12, total: 100, fraction: 0.12, rate_per_s: 3.4, eta_s: 42, eta_confident: false };
  assert.equal(overallFraction(stages, overall), 0.12, 'the weighted fraction, not the stage mean');
  assert.equal(overallEta(stages, overall), 42, 'the engine knows about stages that have not started');
  assert.equal(overallFraction(stages), (1 + 0.4) / 2, 'no overall: the old per-stage mean');
  assert.equal(overallEta(stages), 30, 'no overall: the old slowest-stage ETA');
  assert.equal(overallFraction(stages, { fraction: 1.7 }), 1, 'clamped to 0..1');
  assert.equal(overallFraction(stages, { fraction: -2 }), 0);
  assert.equal(overallEta(stages, { eta_s: null }), null, 'an overall without an ETA means unknown, not a guess');
});

test('worker lanes: reasons and counts', () => {
  assert.equal(waitingText({ state: 'idle' }), 'idle');
  assert.equal(waitingText({ state: 'busy' }), 'working');
  assert.equal(waitingText({ state: 'waiting', waiting_for: 'gpu' }), 'waiting for the GPU');
  assert.equal(waitingText({ state: 'waiting', waiting_for: 'ollama' }), 'waiting for Ollama');
  assert.equal(waitingText({ state: 'waiting', waiting_for: 'lock' }), 'waiting for a lock');
  assert.equal(waitingText({ state: 'waiting', waiting_for: 'paused' }), 'paused');
  assert.equal(waitingText({ state: 'waiting', waiting_for: null }), 'waiting');
  const workers = [
    { stage: 'detect', worker_index: 1, state: 'waiting', waiting_for: 'gpu' }, { stage: 'detect', worker_index: 0, state: 'busy' },
    { stage: 'read', worker_index: 0, state: 'idle' },
  ];
  assert.deepEqual(workersOf(workers, 'detect').map((w) => w.worker_index), [0, 1]);
  assert.deepEqual(workerCounts(st('detect', { workers_total: 2, workers_busy: 1 }), workers), { busy: 1, waiting: 1, idle: 0 });
  assert.deepEqual(workerCounts(st('faces', { workers_total: 3, workers_busy: 1 }), workers), { busy: 1, waiting: 0, idle: 2 }, 'no lanes yet: fall back to the stage totals');
});

test('durations and rates read plainly', () => {
  assert.equal(formatDuration(0.2), '1 s');
  assert.equal(formatDuration(42.4), '42 s');
  assert.equal(formatDuration(125), '2 min 05 s');
  assert.equal(formatDuration(4320), '1 h 12 min');
  assert.equal(formatDuration(null), '');
  assert.equal(formatDuration(-1), '');
  assert.equal(formatRate(42.3), '42/s');
  assert.equal(formatRate(3.44), '3.4/s');
  assert.equal(formatRate(0), '');
  assert.equal(formatRate(null), '');
});

test('the ETA says estimating until the projected finish settles', () => {
  let h = [];
  assert.equal(etaStable(h), false);
  assert.deepEqual(pushEtaSample(h, 0, null, 10, 100), [], 'no ETA, no history');
  assert.deepEqual(pushEtaSample([{ finish: 1, now: 1 }], 5, 30, 0, 100), [], 'no progress yet resets');
  // a steady estimate: finish at ~60 s while time passes
  for (let i = 0; i < 6; i += 1) h = pushEtaSample(h, i * 250, 60 - i * 0.25, 10 + i, 100);
  assert.equal(etaStable(h), true);
  // an estimate that keeps jumping
  let wild = [];
  for (let i = 0; i < 8; i += 1) wild = pushEtaSample(wild, i * 250, i % 2 ? 300 : 20, 10 + i, 100);
  assert.equal(etaStable(wild), false);
  // a machine getting slower mid-scan: the finish drifts later but stays within half the time left
  let drift = [];
  for (let i = 0; i < 10; i += 1) drift = pushEtaSample(drift, i * 1000, 240 + i * 6, 100 + i * 10, 300);
  assert.equal(etaStable(drift), true, 'a drifting estimate is still an estimate');
  // the smoothed readout is the median finish, not the newest sample
  assert.ok(etaRemaining(drift) > 200);
  assert.equal(etaRemaining([], 0), null);
  // history is bounded
  let long = [];
  for (let i = 0; i < 40; i += 1) long = pushEtaSample(long, i * 250, 60 - i * 0.25, 10 + i, 100);
  assert.equal(long.length, 12);
  assert.equal(etaLabel(60, false), 'estimating…');
  assert.equal(etaLabel(null, true), 'estimating…');
  assert.equal(etaLabel(125, true), 'about 2 min 05 s');
  assert.equal(etaLabel(0.4, true), 'almost done');
});

test('the ETA is silent early, follows the current stage rate, and never exceeds 2x the work already done', () => {
  const run = (from, to, stage, rate, baseDone = 0, total = 300, step = 1) => {
    let h = [];
    for (let s = from; s <= to; s += step) h = pushEtaSample(h, s * 1000, 15, Math.round(baseDone + s * rate), total, stage);
    return h;
  };
  const at = (h, nowS, done, total, stage, startedAt = 0) => estimateEta(h, { now: nowS * 1000, startedAt: startedAt * 1000, done, total, stage });

  // 77 s scan: 8.3 s in, the true answer is 69 s; the screen must say nothing rather than "~6 min".
  const early = run(1, 8, 'detect', 3.87);
  assert.equal(at(early, 8.3, 32, 300, 'detect'), null, 'not before 10 s and 15%');

  // 300-frame C race at 22 s: 14 of 600 is still only 2%, so no estimate either.
  const race = run(1, 22, 'read', 0.6, 0, 600);
  assert.equal(at(race, 22, 14, 600, 'read'), null, 'a slow early read is not the cull rate');

  // 62 s of 77: 240 of 300 done, ~15.5 s left. A median rate gives it within 25%.
  const late = run(51, 62, 'detect', 3.87);
  const eta = at(late, 62, 240, 300, 'detect');
  assert.ok(eta != null && Math.abs(eta - 15.5) / 15.5 <= 0.25, `sane late ETA, got ${eta}`);

  // A stage change starts a fresh rate window: a slow cull must not leak into a fast group.
  let changed = run(1, 20, 'detect', 1, 0, 100);
  changed = run(21, 24, 'group', 4, 20, 100).reduce((h, sample) => h.concat(sample), changed).slice(-12);
  const after = at(changed, 24, 36, 100, 'group');
  assert.ok(after != null && after < 30, `the fast stage wins, got ${after}`);
  assert.equal(at(changed, 24, 36, 100, 'sharpness'), null, 'a stage with no samples yet has no ETA');

  // Restart: a new run starts its clock again and stays silent for 10 s.
  assert.equal(at(run(1, 4, 'detect', 3.87), 2, 50, 100, 'detect', 0), null);

  // Pause: a held done count is skipped, so the median rate is not dragged to zero.
  let paused = [];
  for (let s = 0; s <= 10; s += 1) paused = pushEtaSample(paused, s * 1000, 15, s, 100, 'detect');
  for (let s = 11; s <= 30; s += 1) paused = pushEtaSample(paused, s * 1000, 15, 10, 100, 'detect');
  for (let s = 31; s <= 40; s += 1) paused = pushEtaSample(paused, s * 1000, 15, 10 + (s - 30), 100, 'detect');
  const resumed = at(paused, 40, 20, 100, 'detect');
  assert.ok(resumed != null && resumed > 0 && resumed < 200, `pause does not poison the rate, got ${resumed}`);

  // Clamp: a stalled tail may not claim the rest takes longer than 2x elapsed per remaining/done item.
  let tail = [];
  for (let s = 90; s <= 100; s += 1) tail = pushEtaSample(tail, s * 1000, 15, 49 + (s - 90) * 0.1, 100, 'detect');
  const clamped = at(tail, 100, 50, 100, 'detect');
  assert.equal(clamped, 200, 'clamped to 2 x 100 s x 50/50');
});

test('the count and the percent come from the same weights', () => {
  // The engine's overall is weighted work units. 41% and 48 of 118 are the same fact.
  assert.deepEqual(overallCount({ done: 162, total: 300, overall: { done: 48.4, total: 117.8, fraction: 0.41 } }),
    { done: 48, total: 118, percent: 41, weighted: true });
  // Older payloads with no overall use frames for both, so 162 of 300 is 54%.
  assert.deepEqual(overallCount({ done: 162, total: 300 }),
    { done: 162, total: 300, percent: 54, weighted: false });
  // The percent always follows the rounded count, never the engine's separately rounded fraction.
  assert.deepEqual(overallCount({ overall: { done: 14, total: 600, fraction: 0.16 } }),
    { done: 14, total: 600, percent: 2, weighted: true });
  assert.deepEqual(overallCount(null), { done: 0, total: 0, percent: 0, weighted: false });
  assert.deepEqual(overallCount({ done: 5, total: 0 }), { done: 5, total: 5, percent: 100, weighted: false });
});

test('percent and the summary line', () => {
  assert.equal(percent(5, 0), 0);
  assert.equal(percent(150, 100), 100);
  assert.equal(percent(1, 3), 33);
  assert.equal(
    summaryLine(3061, { bursts: 412, keepers: 286, soft: 640, closed_eyes: 12 }),
    '3,061 frames · 412 bursts · 286 suggested keepers · 640 soft · 12 closed eyes',
  );
  assert.equal(summaryLine(1, { bursts: 1, keepers: 1, soft: 0, closed_eyes: 0 }), '1 frame · 1 burst · 1 suggested keeper · 0 soft');
  assert.equal(summaryLine(0, undefined), '0 frames · 0 bursts · 0 suggested keepers · 0 soft');
});

test('worker counts stay inside the pool limits', () => {
  const limit = { current: 4, min: 1, max: 8, default: 4, live: false };
  assert.equal(clampWorkers(12, limit), 8);
  assert.equal(clampWorkers(0, limit), 1);
  assert.equal(clampWorkers(3.6, limit), 4);
  assert.equal(clampWorkers('abc', limit), 4);
});
