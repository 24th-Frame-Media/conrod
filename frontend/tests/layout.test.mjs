import test from 'node:test';
import assert from 'node:assert/strict';
import {
  LAYOUT_MODES,
  clampInsp, clampSide, parseSectionOpen, sectionKey, clampStrip, defaultsFor, inspectorOverlays, layoutMode, parseLayout, resolveLayout, toggleAll, togglePanel,
} from '../src/lib/layout.mjs';

test('defaults follow the window: the sidebar is away in the loupe, the inspector is an overlay at 1366', () => {
  const grid = defaultsFor('grid', 1920, 1080);
  assert.deepEqual([grid.sideHidden, grid.inspHidden, grid.sideW, grid.inspW], [false, false, 248, 320]);
  assert.equal(defaultsFor('grid', 1366, 768).inspHidden, true);
  const loupe = defaultsFor('loupe', 1920, 1080);
  assert.deepEqual([loupe.sideHidden, loupe.inspHidden, loupe.stripHidden, loupe.stripH], [true, false, false, 120]);
  const small = defaultsFor('loupe', 1366, 768);
  assert.deepEqual([small.inspW, small.stripH], [288, 96]);
  const big = defaultsFor('grid', 2560, 1440);
  assert.deepEqual([big.sideW, big.inspW], [248, 360]);
  assert.equal(defaultsFor('compare', 2560, 1440).stripH, 140);
});

test('modes without a panel never show it', () => {
  const library = resolveLayout('library', 1920, 1080, { inspHidden: false, stripHidden: false });
  assert.deepEqual([library.inspHidden, library.stripHidden, library.sideHidden], [true, true, false]);
  assert.equal(resolveLayout('grid', 1920, 1080, { stripHidden: false }).stripHidden, true);
});

test('a stored choice wins over the default, and widths are clamped to the window', () => {
  const r = resolveLayout('grid', 1920, 1080, { sideHidden: true, inspHidden: true, sideW: 100, inspW: 9999 });
  assert.equal(r.sideHidden, true);
  assert.equal(r.sideW, 200);
  assert.equal(r.inspW, 576);
  assert.equal(clampSide(9999, 1000), 250);
  assert.equal(clampInsp(1, 1000), 280);
  assert.equal(clampStrip(500, 1000), 250);
  assert.equal(clampStrip(10, 1000), 88);
});

test('stored layout is repaired: only booleans and finite numbers survive', () => {
  assert.deepEqual(parseLayout(null), {});
  assert.deepEqual(parseLayout('not json'), {});
  assert.deepEqual(parseLayout(JSON.stringify({ sideHidden: 'yes', inspHidden: true, sideW: '9', inspW: 300, extra: 1 })), { inspHidden: true, inspW: 300 });
});

test('toggling one panel flips what shows now, and ignores a panel the mode lacks', () => {
  const grid = resolveLayout('grid', 1920, 1080, {});
  assert.deepEqual(togglePanel('grid', grid, 'side'), { sideHidden: true });
  assert.deepEqual(togglePanel('grid', grid, 'strip'), {});
  const loupe = resolveLayout('loupe', 1920, 1080, {});
  assert.deepEqual(togglePanel('loupe', loupe, 'side'), { sideHidden: false });
});

test('backslash hides every panel, then brings back the same set', () => {
  const loupe = resolveLayout('loupe', 1920, 1080, {});
  const hide = toggleAll('loupe', loupe, null);
  assert.deepEqual(hide.patch, { inspHidden: true, stripHidden: true });
  assert.deepEqual(hide.away, ['insp', 'strip']);
  const gone = resolveLayout('loupe', 1920, 1080, hide.patch);
  const back = toggleAll('loupe', gone, hide.away);
  assert.deepEqual(back.patch, { inspHidden: false, stripHidden: false });
  assert.equal(toggleAll('grid', resolveLayout('grid', 1920, 1080, { sideHidden: true, inspHidden: true }), null).patch.sideHidden, false);
});

test('layout mode follows the page and the review view', () => {
  assert.equal(layoutMode('Library'), 'library');
  assert.equal(layoutMode('Settings'), 'settings');
  assert.equal(layoutMode('Scan'), 'progress');
  assert.equal(layoutMode('Identify'), 'progress');
  assert.equal(layoutMode('Review', 'loupe'), 'loupe');
  assert.equal(layoutMode('Review', 'compare'), 'compare');
  assert.equal(layoutMode('Review', 'grid'), 'grid');
  assert.equal(inspectorOverlays('grid', 1366), true);
  assert.equal(inspectorOverlays('loupe', 1366), false);
});

test('sidebar sections remember open or closed per mode', () => {
  assert.notEqual(sectionKey('library', 'status'), sectionKey('loupe', 'status'));
  assert.equal(parseSectionOpen('0', true), false);
  assert.equal(parseSectionOpen('1', false), true);
  assert.equal(parseSectionOpen(null, true), true);
  assert.equal(parseSectionOpen('junk', false), false);
});

test('the size slider has five steps, + and - move one and hold at the ends', async () => {
  const { CELL_STEPS, DEFAULT_CELL, cellIndex, stepCell, parseCell } = await import('../src/lib/layout.mjs');
  assert.deepEqual(CELL_STEPS, [200, 240, 280, 340, 420]);
  assert.equal(DEFAULT_CELL.albums, 340);
  assert.equal(DEFAULT_CELL.bursts, 280);
  assert.equal(stepCell(340, 1), 420);
  assert.equal(stepCell(420, 1), 420);
  assert.equal(stepCell(200, -1), 200);
  assert.equal(stepCell(280, -1), 240);
  assert.equal(cellIndex(300), 2);
  assert.equal(parseCell('999', 280), 420);
  assert.equal(parseCell(null, 280), 280);
  assert.equal(parseCell('abc', 340), 340);
});

test('the sidebar is the same width on every screen and window size', () => {
  const widths = new Set();
  for (const mode of LAYOUT_MODES) for (const [w, h] of [[1366, 768], [1920, 1080], [2560, 1440]]) widths.add(defaultsFor(mode, w, h).sideW);
  assert.deepEqual([...widths], [248]);
});
