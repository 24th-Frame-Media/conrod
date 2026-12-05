#!/usr/bin/env node
// Translation tooling for the Conrod frontend.
//
//   node scripts/i18n.mjs extract   scan frontend/src for t()/tn()/tx() calls
//                                   and write frontend/src/locales/en.json
//   node scripts/i18n.mjs check     compare every catalog against en.json:
//                                   missing keys, extra keys, placeholder drift
//
// English is the source language: en.json is generated, never hand-edited.
// The scan uses the TypeScript parser (frontend/node_modules) so comments and
// ordinary string literals are never mistaken for translatable text.

import { readFileSync, readdirSync, writeFileSync, statSync, existsSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { createRequire } from 'node:module';

const HERE = dirname(fileURLToPath(import.meta.url));
const REPO = resolve(HERE, '..');
const SRC = join(REPO, 'frontend', 'src');
const LOCALES = join(SRC, 'locales');
const EN = join(LOCALES, 'en.json');
const CODES = ['es', 'de', 'fr', 'ja', 'pt-BR', 'zh-Hans', 'tr'];

const requireFromFrontend = createRequire(join(REPO, 'frontend', 'package.json'));
const ts = requireFromFrontend('typescript');

const SKIP_DIRS = new Set(['locales', 'node_modules']);
const SKIP_FILES = new Set(['i18n.mjs', 'i18n.d.mts', 'i18n.ts']);

function sourceFiles(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    if (SKIP_DIRS.has(name)) continue;
    const full = join(dir, name);
    if (statSync(full).isDirectory()) {
      out.push(...sourceFiles(full));
      continue;
    }
    if (SKIP_FILES.has(name)) continue;
    if (/\.(tsx?|mjs)$/.test(name) && !/\.d\.mts$/.test(name)) out.push(full);
  }
  return out;
}

const literal = (node) => (
  node && (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) ? node.text : null
);

function walk(node, visit) {
  visit(node);
  node.forEachChild((child) => walk(child, visit));
}

/**
 * Every translatable call under `dir`.
 * Returns a Map key -> English value: a string for t(), {one, other} for tn().
 * Key shape matches src/lib/i18n.mjs: "text", "context|text",
 * "one|other", "context|one|other".
 */
export function scanSource(dir = SRC) {
  const found = new Map();
  for (const file of sourceFiles(dir)) {
    const text = readFileSync(file, 'utf8');
    const source = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    walk(source, (node) => {
      if (!ts.isCallExpression(node)) return;
      const callee = node.expression;
      if (!ts.isIdentifier(callee)) return;
      const name = callee.text;
      if (name !== 't' && name !== 'tn' && name !== 'tx') return;
      const args = node.arguments;
      if (args.length === 0) return;
      if (name === 'tx') {
        const message = literal(args[0]);
        if (message === null) return;
        found.set(message, message);
        return;
      }
      if (name === 't') {
        const message = literal(args[0]);
        if (message === null) return;
        const context = args.length >= 3 ? literal(args[2]) : null;
        const key = context ? `${context}|${message}` : message;
        found.set(key, message);
        return;
      }
      const one = literal(args[0]);
      const other = literal(args[1]);
      if (one === null || other === null) return;
      const context = args.length >= 5 ? literal(args[4]) : null;
      const key = context ? `${context}|${one}|${other}` : `${one}|${other}`;
      found.set(key, { one, other });
    });
  }
  return found;
}

/** The sorted plain object written to en.json. */
export function buildEnglish(found) {
  const out = {};
  for (const key of [...found.keys()].sort((a, b) => a.localeCompare(b, 'en'))) {
    out[key] = found.get(key);
  }
  return out;
}

const PLACEHOLDER = /\{([A-Za-z0-9_]+)\}/g;

/** `{done}`, `{total}` in a string or in every category of a plural object. */
export function placeholders(value) {
  const set = new Set();
  const collect = (text) => {
    if (typeof text !== 'string') return;
    for (const match of text.matchAll(PLACEHOLDER)) set.add(match[1]);
  };
  if (value && typeof value === 'object') {
    for (const text of Object.values(value)) collect(text);
  } else {
    collect(value);
  }
  return set;
}

const sameSet = (a, b) => a.size === b.size && [...a].every((x) => b.has(x));

/**
 * Compare one catalog to the English source.
 * `empty` catalogs (the placeholder `{}` files) report no missing keys: they
 * are waiting for a translator, not broken.
 */
export function checkCatalog(english, catalog, code) {
  const missing = [];
  const extra = [];
  const placeholderMismatch = [];
  const keys = Object.keys(catalog);
  if (keys.length === 0) {
    return { code, empty: true, missing, extra, placeholderMismatch, translated: 0 };
  }
  for (const key of Object.keys(english)) {
    if (!(key in catalog)) missing.push(key);
    else if (!sameSet(placeholders(english[key]), placeholders(catalog[key]))) {
      placeholderMismatch.push({
        key,
        english: [...placeholders(english[key])].sort(),
        translation: [...placeholders(catalog[key])].sort(),
      });
    }
  }
  for (const key of keys) if (!(key in english)) extra.push(key);
  return { code, empty: false, missing, extra, placeholderMismatch, translated: keys.length };
}

export function readEnglish() {
  return JSON.parse(readFileSync(EN, 'utf8'));
}

function readCatalog(code) {
  const file = join(LOCALES, `${code}.json`);
  if (!existsSync(file)) return null;
  return JSON.parse(readFileSync(file, 'utf8'));
}

function extract() {
  const found = scanSource();
  const english = buildEnglish(found);
  writeFileSync(EN, `${JSON.stringify(english, null, 2)}\n`, 'utf8');
  console.log(`extract: ${Object.keys(english).length} strings from frontend/src -> ${relative(REPO, EN)}`);
}

function check() {
  const english = readEnglish();
  let failed = false;
  for (const code of CODES) {
    const catalog = readCatalog(code);
    if (catalog === null) {
      console.log(`${code}: no catalog file`);
      continue;
    }
    const result = checkCatalog(english, catalog, code);
    if (result.empty) {
      console.log(`${code}: 0 translated (empty catalog)`);
      continue;
    }
    console.log(`${code}: ${result.translated} translations, ${result.missing.length} missing, ${result.extra.length} extra`);
    for (const key of result.missing) console.log(`  missing: ${key}`);
    for (const key of result.extra) console.log(`  extra: ${key}`);
    for (const item of result.placeholderMismatch) {
      failed = true;
      console.log(`  placeholders differ: ${item.key}`);
      console.log(`    English: ${item.english.join(', ') || '(none)'}`);
      console.log(`    ${code}: ${item.translation.join(', ') || '(none)'}`);
    }
  }
  if (failed) {
    console.error('check: placeholder mismatch');
    process.exit(1);
  }
  console.log('check: placeholders consistent');
}

const main = process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url);
if (main) {
  const command = process.argv[2];
  if (command === 'extract') extract();
  else if (command === 'check') check();
  else {
    console.error('usage: node scripts/i18n.mjs extract|check');
    process.exit(2);
  }
}
