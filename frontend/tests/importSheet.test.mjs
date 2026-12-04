import test from 'node:test';
import assert from 'node:assert/strict';
import policies from '../src/lib/presetPolicies.mjs';
import { applyOverrides } from '../src/lib/presetPolicy.mjs';
import { importActionLabel, importBlockedReason, policySentence } from '../src/lib/importSheet.mjs';

test('the import button counts the photos it was given, and says the plain verb otherwise', () => {
  assert.equal(importActionLabel({}), 'Import photos');
  assert.equal(importActionLabel({ count: null }), 'Import photos');
  assert.equal(importActionLabel({ count: 0 }), 'Import photos');
  assert.equal(importActionLabel({ count: 1 }), 'Import 1 photo');
  assert.equal(importActionLabel({ count: 1284 }), 'Import 1,284 photos');
  assert.equal(importActionLabel({ count: 1284, scanning: true }), 'Add to queue');
});

test('the reason names exactly what is missing, and nothing when all is ready', () => {
  assert.equal(importBlockedReason({ root: '' }), 'Choose a folder to import.');
  assert.equal(importBlockedReason({ root: '   ' }), 'Choose a folder to import.');
  assert.equal(importBlockedReason({ root: 'D:\\Photos\\Bathurst' }), null);
  assert.equal(importBlockedReason({ root: 'D:\\Photos\\Bathurst', gapOk: false }), 'Burst gap must be between 0.1 and 60 seconds.');
  assert.equal(importBlockedReason({ root: '', busy: true }), 'Starting the import…');
});

test('the collapsed checklist line is one sentence built from the switches that are on', () => {
  const track = applyOverrides(policies['motorsport-track']);
  const line = policySentence(track);
  assert.match(line, /^For /);
  assert.match(line, /look for cars and bikes and people/);
  assert.match(line, /read race numbers/);
  assert.match(line, /and pick keepers\.$/);
  // Turning the detectors off leaves nothing to look for or read.
  const bare = applyOverrides(policies['motorsport-track'], { vehicles: false, people: false, moments_detect: false });
  assert.equal(policySentence(bare), 'For Track days, Conrod will pick keepers.');
  const wedding = applyOverrides(policies.wedding);
  assert.doesNotMatch(policySentence(wedding), /race number/i);
  assert.equal(policySentence(null), '');
});
