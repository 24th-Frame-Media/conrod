import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join } from 'node:path';
import {
  AUTO, LOCALES, LOCALE_CODES, __setCatalogForTests, detectLocale, fmtDuration, fmtNumber,
  getLocale, getLocaleChoice, normalizeLocale, setLocale, t, tn, tx,
} from '../src/lib/i18n.mjs';
import { buildEnglish, checkCatalog, placeholders, scanSource } from '../../scripts/i18n.mjs';

const HERE = dirname(fileURLToPath(import.meta.url));
const EN = join(HERE, '..', 'src', 'locales', 'en.json');
const english = JSON.parse(readFileSync(EN, 'utf8'));

const reset = () => {
  __setCatalogForTests('en', {});
  setLocale('en');
};

test('English is the source: t() returns the text unchanged', () => {
  reset();
  assert.equal(t('Settings'), 'Settings');
  assert.equal(t('Reading photos'), 'Reading photos');
});

test('tx() marks a data-table source and returns it unchanged', () => {
  reset();
  assert.equal(tx('Newest first'), 'Newest first');
  assert.equal(t(tx('Newest first')), 'Newest first');
  assert.ok('Newest first' in english, 'the extractor sees tx() literals');
});

test('placeholders fill from vars, and a missing value stays visible', () => {
  reset();
  assert.equal(t('Reading photos {done} of {total}', { done: 40, total: 120 }), 'Reading photos 40 of 120');
  assert.equal(t('Reading photos {done} of {total}', { done: 40 }), 'Reading photos 40 of {total}');
});

test('a context picks a different English word without changing the source text', () => {
  reset();
  __setCatalogForTests('en', { 'button|Stop': 'STOP', Stop: 'STOPPED' });
  assert.equal(t('Stop', undefined, 'button'), 'STOP');
  assert.equal(t('Stop'), 'STOPPED');
  reset();
});

test('tn() uses one/other in English and Intl.PluralRules elsewhere', () => {
  reset();
  assert.equal(tn('1 photo', '{n} photos', 1, { n: 1 }), '1 photo');
  assert.equal(tn('1 photo', '{n} photos', 0, { n: 0 }), '0 photos');
  __setCatalogForTests('en', {
    '1 photo|{n} photos': { one: '1 foto', other: '{n} fotos', many: '{n} de fotos' },
  });
  assert.equal(tn('1 photo', '{n} photos', 1, { n: 1 }), '1 foto');
  assert.equal(tn('1 photo', '{n} photos', 3, { n: 3 }), '3 fotos');
  reset();
});

test('a missing plural category falls back to other, then to English', () => {
  reset();
  __setCatalogForTests('en', { '1 frame|{n} frames': { one: '1 Bild' } });
  assert.equal(tn('1 frame', '{n} frames', 2, { n: 2 }), '2 frames');
  reset();
});

test('an unknown key or empty catalog never yields a blank or the key id', () => {
  reset();
  assert.equal(t('Not in any catalog'), 'Not in any catalog');
  __setCatalogForTests('en', {});
  assert.equal(t('All photos read'), 'All photos read');
});

test('locale detection maps the system language, with pt and zh families', () => {
  assert.equal(normalizeLocale('en-GB'), 'en');
  assert.equal(normalizeLocale('pt-PT'), 'pt-BR');
  assert.equal(normalizeLocale('zh-CN'), 'zh-Hans');
  assert.equal(normalizeLocale('zh-Hant'), 'zh-Hans');
  assert.equal(normalizeLocale('de-AT'), 'de');
  assert.equal(normalizeLocale('ja'), 'ja');
  assert.equal(normalizeLocale('xx-YY'), 'en');
  assert.equal(normalizeLocale(''), 'en');
  assert.equal(typeof detectLocale(), 'string');
});

test('LOCALES lists the eight native names in order', () => {
  assert.deepEqual(LOCALES.map((l) => l.name), [
    'English', 'Español', 'Deutsch', 'Français', '日本語', 'Português (Brasil)', '简体中文', 'Türkçe',
  ]);
  assert.equal(LOCALE_CODES.length, 8);
  assert.equal(AUTO, 'auto');
  setLocale('en');
  assert.equal(getLocaleChoice(), 'en');
  assert.equal(getLocale(), 'en');
});

test('numbers and durations follow the locale, and English grouping stays the same', () => {
  assert.equal(fmtNumber(2356), '2,356');
  assert.equal(fmtDuration(45), '45 s');
  assert.equal(fmtDuration(120), '2 min');
  assert.equal(fmtDuration(7200), '2 h');
});

test('en.json matches the source exactly and regenerating it is stable', () => {
  const found = scanSource();
  const built = buildEnglish(found);
  assert.deepEqual(built, english, 'run: node scripts/i18n.mjs extract');
  assert.deepEqual(buildEnglish(scanSource()), built, 'extract is stable');
});

test('every source string carries the placeholders its English text has', () => {
  const result = checkCatalog(english, english, 'en');
  assert.deepEqual(result.placeholderMismatch, []);
  assert.deepEqual(result.missing, []);
  assert.equal(result.translated, Object.keys(english).length);
});

test('placeholders read from strings and from every plural category', () => {
  assert.deepEqual([...placeholders('{done} of {total}')].sort(), ['done', 'total']);
  assert.deepEqual([...placeholders({ one: '{n} photo', other: '{n} photos' })], ['n']);
});

test('checkCatalog reports a missing placeholder and extra keys', () => {
  const source = { 'Reading {done} of {total}': 'Reading {done} of {total}' };
  const result = checkCatalog(source, { 'Reading {done} of {total}': 'Lesen {done}', Other: 'x' }, 'de');
  assert.equal(result.placeholderMismatch.length, 1);
  assert.deepEqual(result.extra, ['Other']);
});

test('empty catalogs are reported as not translated, not as broken', () => {
  const result = checkCatalog({ One: 'One' }, {}, 'de');
  assert.equal(result.empty, true);
  assert.deepEqual(result.missing, []);
});
