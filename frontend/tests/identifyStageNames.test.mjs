import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import {
  continueReadingLabel, skipButtonLabel, skipHeaderNote, skippedChip, stageName,
} from '../src/lib/stageState.mjs';

test('the moments stage has one photographer name: Spotting moments', () => {
  assert.equal(stageName('identify:decision'), 'Spotting moments');
  assert.equal(skippedChip('identify:decision').label, 'Spotting moments skipped');
  assert.match(skippedChip('identify:decision').note, /Spotting moments/);
  assert.match(skipHeaderNote('identify:decision', 'Skipping Spotting moments: no peaks.'), /Spotting moments/);
  assert.doesNotMatch(skipHeaderNote('identify:decision'), /Decision/);
});

test('the Skip button is "{action} {stage}", never glued together', () => {
  assert.equal(skipButtonLabel('Spotting moments'), 'Skip Spotting moments');
  assert.equal(skipButtonLabel('Reading numbers'), 'Skip Reading numbers');
  const source = readFileSync(new URL('../src/components/StageHolds.tsx', import.meta.url), 'utf8');
  assert.match(source, /\{skipButtonLabel\(label\)\}/);
  assert.doesNotMatch(source, /\{t\("Skip"\)\}\{label\}/);
});

test('Continue names the stage it will actually do first', () => {
  assert.equal(continueReadingLabel('identify:vision'), 'Continue reading · Naming subjects');
  assert.equal(continueReadingLabel('identify:ocr'), 'Continue reading · Reading numbers');
  assert.equal(continueReadingLabel(null), 'Continue reading');
  assert.equal(continueReadingLabel(''), 'Continue reading');
});
