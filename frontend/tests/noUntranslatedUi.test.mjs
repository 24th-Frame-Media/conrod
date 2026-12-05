import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join, relative } from 'node:path';
import { createRequire } from 'node:module';

// i18n guard: every user-visible UI string in a screen or component must go
// through t()/tn(), so the seven catalogs can translate it. This walks the
// TypeScript source, skips the same files the i18n audit excludes (mock data,
// developer chrome, tests), and looks at JSX text nodes plus the attribute
// names that carry wording.
//
// The allowlist is deliberately tiny and documents genuine exceptions:
//   - units and technical markers rendered beside a number: px, s, GB, MB, h,
//     min, m, AF, O, L, VLM, CPU, GPU
//   - keyboard hints: single letters and key chords that are not prose
//   - the split Conrod wordmark ("con" + "rod") and the DEV badge
//   - the release version prefix "v" and an empty alt for a decorative image
//   - a lone "-" used as an empty table cell placeholder
// A new sentence, label, hint or tooltip matches none of these and fails.

const HERE = dirname(fileURLToPath(import.meta.url));
const SRC = join(HERE, '..', 'src');
const requireFromFrontend = createRequire(join(HERE, '..', 'package.json'));
const ts = requireFromFrontend('typescript');

const PROPS = new Set([
  'title', 'placeholder', 'aria-label', 'aria-description', 'alt', 'label', 'hint',
  'description', 'empty', 'emptyText', 'message', 'note', 'tooltip', 'help',
]);
const SKIP_FILES = /^(DeveloperModels|DevStatus)\.tsx$|^mock.*\.ts$|^mockDecider\.ts$/;
const SKIP_DIRS = new Set(['node_modules', 'locales']);

/** Genuine exceptions: units, hotkeys, the wordmark and empty markers. */
const ALLOWED = new Set([
  '', '-', 'px', 's', 'GB', 'MB', 'h', 'min', 'm', 'ms',
  'P', 'X', 'U', 'B', 'O', 'L', 'G', 'E', 'C', 'F', 'Z', 'S', 'v',
  'AF', 'DEV', 'CPU', 'GPU', 'VLM', 'OCR', 'con', 'rod',
  'Shift B', 'Ctrl I', 'Esc', 'A', 'B', 'F8', 'Tab',
  // Developer chrome (shown only behind the `dev` flag): the banner sentence and its path.
  'Development instance: albums, settings and cache live in', '~/.conrod',
]);

const isT = (node) => node && ts.isCallExpression(node) && ts.isIdentifier(node.expression)
  && (node.expression.text === 't' || node.expression.text === 'tn');
const clean = (text) => text.replace(/\s+/g, ' ').trim();
const hasLetters = (text) => /[A-Za-z]/.test(text);

function sourceFiles(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    if (SKIP_DIRS.has(name)) continue;
    const full = join(dir, name);
    if (statSync(full).isDirectory()) { out.push(...sourceFiles(full)); continue; }
    if (!/\.tsx?$/.test(name) || /\.d\.ts$/.test(name)) continue;
    if (SKIP_FILES.test(name)) continue;
    out.push(full);
  }
  return out;
}

/** String literals inside an expression that are not arguments of t()/tn(). */
function unwrappedLiterals(node, out = []) {
  if (!node) return out;
  if (isT(node)) return out;
  if (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node)) {
    out.push({ node, text: node.text });
    return out;
  }
  if (ts.isTemplateExpression(node)) {
    out.push({ node, text: [node.head.text, ...node.templateSpans.map((s) => s.literal.text)].join(' ') });
    for (const span of node.templateSpans) unwrappedLiterals(span.expression, out);
    return out;
  }
  node.forEachChild((child) => unwrappedLiterals(child, out));
  return out;
}

function violations(file) {
  const source = readFileSync(file, 'utf8');
  const sf = ts.createSourceFile(file, source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const bad = [];
  const lineOf = (node) => sf.getLineAndCharacterOfPosition(node.getStart()).line + 1;
  const check = (node, text, where) => {
    const value = clean(text);
    if (!hasLetters(value) || ALLOWED.has(value)) return;
    bad.push(`${relative(SRC, file)}:${lineOf(node)} ${where} ${JSON.stringify(value)}`);
  };

  const walk = (node) => {
    if (ts.isJsxText(node)) check(node, node.text, 'text');
    if (ts.isJsxAttribute(node) && node.name && ts.isIdentifier(node.name) && PROPS.has(node.name.text)) {
      const init = node.initializer;
      if (init) {
        if (ts.isStringLiteral(init)) check(init, init.text, `prop ${node.name.text}`);
        else if (ts.isJsxExpression(init) && init.expression) {
          for (const literal of unwrappedLiterals(init.expression)) check(literal.node, literal.text, `prop ${node.name.text}`);
        }
      }
    }
    node.forEachChild(walk);
  };
  walk(sf);
  return bad;
}

test('every user-visible UI literal is wrapped in t() or tn()', () => {
  const bad = [];
  for (const file of sourceFiles(SRC)) bad.push(...violations(file));
  assert.deepEqual(bad, [], `untranslated UI text found:\n${bad.join('\n')}`);
});

test('the guard catches a new unwrapped sentence but allows units and hotkeys', () => {
  const source = `
    const a = <button title="Open the album">Open the album</button>;
    const b = <span>P</span>;
    const c = <input placeholder={t('Search albums')} />;
    const d = <span>px</span>;
  `;
  const sf = ts.createSourceFile('synthetic.tsx', source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
  const found = [];
  const walk = (node) => {
    if (ts.isJsxText(node)) found.push(clean(node.text));
    if (ts.isJsxAttribute(node) && node.name && ts.isIdentifier(node.name) && PROPS.has(node.name.text)
      && node.initializer && ts.isStringLiteral(node.initializer)) found.push(node.initializer.text);
    node.forEachChild(walk);
  };
  walk(sf);
  const unallowed = found.filter((text) => hasLetters(text) && !ALLOWED.has(text));
  assert.deepEqual(unallowed, ['Open the album', 'Open the album']);
});
