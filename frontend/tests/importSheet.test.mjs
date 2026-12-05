import test from 'node:test';
import assert from 'node:assert/strict';
import policies from '../src/lib/presetPolicies.mjs';
import { applyOverrides } from '../src/lib/presetPolicy.mjs';
import { importActionLabel, importBlockedReason, policySentence, writePromise, writePromiseFor, writesOnImport } from '../src/lib/importSheet.mjs';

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
  assert.equal(importBlockedReason({ root: 'D:\\Photos\\Bathurst', gapOk: false }), 'Burst gap goes from 0.1 to 60 s.');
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

test('the scan promise names exactly what lands in the XMP sidecar for every write switch', () => {
  assert.equal(
    writePromise({}),
    "Conrod will write a star rating and a blue pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.",
  );
  assert.equal(
    writePromise({ label: false }),
    "Conrod will write a star rating into each file's XMP sidecar as it scans. Your RAW files are never changed.",
  );
  assert.equal(
    writePromise({ rating: false }),
    "Conrod will write a blue pick label into each file's XMP sidecar as it scans. Your RAW files are never changed.",
  );
  assert.equal(
    writePromise({ rating: false, label: false }),
    "Conrod will write a pick keyword into each file's XMP sidecar as it scans. Your RAW files are never changed.",
  );
  assert.equal(
    writePromise({ rating: false, label: false, picks: false }),
    'Conrod will not write anything to your files as it scans. Your RAW files are never changed.',
  );
  // The engine's auto-apply gate is part of the truth, even when all three switches are on.
  assert.equal(
    writePromise({ autoApply: false }),
    'Conrod will not write anything to your files as it scans. Your RAW files are never changed.',
  );
  // The colour comes from Settings, not a hardcoded blue.
  assert.match(writePromise({ colour: 'Red' }), /a red pick label/);
});

test('an album promise reads its own stored switches before the global defaults', () => {
  const globals = { write_rating: true, write_label: true, mark_burst_picks: true, auto_apply: true, pick_label: 'Blue' };
  const off = { settings_json: JSON.stringify({ auto_apply: false }) };
  assert.equal(writePromiseFor(off, globals), 'Conrod will not write anything to your files as it scans. Your RAW files are never changed.');
  const batch = { settings_json: JSON.stringify({ write_label: false, pick_label: 'Green' }) };
  assert.match(writePromiseFor(batch, globals), /Conrod will write a star rating into each file's XMP sidecar/);
  assert.equal(writePromiseFor({ settings_json: null }, globals), writePromise({}));
});

test('the import tick starts on only when every write switch and the gate are on', () => {
  assert.equal(writesOnImport({}), true);
  assert.equal(writesOnImport({ auto_apply: false }), false);
  assert.equal(writesOnImport({ write_rating: false }), false);
  assert.equal(writesOnImport({ write_label: false }), false);
  assert.equal(writesOnImport({ mark_burst_picks: false }), false);
});
