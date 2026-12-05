import test from 'node:test';
import assert from 'node:assert/strict';
import { __setCatalogForTests, setLocale } from '../src/lib/i18n.mjs';
import { engineText } from '../src/lib/engineText.mjs';

const reset = () => {
  __setCatalogForTests('en', {});
  setLocale('en');
};

test('fixed engine phrases come back unchanged in English', () => {
  reset();
  const phrases = [
    'Finding photos',
    'Reading capture times',
    'Loading the detector',
    'Loading face detector',
    'Judging moments',
    'Grouping bursts',
    'Picking keepers',
    'Applying stars and picks',
    'Saving scan result',
    'Opening library',
    'Indexing album',
    'Identifying album',
    'Grouping album',
    'Removing album from library',
    'Resetting identifications',
    'Sending verdicts to Lightroom',
    'Showing finished bursts',
    'Scoring taste',
    'Measuring',
    'Loading preview',
    'Identification',
    'Starting the queued album',
    'Ready.',
    'Turned off in Settings.',
    'Not installed yet.',
    'Opening your library',
    'Checking models',
    'No albums yet',
    'Nothing to resume',
    'ExifTool found',
    'Not trained yet.',
    'unsupported RAW',
  ];
  for (const phrase of phrases) assert.equal(engineText(phrase), phrase);
});

test('a skipped path keeps the path, spaces and all', () => {
  reset();
  assert.equal(
    engineText('Skipped /photos/Bathurst 1000/IMG 0042.CR3'),
    'Skipped /photos/Bathurst 1000/IMG 0042.CR3',
  );
});

test('the video memory line keeps both values', () => {
  reset();
  assert.equal(
    engineText('Not enough video memory: 3.9 GB free, needs 4.3 GB.'),
    'Not enough video memory: 3.9 GB free, needs 4.3 GB.',
  );
});

test('error samples keep the file and leave a known reason intact in English', () => {
  reset();
  assert.equal(engineText('bad.cr3: unsupported RAW'), 'bad.cr3: unsupported RAW');
  assert.equal(
    engineText('Bathurst 1000/IMG 0001.CR3: no preview in this file'),
    'Bathurst 1000/IMG 0001.CR3: no preview in this file',
  );
  assert.equal(engineText('odd.cr2: quantum flux'), 'odd.cr2: quantum flux');
});

test('counts, sizes, kinds and installing lines', () => {
  reset();
  const lines = [
    '3 bursts',
    '12 albums',
    '1 album',
    'All 11 models are on disk',
    '3 models need downloading',
    '1 model needs downloading',
    'Not downloaded yet (2.6 GB).',
    'Installing detector',
    'Installing decision model: decider-2b.gguf',
    'Identifying · album 12',
    'Importing 3 of 10',
    'Removed 4 files',
    'Reading 120 photos',
    'Looking at 40 frames again for subjects',
    'Comparing bursts 2/7',
    'Reading focus points: 30/42 RAW, 18 with a focus point',
  ];
  for (const line of lines) assert.equal(engineText(line), line);
});

test('a start failure keeps the server tail verbatim', () => {
  reset();
  const message = 'Built-in vision server failed to start (exit status: 1). Server said: boom';
  assert.equal(engineText(message), message);
});

test('failures with a reason prefix keep the reason', () => {
  reset();
  assert.equal(engineText('Could not check: the disk is full'), 'Could not check: the disk is full');
  assert.equal(engineText('text read: timed out'), 'text read: timed out');
});

test('an unknown engine phrase is returned unchanged, never blank', () => {
  reset();
  assert.equal(engineText('Some future engine sentence'), 'Some future engine sentence');
  assert.equal(engineText(''), '');
  assert.equal(engineText(null), '');
  assert.equal(engineText(undefined), '');
});

test('a catalog translates fixed phrases, patterns and error reasons', () => {
  __setCatalogForTests('en', {
    'Finding photos': 'Fotos finden',
    'Judging moments': 'Momente bewerten',
    'Skipped {path}': 'Übersprungen: {path}',
    'Not enough video memory: {free} free, needs {needs}.': 'Zu wenig Grafikspeicher: {free} frei, {needs} nötig.',
    '{file}: {reason}': '{file}: {reason}',
    'unsupported RAW': 'nicht unterstütztes RAW',
    'Ready.': 'Bereit.',
    'Installing {name}': '{name} wird geladen',
    '{n} burst|{n} bursts': { one: '{n} Serie', other: '{n} Serien' },
  });
  assert.equal(engineText('Finding photos'), 'Fotos finden');
  assert.equal(engineText('Judging moments'), 'Momente bewerten');
  assert.equal(engineText('Ready.'), 'Bereit.');
  assert.equal(engineText('Skipped /photos/Bathurst 1000/IMG 0042.CR3'), 'Übersprungen: /photos/Bathurst 1000/IMG 0042.CR3');
  assert.equal(
    engineText('Not enough video memory: 3.9 GB free, needs 4.3 GB.'),
    'Zu wenig Grafikspeicher: 3.9 GB frei, 4.3 GB nötig.',
  );
  assert.equal(engineText('bad.cr3: unsupported RAW'), 'bad.cr3: nicht unterstütztes RAW');
  assert.equal(engineText('Installing detector'), 'detector wird geladen');
  assert.equal(engineText('5 bursts'), '5 Serien');
  reset();
});

test('a translated prefix and an unknown tail leave the tail alone', () => {
  __setCatalogForTests('en', { 'Could not check: {reason}': 'Prüfung fehlgeschlagen: {reason}' });
  assert.equal(engineText('Could not check: disk full'), 'Prüfung fehlgeschlagen: disk full');
  reset();
});
