import assert from 'node:assert/strict';
import test from 'node:test';
import { mockChooserFolder, mockHome, mockJoin, mockOS, mockPictures } from '../src/lib/mockPaths.mjs';

// The browser mock is the only place that invents a folder. It must spell it
// the way the machine running the dev server spells paths: a Windows path on
// this Linux box was the bug.

test('mockOS prefers the explicit platform fields, then the user agent', () => {
  assert.equal(mockOS({ userAgentData: { platform: 'Windows' }, platform: 'Win32' }), 'windows');
  assert.equal(mockOS({ platform: 'Win32' }), 'windows');
  assert.equal(mockOS({ platform: 'Linux x86_64' }), 'unix');
  assert.equal(mockOS({ platform: 'MacIntel' }), 'unix');
  assert.equal(mockOS({ userAgent: 'Mozilla/5.0 (Windows NT 10.0; Win64; x64)' }), 'windows');
  assert.equal(mockOS({ userAgent: 'Mozilla/5.0 (X11; Linux x86_64)' }), 'unix');
  // No navigator: the running platform answers (Node reports one on Windows).
  assert.equal(mockOS(undefined), process.platform === 'win32' ? 'windows' : 'unix');
});

test('the mock pictures folder keeps the running platform shape', () => {
  assert.equal(mockHome('windows'), 'C:\\Users\\you');
  assert.equal(mockHome('unix'), '/home/photographer');
  assert.equal(mockPictures('windows'), 'C:\\Users\\you\\Pictures');
  assert.equal(mockPictures('unix'), '/home/photographer/Pictures');
  assert.equal(mockChooserFolder({ platform: 'Win32' }), 'C:\\Users\\you\\Pictures\\2026\\10\\Challenge Bathurst');
  assert.equal(mockChooserFolder({ platform: 'Linux x86_64' }), '/home/photographer/Pictures/2026/10/Challenge Bathurst');
});

test('mockJoin joins with the platform separator and collapses stray slashes', () => {
  assert.equal(mockJoin('unix', '/home/photographer/Pictures', '2026', '10', 'Challenge Bathurst'), '/home/photographer/Pictures/2026/10/Challenge Bathurst');
  assert.equal(mockJoin('unix', '/home/photographer/', '/Pictures/', 'IMG_4200.CR3'), '/home/photographer/Pictures/IMG_4200.CR3');
  assert.equal(mockJoin('windows', 'C:\\Users\\you\\Pictures', 'IMG_4200.CR3'), 'C:\\Users\\you\\Pictures\\IMG_4200.CR3');
  assert.equal(mockJoin('unix', '/home/photographer', '', null, undefined), '/home/photographer');
});

test('no mock answer carries the wrong platform separators', () => {
  const linux = mockChooserFolder({ platform: 'Linux x86_64' });
  const windows = mockChooserFolder({ platform: 'Win32' });
  assert.equal(linux.includes('\\'), false);
  assert.equal(linux.startsWith('/'), true);
  assert.equal(windows.includes('/'), false);
  assert.equal(/^[A-Za-z]:\\/.test(windows), true);
});
