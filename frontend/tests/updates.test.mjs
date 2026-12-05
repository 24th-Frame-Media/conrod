import test from 'node:test';
import assert from 'node:assert/strict';
import { updatesView } from '../src/lib/updates.mjs';

test('a Flatpak is updated by Flatpak, not the Tauri updater', () => {
  assert.equal(updatesView('flatpak'), 'flatpak');
});

test('a standard build keeps the in-app updater', () => {
  assert.equal(updatesView('standard'), 'standard');
  assert.equal(updatesView(undefined), 'standard', 'an old engine without the field still checks');
});
