import test from 'node:test';
import assert from 'node:assert/strict';
import { IDENTIFY_STEP_NAMES, STEP_NAMES, heroSentence, leftWords, photoSteps, statusWord, stepName } from '../src/lib/progressWords.mjs';

test('every scan stage has the glossary photographer name, whatever the mode says', () => {
  const expected = {
    read: 'Reading photos', detect: 'Finding subjects', sharpness: 'Checking sharpness', faces: 'Finding faces',
    'identify:ocr': 'Reading numbers', 'identify:decision': 'Spotting moments', 'identify:vision': 'Naming subjects',
    group: 'Grouping bursts', pick: 'Picking keepers',
  };
  for (const [id, name] of Object.entries(expected)) assert.equal(stepName(id), name);
  assert.equal(stepName('vision', 'identify'), 'Naming subjects');
  assert.equal(stepName('load', 'identify'), 'Opening photos');
  assert.equal(stepName('read', 'identify'), 'Reading numbers', 'the identify row reads numbers, not photos');
  assert.equal(stepName('read'), 'Reading photos', 'the import row opens photos');
  assert.equal(stepName('mystery'), '', 'an unknown id never gets an invented name');
  assert.equal(stepName(null), '');
});

test('no step name leaks model, worker, lane or engine language', () => {
  for (const name of [...Object.values(STEP_NAMES), ...Object.values(IDENTIFY_STEP_NAMES)]) {
    assert.doesNotMatch(name, /model|worker|lane|gpu|vram|ocr|vlm|ingest|scan|identify:/i, name);
  }
});

test('the steps strip drops DONE and names each real step', () => {
  const nodes = [
    { id: 'read', state: 'done' }, { id: 'detect', state: 'active' }, { id: 'group', state: 'pending', off: false }, { id: 'done', state: 'pending' },
  ];
  assert.deepEqual(photoSteps(nodes), [
    { id: 'read', name: 'Reading photos', state: 'done', off: false },
    { id: 'detect', name: 'Finding subjects', state: 'active', off: false },
    { id: 'group', name: 'Grouping bursts', state: 'pending', off: false },
  ]);
  const identify = photoSteps([{ id: 'load', state: 'done' }, { id: 'read', state: 'active' }, { id: 'result', state: 'pending' }], 'identify');
  assert.deepEqual(identify.map((s) => s.name), ['Opening photos', 'Reading numbers', 'Finished']);
  assert.deepEqual(photoSteps(null), []);
});

test('the header sentence is "step · done of total · time left", with only the parts it has', () => {
  assert.equal(
    heroSentence({ step: 'Checking sharpness', done: 40, total: 100, left: 'about 2 min left' }),
    'Checking sharpness · 40 of 100 · about 2 min left',
  );
  assert.equal(heroSentence({ step: 'Naming subjects', done: 0, total: 12 }), 'Naming subjects · 0 of 12');
  assert.equal(heroSentence({ step: 'Getting ready' }), 'Getting ready', 'no count before the first item');
  assert.equal(heroSentence({ step: 'Grouping bursts', done: 2000, total: 3061 }), 'Grouping bursts · 2,000 of 3,061');
  assert.equal(heroSentence({}), '');
  assert.equal(heroSentence({ done: 5, total: 0 }), '', 'a zero total is not "5 of 0"');
});

test('time left and the status dot speak photographer, not terminal', () => {
  assert.equal(leftWords('about 2 min left'), 'about 2 min left');
  assert.equal(leftWords('estimating…'), 'Working out time left');
  assert.equal(leftWords('almost done'), 'almost done');
  assert.equal(leftWords(''), '');
  assert.equal(statusWord('scan'), 'Scanning');
  assert.equal(statusWord('scan', true), 'Paused');
  assert.equal(statusWord('starting', true), 'Getting ready', 'nothing is paused before it starts');
  assert.equal(statusWord('done', true), 'Complete');
  assert.equal(statusWord('stopped'), 'Stopped');
  assert.equal(statusWord('error'), 'Failed');
  assert.equal(statusWord('vision'), 'Working');
  assert.equal(statusWord('group'), 'Working', 'the sentence already names the step');
});
