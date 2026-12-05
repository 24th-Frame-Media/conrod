import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { IDENTIFY_STEP_NAMES, STEP_NAMES, driveNote, heroSentence, leftWords, photoSteps, statusWord, stepName, stepStripStates, waitingLine } from '../src/lib/progressWords.mjs';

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

test('the step strip lights only the stage the header names, never every busy stage', () => {
  const steps = [
    { id: 'read', name: 'Reading photos', state: 'active', off: false },
    { id: 'detect', name: 'Finding subjects', state: 'active', off: false },
    { id: 'sharpness', name: 'Checking sharpness', state: 'active', off: false },
    { id: 'faces', name: 'Finding faces', state: 'pending', off: true },
    { id: 'group', name: 'Grouping bursts', state: 'pending', off: false },
  ];
  assert.deepEqual(stepStripStates(steps, 'detect').map((s) => s.state), ['done', 'active', 'pending', 'pending', 'pending']);
  assert.deepEqual(stepStripStates(steps, 'done').map((s) => s.state), ['done', 'done', 'done', 'pending', 'done'], 'off stays off');
  assert.deepEqual(stepStripStates(steps, 'starting').map((s) => s.state), ['pending', 'pending', 'pending', 'pending', 'pending']);
  assert.deepEqual(stepStripStates(steps, 'mystery').map((s) => s.state), ['active', 'active', 'active', 'pending', 'pending'], 'an unknown id leaves the engine states alone');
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

test('before any worker has a photo, the panel says what is being read and how far along', () => {
  assert.equal(waitingLine({ step: 'read', done: 120, total: 1284 }), 'Reading photos · 120 of 1,284');
  assert.equal(waitingLine({ step: 'detect', done: 0, total: 40 }), 'Finding subjects · 0 of 40');
  assert.equal(waitingLine({ total: 0 }), 'Reading photos', 'no count until there is one');
  assert.equal(waitingLine(), 'Reading photos');
  assert.equal(waitingLine({ step: 'mystery', done: 1, total: 2 }), 'Reading photos · 1 of 2');
});

test('a slow or network drive gets one calm line and a fast one none', () => {
  assert.equal(driveNote('slow'), 'Your photos are on a hard drive, so Conrod reads them one at a time to keep it steady.');
  assert.equal(driveNote('network'), 'Your photos are on another computer, so Conrod reads them one at a time.');
  for (const fast of ['fast', null, undefined, '', 'unknown']) assert.equal(driveNote(fast), '', String(fast));
  for (const drive of ['slow', 'network']) assert.doesNotMatch(driveNote(drive), /[\u2014\u2013]|disk i\/o|rotational|hdd/i);
});

test('the scan payload carries the drive and the screen uses it instead of the old waiting text', () => {
  const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
  const ingest = read('../src/screens/Ingest.tsx');
  assert.doesNotMatch(ingest, /Waiting for the workers to pick up the first frames/);
  assert.match(ingest, /driveNote\(p\?\.drive\)/);
  assert.match(ingest, /waitingLine\(\{ step: p\?\.stage, done: p\?\.done, total: p\?\.total \}\)/);
  assert.match(read('../src/lib/types.ts'), /drive\?: ScanDrive \| null;/);
  assert.match(read('../src/lib/types.ts'), /export type ScanDrive = 'fast' \| 'slow' \| 'network';/);
  assert.match(read('../src/lib/mockIngest.ts'), /drive: opts\.drive \?\? 'fast'/);
  assert.match(read('../src/lib/mock.ts'), /drive: driveParam\(p\.get\('drive'\)\)/);
});
