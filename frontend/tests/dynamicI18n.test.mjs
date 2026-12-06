import test from 'node:test';
import assert from 'node:assert/strict';
import { readFileSync, readdirSync, statSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { dirname, join, relative } from 'node:path';
import { createRequire } from 'node:module';

// Dynamic-i18n guard: every t()/tn() call whose message is not a plain string
// literal must either read a source marked with tx() in a data table, or be a
// value this test allowlists as engine text, a runtime-composed line, a prop
// forwarded from a translated caller, or a generic helper. A new dynamic call
// that is neither fails here, so a label cannot silently stay English.
//
// The TABLE list names the dynamic expressions whose English source lives in a
// tx() marked table (settings.mjs, types.ts, subjects.mjs, surface.mjs,
// aiCard.mjs, wizard.mjs, sideFilters.mjs, workflow.mjs and friends). The
// MARKED list pins the files that must keep their tx() markers.

const HERE = dirname(fileURLToPath(import.meta.url));
const SRC = join(HERE, '..', 'src');
const EN = join(HERE, '..', 'src', 'locales', 'en.json');
const requireFromFrontend = createRequire(join(HERE, '..', 'package.json'));
const ts = requireFromFrontend('typescript');

const SKIP_DIRS = new Set(['locales', 'node_modules']);
const SKIP_FILES = new Set(['i18n.mjs', 'i18n.d.mts', 'i18n.ts']);

function sourceFiles(dir) {
  const out = [];
  for (const name of readdirSync(dir)) {
    if (SKIP_DIRS.has(name)) continue;
    const full = join(dir, name);
    if (statSync(full).isDirectory()) { out.push(...sourceFiles(full)); continue; }
    if (SKIP_FILES.has(name)) continue;
    if (/\.(tsx?|mjs)$/.test(name) && !/\.d\.mts$/.test(name)) out.push(full);
  }
  return out;
}

const literal = (node) => node && (ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node));
function walk(node, visit) { visit(node); node.forEachChild((child) => walk(child, visit)); }

/** Dynamic message arguments: the text argument of t(), one/other/context of tn(). */
export function dynamicCalls(dir = SRC) {
  const out = [];
  for (const file of sourceFiles(dir)) {
    const text = readFileSync(file, 'utf8');
    const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    walk(sf, (node) => {
      if (!ts.isCallExpression(node)) return;
      const callee = node.expression;
      if (!ts.isIdentifier(callee) || (callee.text !== 't' && callee.text !== 'tn')) return;
      const args = node.arguments;
      if (!args.length) return;
      const dynamic = args.filter((arg, i) => {
        if (callee.text === 't') return (i === 0 || i === 2) && !literal(arg);
        return (i === 0 || i === 1 || i === 4) && !literal(arg);
      });
      if (!dynamic.length) return;
      const line = sf.getLineAndCharacterOfPosition(node.getStart()).line + 1;
      out.push({ file: relative(SRC, file), line, expression: args[0].getText(sf) });
    });
  }
  return out;
}

const RUNTIME = new Set([
  "STATE_WORDS[state]",
  "vehicles ? entry.vehicles : entry.subjects",
  "albumCount(o.count)",
  "action",
  "af",
  "albumCount(jobs.length)",
  "albumVisionHint(vision, globals)",
  "best.label",
  "blocked",
  "c.consequence ?? ''",
  "c.label",
  "choice.hint ?? group.hint",
  "choiceTitle(id)",
  "choiceTitle(ordered[0])",
  "describe(m)",
  "detail",
  "fact?.cullDetail ?? tx('Rejected')",
  "first[key] ?? first[key.toLowerCase()] ?? second[key] ?? second[key.toLowerCase()] ?? ''",
  "frame.verdict",
  "groupTitle(label, items.length)",
  "heroNote",
  "hint",
  "importActionLabel({ count: photoCount, scanning })",
  "label",
  "lifted",
  "line",
  "line.blur",
  "n",
  "n === 1 ? one : many",
  "needsLabel(summary, r)",
  "needsLabel(summary, row)",
  "note",  "pendingLine(waiting)",
  "policySentence(policy)",
  "profileLabel(currentProfile)",
  "prog.label",
  "progress.label",
  "shot.taken",
  "skipControl.consequence ?? ''",
  "slowNote",
  "starSource(frame)",
  "statusWord(phase, frozen)",
  "step.label",
  "summaryLine(total, p.found)",
  "text",
  "title",
  "verdictText(f.verdict, f.panning) || tx('Frame')",
  "view.reason",
  "waitingLine({ step: p?.stage, done: p?.done, total: p?.total })",
  "what",
  "why",
  "word",
  "words",
  "work.text",
  "worker.stage",
  "workflowHint(workflow, { vehicles: carShoot })",
  "workflowLabel(value)",
]);

const TABLE = new Set([
  "(IDENTIFY_SCOPE_OPTIONS.find((option) => option.id === identifyScope) ?? IDENTIFY_SCOPE_OPTIONS[0]).hint",
  "ADD_DESC[type]",
  "BUILTIN.name",
  "BUILTIN.note",
  "BUILTIN.tag",
  "EMPTY[allowed[0]]",
  "HEALTH_NAMES[m.name] ?? m.name",
  "KIND_TITLES[kind] ?? KIND_TITLES.unknown",
  "LABELS[key]",
  "ONLINE_CHOICE.cost",
  "ONLINE_CHOICE.title",
  "PACK_SECTION.sub",
  "PACK_SECTION.title",
  "PARALLEL_NOTE",
  "PAUSE_HINT",
  "PC_CHOICE.cost",
  "PC_CHOICE.title",
  "PHASE_WORDS[phase] ?? tx('Idle')",
  "PLAIN_LABELS[id] ?? id",
  "PLAIN_LABELS[id] ?? sentence(String(id))",
  "READ_LABELS[key]",
  "RUN_WORDS[String(state ?? '').toLowerCase()] ?? tx('Idle')",
  "SHARING_HINT",
  "STAGE_META[gpuOrder[0]].label",
  "STAGE_META[gpuOrder[1]].label",
  "STAGE_META[k].label",
  "STAGE_NAMES[id] ?? String(id ?? '')",
  "STAGE_WORD_LABEL[finalWord] ?? finalWord",
  "STEP_LABELS[SCAN_STEPS[at]]",
  "STEP_LABELS[s]",
  "STEP_WORDS.find(([re]) => re.test(label))?.[1] ?? workLabel(label)",
  "STRICTNESS[at].hint",
  "STRICTNESS[at].name",
  "THINK_HINT",
  "TITLES[kind]",
  "VERDICT_WORDS[verdict]",
  "WAITING_WORDS[worker.waiting_for] ?? tx('waiting')",
  "action.label",
  "actionItem.hint",
  "actionItem.label",
  "actionLabel(tag)",
  "child.title",
  "choice.title",
  "deciderWord(live.state)",
  "def.keyPlaceholder",
  "def.label",
  "def.note",
  "def.purpose",
  "def.tag",
  "entry.hint",
  "entry.label",
  "facetText(kind, item.value)",
  "field.hint",
  "field.label",
  "g.generalTitle",
  "g.title",
  "h.desc",
  "group.category",
  "h.title",
  "health.label",
  "it.label",
  "item.hint",
  "item.label",
  "item.text",
  "known",
  "label.text",
  "labelName(l)",
  "line.moments[0].toUpperCase() + line.moments.slice(1)",
  "line.title",
  "m.label",
  "m.name",
  "meta.hint",
  "meta.label",
  "moment.label",
  "name",
  "names[stage]",
  "nav.label",
  "node.label",
  "node.offShortcut?.label ?? tx('Open Manage shoot')",
  "node.sub",
  "nodes.find((n) => n.filter === filter)?.label ?? filter",
  "o.hint",
  "o.label",
  "offAction.label",
  "option.hint",
  "option.label",
  "option.name",
  "option.title",
  "override.label",
  "p.hint",
  "p.label",
  "pill.label",
  "preset.label",
  "r.label",
  "resolveNav(navOfSection(section)).label",
  "filtered && frames.length > 0 ? tx('Nothing matches these filters') : rv.loading ? tx('Loading this album…') : scanning ? tx('Waiting for the first frames…') : tx('No photos yet')",
  "roleLabel(b, role, main.byAf)",
  "row.hint",
  "row.label",
  "s.name",
  "section.hint",
  "section.title",
  "segment.label",
  "SERVICE_TYPES[type].name",
  "sensitivity.hint",
  "sentence(String(stage.label))",
  "splitAction.label",
  "splitAction.title",
  "stage?.label ? sentence(String(stage.label)) : NODE_LABELS[id] ?? sentence(String(id))",
  "subject.fields.action",
  "subject.fields.group",
  "subject.fields.link",
  "subject.fields.readData",
  "subject.fields.notRead",
  "subject.fields.removed",
  "subject.fields.removedDone",
  "subject.many",
  "subject.one",
  "subject.title",
  "suggestion.typeLabel",
  "summary.label",
  "tile.label",
  "tile.sub",
  "toneTitle",
  "visionLaneWords(visionOff).title",
  "w.fields.notRead",
  "w.fields.ocrLive",
  "w.one",
  "w.title",
  "WIZARD_SCREENS[index] ?? ''",
  "WIZARD_STEPS[index] ?? ''",
]);

/** Files that must keep at least one tx() marker: the English sources behind TABLE. */
const MARKED = [
  "lib/settings.mjs",
  "lib/types.ts",
  "lib/subjects.mjs",
  "lib/sideFilters.mjs",
  "lib/workflow.mjs",
  "lib/library.mjs",
  "lib/identify.mjs",
  "lib/surface.mjs",
  "lib/ingest.mjs",
  "lib/identifyFlow.mjs",
  "lib/progressWords.mjs",
  "lib/runSnapshot.mjs",
  "lib/scanError.mjs",
  "lib/stageState.mjs",
  "lib/decider.mjs",
  "lib/vision.mjs",
  "lib/wizard.mjs",
  "lib/aiCard.mjs",
  "lib/shot.mjs",
  "lib/composition.mjs",
  "lib/comparePanes.mjs",
  "lib/presetPolicies.mjs",
  "components/ActivityBlock.tsx",
  "components/Facets.tsx",
  "components/DetectionsTable.tsx",
  "components/StrictnessSlider.tsx",
  "components/WorkerPanel.tsx",
  "components/WorkflowSettings.tsx",
  "components/GroupingFields.tsx",
  "components/ReviewSidebar.tsx",
  "components/StackGrid.tsx",
  "components/basics.tsx",
  "components/SettingsFields.tsx",
  "components/ShootTypeSelect.tsx",
  "App.tsx",
  "screens/Review.tsx",
];

test('every dynamic t()/tn() message is a tx() source or an allowlisted runtime value', () => {
  const calls = dynamicCalls();
  const unexpected = calls.filter((call) => !RUNTIME.has(call.expression) && !TABLE.has(call.expression));
  assert.deepEqual(unexpected.map((c) => `${c.file}:${c.line} ${c.expression}`), [],
    'add the source label to tx() and its expression to TABLE, or document it in RUNTIME');
  // No stale allowlist entries: every listed expression is still used somewhere.
  const expressions = new Set(calls.map((call) => call.expression));
  const stale = [...RUNTIME, ...TABLE].filter((expr) => !expressions.has(expr));
  assert.deepEqual(stale, [], 'remove allowlist entries that no longer appear in the source');
});

test('every tx() marker reaches en.json, and the table sources keep their markers', () => {
  const english = JSON.parse(readFileSync(EN, 'utf8'));
  const missing = [];
  for (const file of MARKED) {
    const text = readFileSync(join(SRC, file), 'utf8');
    assert.match(text, /\btx\(/, `${file} lost its tx() markers`);
  }
  for (const file of sourceFiles(SRC)) {
    const text = readFileSync(file, 'utf8');
    const sf = ts.createSourceFile(file, text, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX);
    walk(sf, (node) => {
      if (!ts.isCallExpression(node)) return;
      const callee = node.expression;
      if (!ts.isIdentifier(callee) || callee.text !== 'tx') return;
      const arg = node.arguments[0];
      if (!literal(arg) || typeof arg.text !== 'string' || arg.text === '') return;
      if (!(arg.text in english)) missing.push(`${relative(SRC, file)} ${JSON.stringify(arg.text)}`);
    });
  }
  assert.deepEqual(missing, [], 'run: node scripts/i18n.mjs extract');
});

test('representative dynamic labels are now extracted', () => {
  const english = JSON.parse(readFileSync(EN, 'utf8'));
  for (const key of ['Newest first', 'All statuses', 'Identify + cull', 'Vision off', 'frame|frames', 'eye|eyes', 'Keepers (suggested)']) {
    assert.ok(key in english, `missing ${key}`);
  }
});
