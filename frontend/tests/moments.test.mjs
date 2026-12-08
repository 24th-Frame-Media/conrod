import test from 'node:test';
import assert from 'node:assert/strict';
import { describe, labelOf, liftNote, momentsOf, parseVerdict, sureTags, thresholdOf } from '../src/lib/moments.mjs';
import policies from '../src/lib/presetPolicies.mjs';

const stored = JSON.stringify({
  backend: 'decider', strength: 0.9, peak: 0.8,
  readings: [{ tag: 'first_kiss', p: 0.97, calibrated: true }, { tag: 'confetti', p: 0.7, calibrated: true }, { tag: 'vows', p: 0.2, calibrated: true }],
});
const vocab = policies.wedding.moments.vocabulary;

test('sure moments clear the threshold, maybes sit between 0.5 and it, the rest are hidden', () => {
  const m = momentsOf(stored, vocab, 0.85);
  assert.deepEqual(m.sure.map((x) => x.tag), ['first_kiss']);
  assert.deepEqual(m.maybe.map((x) => x.tag), ['confetti']);
  assert.equal(m.peak, true);
  assert.equal(m.sure[0].label, 'First kiss');
  // The album's own bar moves the line.
  assert.deepEqual(momentsOf(stored, vocab, 0.6).sure.map((x) => x.tag), ['first_kiss', 'confetti']);
  assert.deepEqual(momentsOf(stored, vocab, 0.99).sure, []);
  assert.deepEqual(sureTags(stored), ['first_kiss']);
  const found = momentsOf(stored, vocab, 0.85);
  assert.equal(found.judged, true);
  assert.equal(found.none, false);
});

test('a judged frame with no moment reads differently from an unjudged one', () => {
  const none = momentsOf('{"backend":"vlm","readings":[],"strength":null,"peak":null}', vocab, 0.85);
  assert.equal(none.judged, true);
  assert.equal(none.none, true);
  const unseen = momentsOf(null, vocab, 0.85);
  assert.equal(unseen.judged, false);
  assert.equal(unseen.none, false);
  // A low-confidence reading is still judged; it just has nothing clear to show.
  const faint = momentsOf('{"backend":"decider","readings":[{"tag":"vows","p":0.2}]}', vocab, 0.85);
  assert.equal(faint.judged, true);
  assert.equal(faint.sure.length + faint.maybe.length, 0);
  assert.equal(faint.none, true);
});

test('a broken or missing verdict is empty, never an error', () => {
  for (const bad of [null, undefined, '', 'nope', '[]', '{"readings":"x"}', 5]) {
    const m = momentsOf(bad, vocab);
    assert.deepEqual([m.sure, m.maybe, m.peak], [[], [], false]);
  }
  assert.equal(parseVerdict('{"readings":[{"tag":3,"p":1},{"tag":"a","p":"x"}]}').readings.length, 0);
});

test('thresholds the engine would refuse fall back to the default', () => {
  assert.equal(thresholdOf(0.9), 0.9);
  for (const bad of [0.2, 1.5, NaN, 'x', undefined, null]) assert.equal(thresholdOf(bad), 0.85);
});

test('the lift is explained, and only with ranking on', () => {
  assert.equal(liftNote(stored, vocab, 0.85, true), 'This makes the frame a stronger pick: first kiss, peak of the burst');
  assert.equal(liftNote(stored, vocab, 0.85, false), '');
  assert.equal(liftNote(JSON.stringify({ readings: [{ tag: 'confetti', p: 0.7 }] }), vocab, 0.85, true), '');
  // A confident tag outside the request list still lifts, named from its tag: the
  // engine may rank on a list the summary does not carry (a meet's other vehicle).
  assert.equal(liftNote(JSON.stringify({ readings: [{ tag: 'tyre_smoke', p: 0.99 }] }), vocab, 0.85, true), 'This makes the frame a stronger pick: tyre smoke');
  // The strongest tag is the one named.
  const two = JSON.stringify({ readings: [{ tag: 'confetti', p: 0.95 }, { tag: 'first_kiss', p: 0.95 }] });
  assert.equal(liftNote(two, vocab, 0.85, true), 'This makes the frame a stronger pick: first kiss');
});

test('a meet album explains a lift by the other vehicle vocabulary', () => {
  const carMeet = policies['motorsport-meet'].moments.vocabulary;
  const bikeMeet = policies['motorsport-bike-meet'].moments.vocabulary;
  assert.ok(!carMeet.some((v) => v.key === 'bike_detail'), 'the car meet asks car questions');
  const bike = bikeMeet.find((v) => v.key === 'bike_detail');
  const carFrame = JSON.stringify({ readings: [{ tag: 'bike_detail', p: 0.93, calibrated: true }] });
  assert.equal(liftNote(carFrame, carMeet, 0.85, true), `This makes the frame a stronger pick: ${bike.label.toLowerCase()}`);
  // A tag the request list knows is still preferred, even below an unknown one.
  const mixed = JSON.stringify({ readings: [{ tag: 'bike_detail', p: 0.99 }, { tag: 'engine_bay', p: 0.9 }] });
  assert.equal(liftNote(mixed, carMeet, 0.85, true), `This makes the frame a stronger pick: ${carMeet.find((v) => v.key === 'engine_bay').label.toLowerCase()}`);
});

test('an unverified vision-model reading says so', () => {
  assert.equal(describe({ tag: 'x', label: 'Flames', p: 0.9, calibrated: false }), 'Flames 90% (unverified)');
  assert.equal(describe({ tag: 'x', label: 'Flames', p: 0.96, calibrated: true }), 'Flames 96%');
  assert.equal(labelOf('wheel_lift'), 'Wheel lift');
});
