import test from 'node:test';
import assert from 'node:assert/strict';
import { FIELDS } from '../src/lib/settings.mjs';
import { readFileSync } from 'node:fs';
import {
  ADD_DESC, ADD_ORDER, BUILTIN, BUILTIN_ROW_ID, HELPERS, LOCAL_MODEL_FACTS, localModelNeeds, needsLine, vramWords, IN_TOK, ONLINE_CHOICE, OUT_TOK, PC_CHOICE, SERVICE_TYPES, SHARING,
  SIMPLE_CONTROLS, THINK_HINT,
  addService, builtinRowStates, builtinVisionEnabled, cardsFromDraft, checkOutcome, choiceLine, choiceState, costLine,
  decisionCandidates, decisionModels, defaultThinking, downloadProgress, fmtUsd, helperView, isPicked, makeCard,
  isLoopbackHost,
  briefReason, decisionServices, localJudgeEnabled, visionServices, modelLine, momentsStatus, onlineChoice, patchService, pcChoice, photoCost, plainSize, poolCount, providerToType,
  removeService, servingFor, setBuiltinVision, setSharing, sharingValue, summaryText, visionCandidates,
  vramConsequence, vramNeedReason, vramNotice,
} from '../src/lib/aiCard.mjs';

test('the card is exactly seven helpers, with plain names, no model words at rest, and real setting keys', () => {
  assert.equal(HELPERS.length, 7);
  assert.deepEqual(HELPERS.map((h) => h.id), [
    'cars-people', 'sharpness', 'faces', 'plates', 'race-numbers', 'reads-cars', 'moments',
  ]);
  for (const h of HELPERS) {
    assert.ok(h.title && h.desc);
    // No visible row title leaks engine names.
    assert.doesNotMatch(h.title, /YOLO|OCR|VLM|model|provider|quant|endpoint/i);
    assert.ok(Array.isArray(SIMPLE_CONTROLS[h.id]) && SIMPLE_CONTROLS[h.id].length > 0, `${h.id} has real setting keys`);
  }
  assert.deepEqual(HELPERS.filter((h) => h.capability).map((h) => h.capability), ['vision', 'decision']);
});

test('service definitions: six addable services, built-in rows, vision-only Ollama, one local decision model', () => {
  assert.equal(ADD_ORDER.length, 6);
  assert.equal(BUILTIN.models.length, 2);
  assert.equal(SERVICE_TYPES.ollama.decisions, false);
  assert.ok(THINK_HINT.length > 0);
  assert.equal(providerToType('opencode-go'), 'opencode');
  assert.equal(providerToType('in_process'), null); // built-in, not a service card
  assert.deepEqual(BUILTIN.models.map((m) => m.name), ['Conrod Spotter', 'Conrod Decider']);
  assert.ok(decisionModels('opencode').length > 0);
  assert.ok(decisionModels('openrouter').length > 0);
  assert.deepEqual(decisionModels('ollama'), []);
});

test('sharing control: one global value writes both strategy keys together', () => {
  assert.deepEqual(SHARING.map((s) => s.id), ['round_robin', 'least_busy', 'random']);
  assert.deepEqual(SHARING.map((s) => s.name), ['Round robin', 'Least busy', 'Random']);
  assert.deepEqual(setSharing('least_busy'), { vlm_strategy: 'least_busy', moments_strategy: 'least_busy' });
  assert.deepEqual(setSharing('random'), { vlm_strategy: 'random', moments_strategy: 'random' });
  assert.deepEqual(setSharing('bogus'), { vlm_strategy: 'round_robin', moments_strategy: 'round_robin' });
  assert.equal(sharingValue({ vlm_strategy: 'least_busy' }), 'least_busy');
  assert.equal(sharingValue({}), 'round_robin');
  assert.equal(sharingValue({ vlm_strategy: 'bogus' }), 'round_robin');
});

test('cost line: est. $X per photo · $Y per 1,000, free / varies honestly', () => {
  assert.equal(IN_TOK, 900);
  assert.equal(OUT_TOK, 250);
  assert.equal(photoCost('glm-5.3-flash').usd, (900 * 0.15 + 250 * 0.5) / 1e6);
  assert.equal(photoCost('not-a-known-model').varies, true);
  assert.equal(fmtUsd(0.00026, true), '0.0003');
  assert.equal(fmtUsd(0.26, false), '0.26');
  const line = costLine([{ id: 'glm-5.3-flash', local: false }, { id: 'jev-1.13', local: false }]);
  assert.match(line, /^est\. \$/);
  assert.match(line, /per photo · \$/);
  assert.match(line, /per 1,000 photos$/);
  assert.equal(costLine([]), 'Nothing picked yet, so no cost.');
  assert.match(costLine([{ id: 'qwen3-vl:8b', local: true }]), /Free\. Runs on your own computer/);
  assert.match(costLine([{ id: 'openrouter/auto', local: false }]), /^Price varies: the service picks the model for each photo\.$/);
  assert.match(costLine([{ id: 'jev-1.13-free', local: false }]), /^Free tier: \$0 per photo\.$/);
});

test('popup data: the model line lists every serving model behind +N more', () => {
  const list = [
    { id: 'qwen3-vl:8b', ready: true },
    { id: 'glm-5.3-flash', ready: true },
    { id: 'gemini-4-hydrogen', ready: false },
  ];
  const line = modelLine(list);
  assert.equal(line.noModel, false);
  assert.equal(line.head, 'qwen3-vl:8b');
  assert.deepEqual(line.rest, ['glm-5.3-flash', 'gemini-4-hydrogen']);
  assert.deepEqual(line.all, ['qwen3-vl:8b', 'glm-5.3-flash', 'gemini-4-hydrogen']);
  assert.equal(modelLine([]).noModel, true);
});

test('per-card Thinking defaults off, is persisted as reasoning on both service lists', () => {
  assert.equal(defaultThinking(), false);
  for (const type of ADD_ORDER) assert.equal(makeCard(type).reasoning, false, `${type} default`);
  const a = makeCard('opencode'), b = makeCard('gemini');
  a.reasoning = true;
  assert.equal(b.reasoning, false, 'toggling one card does not affect another');
  const added = addService({ vlm_services: [], moments_services: [] }, 'opencode');
  assert.equal(added.vlm_services[0].reasoning, false);
  assert.equal(added.moments_services[0].reasoning, false);
  assert.equal(cardsFromDraft(added)[0].reasoning, false);
  const on = patchService(added, 'opencode', { reasoning: true });
  assert.equal(on.vlm_services[0].reasoning, true);
  assert.equal(on.moments_services[0].reasoning, true);
  assert.equal(cardsFromDraft(on)[0].reasoning, true);
});

test('helper serving: non-AI helpers use bundled models, AI helpers use the pool', () => {
  const ctx = {
    builtinVision: [], builtinDecisions: ['conrod-decider-local'],
    bundled: { 'cars-people': [{ id: 'Vehicle detector (YOLO)', ready: true }, { id: 'Person detector', ready: true }] },
    cards: [{ type: 'opencode', enabled: true, visionSel: 'glm-5.3-flash', decisionSel: 'jev-1.13', apiKey: 'k' }],
  };
  assert.deepEqual(servingFor('cars-people', ctx).map((x) => x.id), ['Vehicle detector (YOLO)', 'Person detector']);
  assert.deepEqual(servingFor('reads-cars', ctx).map((x) => x.id), ['glm-5.3-flash']);
  assert.deepEqual(servingFor('moments', ctx).map((x) => x.id), ['conrod-decider-local', 'jev-1.13']);
});

const BANNED = /not installed|install|model|engine|error|\u2014|!/i;
const rowText = (v) => `${v.word} ${v.action ? v.action.label : ''}`;

test('helper view: off is quiet, ready is green, nothing reads "Not installed"', () => {
  const off = helperView('faces', { on: false, ready: true });
  assert.deepEqual([off.word, off.tone, off.action, off.note], ['Off', 'quiet', null, false]);
  const ready = helperView('faces', { on: true, ready: true });
  assert.deepEqual([ready.word, ready.tone, ready.reason, ready.note], ['Ready', 'ok', 'Runs on this PC.', false]);
  const sharp = helperView('sharpness', { on: true, ready: true, qualityPending: true });
  assert.equal(sharp.word, 'Ready');
  assert.match(sharp.reason, /tie-break check is not out yet/);
});

test('helper view: a missing bundled model is a Download offer with its size, not a warning', () => {
  const missing = helperView('plates', { on: true, ready: false, install: { size: '45 MB' } });
  assert.equal(missing.word, '');
  assert.equal(missing.tone, 'quiet');
  assert.deepEqual(missing.action, { kind: 'download', label: 'Download 45 MB' });
  assert.equal(helperView('plates', { on: true, install: {} }).action.label, 'Download');
  const running = helperView('plates', { on: true, install: { running: true, pct: 42 } });
  assert.deepEqual([running.word, running.action], ['Downloading 42%', null]);
  const failed = helperView('plates', { on: true, install: { failed: 'install_models: connection reset by peer' } });
  assert.deepEqual([failed.word, failed.tone, failed.reason], ['Download failed', 'warn', 'Connection reset by peer']);
  assert.deepEqual(failed.action, { kind: 'retry', label: 'Try again' });
});

test('helper view: reads subjects says where it reads, and offers the one next step', () => {
  const online = [{ service: 'OpenCode', ready: true }];
  assert.equal(helperView('reads-cars', { on: true, pc: { state: 'ready' }, online }).reason, 'Reads subjects on this PC and through OpenCode.');
  assert.equal(helperView('reads-cars', { on: true, pc: { state: 'missing' }, online }).reason, 'Reads subjects through OpenCode.');
  assert.equal(helperView('reads-cars', { on: true, pc: { state: 'ready' } }).reason, 'Reads subjects on this PC.');
  const dl = helperView('reads-cars', { on: true, pc: { state: 'missing', size: '2.6 GB' } });
  assert.deepEqual(dl.action, { kind: 'download', label: 'Download 2.6 GB' });
  const off = helperView('reads-cars', { on: true, pc: { state: 'off' } });
  assert.deepEqual(off.action, { kind: 'use-pc', label: 'Use this PC' });
  const key = helperView('reads-cars', { on: true, pc: { state: 'missing' }, online: [{ service: 'Gemini', ready: false }] });
  assert.deepEqual([key.word, key.action.kind], ['Needs a key', 'key']);
  assert.match(key.reason, /Gemini key/);
  const only = helperView('reads-cars', { on: true, pc: { state: 'unavailable' } });
  assert.deepEqual([only.word, only.action.label], ['Online only', 'Add helper']);
  assert.equal(helperView('reads-cars', { on: true, pc: { state: 'downloading', pct: null } }).word, 'Downloading');
  assert.equal(helperView('reads-cars', { on: true, pc: { state: 'failed', error: '' } }).tone, 'warn');
});

test('helper view: spots moments follows the engine order and never looks broken', () => {
  const ready = [{ service: 'OpenCode', ready: true }];
  assert.equal(helperView('moments', { on: true, pcJudge: true, online: ready }).reason, 'Judged on this PC, with OpenCode as backup.');
  assert.equal(helperView('moments', { on: true, pcJudge: true }).reason, 'Judged on this PC.');
  assert.equal(helperView('moments', { on: true, online: ready }).reason, 'Judged by OpenCode.');
  // No moments helper anywhere: the photo reader stands in (moments_vlm_fallback), green.
  const fallback = helperView('moments', { on: true, carReader: true, unreleased: true });
  assert.deepEqual([fallback.word, fallback.tone, fallback.action], ['Uses photo reader', 'ok', null]);
  assert.match(fallback.reason, /reads vehicles only/);
  assert.match(fallback.reason, /moments helper/);
  assert.match(fallback.reason, /not out yet/);
  const withKey = helperView('moments', { on: true, carReader: true, online: [{ service: 'OpenCode', ready: false }] });
  assert.match(withKey.reason, /Add your OpenCode key/);
  const key = helperView('moments', { on: true, online: [{ service: 'OpenCode', ready: false }] });
  assert.deepEqual([key.word, key.action.label], ['Needs a key', 'Add key']);
  const none = helperView('moments', { on: true, unreleased: false });
  assert.deepEqual([none.word, none.tone, none.action], ['Skipped for now', 'quiet', null]);
  assert.doesNotMatch(none.reason, /not out yet/);
});

test('helper view: row text stays plain (no install, model or engine words, no em dash or !)', () => {
  const cases = [
    ['faces', { on: false }], ['faces', { on: true, ready: true }], ['plates', { on: true, install: { size: '9 MB' } }],
    ['plates', { on: true, install: { running: true } }], ['plates', { on: true, install: { failed: 'x' } }],
    ...['ready', 'off', 'missing', 'unavailable', 'downloading', 'failed'].map((state) => ['reads-cars', { on: true, pc: { state } }]),
    ['reads-cars', { on: true, pc: { state: 'missing' }, online: [{ service: 'OpenCode', ready: false }] }],
    ['moments', { on: true, pcJudge: true }], ['moments', { on: true, carReader: true }], ['moments', { on: true }],
    ['moments', { on: true, online: [{ service: 'OpenCode', ready: false }] }],
  ];
  for (const [id, facts] of cases) {
    const v = helperView(id, facts);
    assert.doesNotMatch(rowText(v), BANNED, `${id} ${JSON.stringify(facts)}`);
    for (const part of [v.word, v.action?.label].filter(Boolean)) assert.ok(part.split(/\s+/).length <= 3, `${id}: "${part}" is 1 to 3 words`);
    assert.doesNotMatch(v.reason, /\u2014|!/);
    assert.ok(v.reason.length > 0);
    assert.ok(v.word || v.action, 'a row always says something');
  }
});

test('helper view: video memory is a per-model warning with the real numbers', () => {
  const GIB = 2 ** 30;
  const vision = helperView('reads-cars', {
    on: true, pc: { state: 'ready' }, vram: { fits: false, bytes: 3.4 * GIB, card: 2 * GIB },
  });
  assert.deepEqual([vision.word, vision.tone, vision.action], ['Needs more memory', 'warn', null]);
  assert.equal(vision.reason, 'Needs 3.4 GB of video memory, has 2.0 GB.');
  assert.equal(vision.note, true, 'the reason is small text on the row, not hover only');
  const decision = helperView('moments', {
    on: true, pcJudge: true, vram: { fits: false, bytes: 4.25 * GIB, card: 2 * GIB },
  });
  assert.deepEqual([decision.word, decision.tone, decision.reason],
    ['Needs more memory', 'warn', 'Needs 4.3 GB of video memory, has 2.0 GB.']);
  // A model that fits keeps today's answer.
  const fits = helperView('reads-cars', {
    on: true, pc: { state: 'ready' }, vram: { fits: true, bytes: 3.4 * GIB, card: 12 * GIB },
  });
  assert.deepEqual([fits.word, fits.tone], ['Ready', 'ok']);
  // No usable card: say that, not "0.0 GB".
  assert.equal(vramNeedReason(3.4 * GIB, 0), 'Needs 3.4 GB of video memory, no usable graphics card.');
});

test('the main AI card warns once, with the consequence, only when a built-in model does not fit', () => {
  assert.equal(vramNotice(null), null);
  assert.equal(vramNotice({ visionFits: true, decisionFits: true }), null);
  const judge = vramNotice({ visionFits: true, decisionFits: false });
  assert.equal(judge.text, 'Conrod may not be able to judge moments here, so it will use an online helper if one is set up.');
  const reader = vramNotice({ visionFits: false, decisionFits: true });
  assert.equal(reader.text, 'Conrod may not read photos here, so it can use an online helper or the CPU (slower).');
  const both = vramNotice({ visionFits: false, decisionFits: false });
  assert.equal(both.text, vramConsequence({ visionFits: false, decisionFits: false }));
  assert.match(both.text, /online helper/);
  assert.doesNotMatch(both.text, /\u2014|!/);
});

test('helper facts: online services, the local seat and brief reasons', () => {
  const settings = {
    moments_services: [
      { provider: 'in_process', model: 'in_process', enabled: true },
      { provider: 'opencode', model: 'jev-1.13', api_key: '', enabled: true },
    ],
  };
  assert.equal(localJudgeEnabled(settings), true);
  assert.equal(localJudgeEnabled({ moments_services: [{ provider: 'in_process', enabled: false }] }), false);
  // The built-in Decider on, no moments list: the local seat is the default.
  assert.equal(localJudgeEnabled({ use_decider: true }), true);
  assert.equal(localJudgeEnabled({ use_decider: true, moments_services: [] }), true);
  assert.equal(localJudgeEnabled({ use_decider: false }), false);
  // A chosen cloud list is not joined by the local Decider.
  assert.equal(localJudgeEnabled({ use_decider: true, moments_services: [{ provider: 'opencode', enabled: true }] }), false);
  assert.deepEqual(decisionServices(settings), [{ service: 'OpenCode', ready: false }]);
  assert.deepEqual(visionServices([
    { type: 'opencode', enabled: true, visionSel: 'glm-5.3-flash', apiKey: 'k' },
    { type: 'gemini', enabled: false, visionSel: 'gemini-4-hydrogen', apiKey: 'k' },
    { type: 'openai', enabled: true, visionSel: 'none', apiKey: 'k' },
  ]), [{ service: 'OpenCode', ready: true }]);
  assert.equal(briefReason(''), 'The download stopped. Try again.');
  assert.equal(briefReason('Not enough disk space for the model: it needs 5.8 GB free, but only 66 MB is left. Free some space and try again.'),
    'Not enough disk space for the model: it needs 5.8 GB free...');
  const failed = helperView('reads-cars', { on: true, pc: { state: 'failed', error: 'x: Disk full. Free some space.' } });
  assert.deepEqual([failed.reason, failed.hover], ['Disk full.', 'x: Disk full. Free some space.']);
  assert.ok(briefReason('a'.repeat(100)).endsWith('...'));
  assert.ok(briefReason('a'.repeat(100)).length <= 60);
  assert.ok(briefReason('word '.repeat(30)).length <= 63);
});

test('wiring: add / patch / remove service rows, one card per service', () => {
  const added = addService({ vlm_services: [], moments_services: [] }, 'opencode');
  const cards = cardsFromDraft(added);
  assert.equal(cards.length, 1);
  assert.equal(cards[0].type, 'opencode');
  assert.equal(cards[0].visionSel, 'glm-5.3-flash');
  assert.equal(cards[0].decisionSel, 'jev-1.13');
  const patched = patchService(added, 'opencode', { apiKey: 'secret', enabled: false, visionSel: 'glm-4.6v' });
  const pc = cardsFromDraft(patched)[0];
  assert.equal(pc.apiKey, 'secret');
  assert.equal(pc.enabled, false);
  assert.equal(pc.visionSel, 'glm-4.6v');
  assert.equal(cardsFromDraft(removeService(patched, 'opencode')).length, 0);
});

test('Ollama = one card per host; OpenRouter decisions render through decision_models', () => {
  const o1 = addService({ vlm_services: [], moments_services: [] }, 'ollama', { id: 'ollama-1', url: 'http://h1:11434' });
  const o2 = addService(o1, 'ollama', { id: 'ollama-2', url: 'http://h2:11434' });
  assert.equal(cardsFromDraft(o2).length, 2);
  // decision_models enumeration (same shape) feeds the same path as OpenCode.
  const dc = decisionCandidates('openrouter', [{ id: 'qwen/qwen2.5-vl-72b-instruct' }],
    [{ id: 'typesafe/jev-router', sees_photos: true }, { id: 'openrouter/auto', sees_photos: true }]);
  assert.equal(dc.freeText, false);
  assert.deepEqual(dc.models.map((m) => m.id), ['typesafe/jev-router', 'openrouter/auto']);
  assert.equal(decisionCandidates('openrouter', [], []).freeText, true, 'honest free-text when nothing matches');
  assert.equal(decisionCandidates('opencode', [], [{ id: 'jev-1.13' }]).models[0].id, 'jev-1.13');
  assert.equal(visionCandidates('openrouter', [{ id: 'typesafe/jev-router' }, { id: 'qwen/qwen2.5-vl-72b-instruct' }]).length, 1);
});

/* ── moments status: one source of truth for "who is doing the work" ────── */

const jevSettings = () => ({
  vlm_services: [{ provider: 'opencode', model: 'glm-5.3-flash', host: '', api_key: 'oc-key', enabled: true }],
  moments_services: [{ provider: 'opencode', model: 'jev-1.13', host: '', api_key: 'oc-key', enabled: true }],
  use_decider: false,
});

test('moments status: a cloud service active shows that service and model, not "not installed"', () => {
  // The local model is NOT installed, yet a cloud service is judging moments.
  const ms = momentsStatus(jevSettings(), false);
  assert.equal(ms.path, 'cloud');
  assert.equal(ms.service, 'OpenCode');
  assert.equal(ms.model, 'jev-1.13');
  assert.equal(ms.label, 'jev-1.13 via OpenCode');
  assert.equal(ms.status, 'Ready');
  assert.equal(ms.ready, true);
  assert.doesNotMatch(`${ms.label} ${ms.status}`, /not installed|not downloaded|off/i);
  // The picked decision model is read from the OpenCode service, not the local in-process seat.
  assert.doesNotMatch(ms.label, /in_process/i);
});

test('moments status: local-only shows the local install state', () => {
  const local = {
    use_decider: true,
    moments_services: [{ provider: 'in_process', model: 'in_process', host: '', api_key: '', enabled: true }],
    vlm_services: [],
  };
  const missing = momentsStatus(local, false);
  assert.equal(missing.path, 'local');
  assert.equal(missing.label, 'On this PC');
  assert.equal(missing.status, 'Not downloaded');
  assert.equal(missing.ready, false);
  const installed = momentsStatus(local, true);
  assert.equal(installed.path, 'local');
  assert.equal(installed.status, 'Ready');
  assert.equal(installed.ready, true);
  assert.equal(installed.model, 'conrod-decider-local');
});

test('moments status: a cloud service with no key is named but not ready', () => {
  const settings = {
    moments_services: [{ provider: 'opencode', model: 'jev-1.13', host: '', api_key: '', enabled: true }],
    vlm_services: [],
  };
  const ms = momentsStatus(settings, false);
  assert.equal(ms.path, 'cloud');
  assert.equal(ms.label, 'jev-1.13 via OpenCode');
  assert.equal(ms.status, 'Needs a key');
  assert.equal(ms.ready, false);
});

test('moments status: every serving cloud service is named, first is the head', () => {
  const settings = {
    moments_services: [
      { provider: 'opencode', model: 'jev-1.13', host: '', api_key: 'k', enabled: true },
      { provider: 'gemini', model: 'gemini-4-hydrogen', host: '', api_key: 'k', enabled: true },
    ],
    vlm_services: [],
  };
  const ms = momentsStatus(settings);
  assert.equal(ms.label, 'jev-1.13 via OpenCode');
  assert.deepEqual(ms.others, ['gemini-4-hydrogen via Gemini']);
});

test('pool + summary strip follow enabled services and routing', () => {
  const ctx = {
    builtinVision: [], builtinDecisions: ['conrod-decider-local'], routing: 'round_robin',
    cards: [{ enabled: true, visionSel: 'glm-5.3-flash', decisionSel: 'none' }],
  };
  assert.deepEqual(poolCount(ctx), { n: 2, svc: 2 });
  assert.match(summaryText(ctx).text, /2 models ready across 2 services, shared round robin/);
  assert.equal(poolCount({ ...ctx, cards: [], builtinDecisions: [] }).n, 0);
  assert.match(summaryText({ ...ctx, cards: [], builtinVision: [], builtinDecisions: [] }).text, /No models in the pool/);
});

/* ── Test button: it must surface the engine's real failure reason ───────── */
test('a real check failure is surfaced; only a clean reply is ready', () => {
  // openrouter_check / openCodeCheck: a bad key resolves with { ok:false, error }.
  const badKey = checkOutcome({ ok: false, error: 'OpenRouter rejected the key (401).' });
  assert.equal(badKey.ready, false);
  assert.match(badKey.reason, /401/);
  // ollama_models: an offline host resolves with { online:false, error }.
  const offline = checkOutcome({ ok: false, online: false, error: 'Could not connect to Ollama: connection refused' });
  assert.equal(offline.ready, false);
  assert.match(offline.reason, /connection refused/);
  // A rejected promise carries the same plain reason (provider_models).
  const thrown = checkOutcome(undefined, new Error('network unreachable'));
  assert.equal(thrown.ready, false);
  assert.match(thrown.reason, /network unreachable/);
  const listed = checkOutcome({ models: [], error: 'the key was rejected' });
  assert.equal(listed.ready, false);
  // Clean replies from every check command are ready, with no reason.
  for (const good of [
    { ok: true, label: 'Conrod dev key' },
    { ok: true, online: true, models: [{ name: 'qwen3-vl:8b' }] },
    { models: [{ id: 'glm-5.3-flash' }] },
  ]) {
    assert.equal(checkOutcome(good).ready, true);
    assert.equal(checkOutcome(good).reason, '');
  }
});

/* ── built-in rows read the real manifest + use_decider ─────────────────── */
test('built-in rows: downloaded is disk truth, on follows the setting, matched by row id', () => {
  const missing = builtinRowStates([
    { id: 'detector', name: 'Detector', file: 'yolo26m-960.onnx', ready: true, downloaded: true },
    { id: 'builtin-vision', name: 'Vision model (built-in)', file: 'Qwen3VL-8B-Instruct-Q4_K_M.gguf', ready: false, downloaded: false },
    { id: 'decider', name: 'Decision model', file: 'conrod-decider-2b-v4-q8_0.gguf', ready: false, downloaded: false, optional: true },
  ], false);
  assert.deepEqual(missing['conrod-spotter-2b'], { downloaded: false, on: false, available: true });
  assert.deepEqual(missing['conrod-decider-local'], { downloaded: false, on: false, available: true });

  // The decider IS on disk but switched off: ready=false, downloaded=true.
  // The row must show its switch (off), never a "not downloaded" Download.
  const installedOff = builtinRowStates([
    { id: 'builtin-vision', name: 'Vision model (built-in)', ready: true, downloaded: true },
    { id: 'decider', name: 'Decision model', ready: false, downloaded: true, optional: true },
  ], false);
  assert.deepEqual(installedOff['conrod-decider-local'], { downloaded: true, on: false, available: true });
  assert.deepEqual(installedOff['conrod-spotter-2b'], { downloaded: true, on: true, available: true });

  // Installed AND active: the switch is on.
  const installedOn = builtinRowStates([
    { id: 'builtin-vision', ready: true, downloaded: true },
    { id: 'decider', ready: true, downloaded: true, optional: true },
  ], true);
  assert.deepEqual(installedOn['conrod-decider-local'], { downloaded: true, on: true, available: true });
  assert.equal(builtinRowStates([], false)['conrod-spotter-2b'].downloaded, false);
});

test('a cloud "Vision model" health row is never the built-in vision model', () => {
  // The exact lie from the field: health's service row (file:'vlm', ready:true
  // because vision is disabled) made qwen3-vl:8b read as installed.
  const rows = [
    { id: 'vlm-opencode', name: 'Vision model', file: 'vlm', ready: true, detail: 'Disabled in settings' },
    { id: 'vlm-local', name: 'Ollama (localhost)', file: 'vlm', ready: true },
    { name: 'Vision model', file: 'vlm', ready: true },
  ];
  assert.equal(builtinRowStates(rows, false)['conrod-spotter-2b'].downloaded, false);
  assert.equal(builtinRowStates(rows, false)['conrod-decider-local'].downloaded, false);
  // With the real local row present, only IT decides the state.
  const withLocal = [...rows, { id: 'builtin-vision', ready: false, downloaded: false }];
  assert.equal(builtinRowStates(withLocal, false)['conrod-spotter-2b'].downloaded, false);
});

test('legacy rows without ids still match locally, and unavailable is honest', () => {
  const legacy = builtinRowStates([
    { name: 'Decision model', file: 'conrod-decider-2b-v4-q8_0.gguf', ready: true },
  ], true);
  assert.equal(legacy['conrod-decider-local'].downloaded, true);
  // No pinned source: the row says not available, with no Download to offer.
  const na = builtinRowStates([
    { id: 'builtin-vision', ready: false, downloaded: false, available: false },
  ], false);
  assert.deepEqual(na['conrod-spotter-2b'], { downloaded: false, on: false, available: false });
});

/* ── "None — skip" is excluded from cost and pool counts ────────────────── */
test('"None" is never billed or counted in the pool or cost', () => {
  assert.equal(isPicked('none'), false);
  assert.equal(isPicked(''), false);
  assert.equal(isPicked('glm-5.3-flash'), true);
  // A stray "none" in picked is not a model (it used to be billed as "varies").
  assert.equal(costLine([{ id: 'none', local: false }]), 'Nothing picked yet, so no cost.');
  assert.equal(costLine([{ id: '', local: false }]), 'Nothing picked yet, so no cost.');
  assert.equal(
    costLine([{ id: 'none', local: false }, { id: 'glm-5.3-flash', local: false }]),
    costLine([{ id: 'glm-5.3-flash', local: false }]),
  );
  const base = { builtinVision: [], builtinDecisions: [], routing: 'round_robin',
    cards: [{ enabled: true, visionSel: 'none', decisionSel: 'none' }] };
  assert.deepEqual(poolCount(base), { n: 0, svc: 0 }, 'a card with both None joins nothing');
  assert.deepEqual(poolCount({ ...base, cards: [{ enabled: true, visionSel: 'glm-5.3-flash', decisionSel: 'none' }] }),
    { n: 1, svc: 1 }, 'None is excluded while the picked model is counted');
  assert.deepEqual(poolCount({ ...base, builtinVision: ['none'] }), { n: 0, svc: 0 });
});

/* ── a download completes only when the model appears in the manifest ────── */
test('a download completes only when the row flips to downloaded (verified on disk)', () => {
  // The card polls models_status. While the files are not verified on disk,
  // the built-in row must stay in its running/Download state.
  const before = [
    { id: 'builtin-vision', ready: false, downloaded: false },
    { id: 'decider', ready: false, downloaded: false },
  ];
  assert.equal(builtinRowStates(before, false)['conrod-spotter-2b'].downloaded, false);
  assert.equal(builtinRowStates(before, false)['conrod-decider-local'].downloaded, false);
  // A serving "ready" without downloaded (a cloud row) still never completes it.
  assert.equal(builtinRowStates([{ id: 'vlm-x', name: 'Vision model', file: 'vlm', ready: true }], false)['conrod-spotter-2b'].downloaded, false);
  // Once the installer verifies the hashes and the row flips, only then does
  // the row show its switch (the real completion condition).
  const after = [
    { id: 'builtin-vision', ready: true, downloaded: true },
    { id: 'decider', ready: false, downloaded: true },
  ];
  assert.equal(builtinRowStates(after, true)['conrod-spotter-2b'].downloaded, true);
  assert.equal(builtinRowStates(after, true)['conrod-decider-local'].downloaded, true);
});

/* ── download progress is real bytes, indeterminate only when unknown ────── */
test('downloadProgress surfaces real totals and never invents a percent', () => {
  const p = downloadProgress(1_610_612_736, 6_186_814_624);
  assert.equal(p.known, true);
  assert.equal(p.pct, 26);
  assert.match(p.label, /1\.50 GB of 5\.76 GB · 26%/);
  assert.deepEqual(downloadProgress(0, 0), { known: false, pct: null, label: 'Downloading…' });
  assert.equal(downloadProgress(50, 0).known, false);
  assert.equal(downloadProgress(6_186_814_624, 6_186_814_624).pct, 100);
  // Over-read (resume accounting) clamps, never exceeds 100.
  assert.equal(downloadProgress(7e9, 6_186_814_624).pct, 100);
});

test('built-in vision toggle writes provider:builtin to vlm_services without creating an external card', () => {
  const base = { vlm_services: [{ id: 'vlm-1', provider: 'ollama', model: 'qwen3-vl:8b', host: 'http://127.0.0.1:11434', enabled: false }] };
  assert.equal(builtinVisionEnabled(base), false);

  const onList = setBuiltinVision(base, true);
  assert.equal(onList.length, 2);
  assert.equal(onList[1].provider, 'builtin');
  assert.equal(onList[1].enabled, true);
  assert.equal(builtinVisionEnabled({ vlm_services: onList }), true);
  // External cards list excludes provider:'builtin' (it lives on the Built-in card).
  assert.equal(cardsFromDraft({ vlm_services: onList }).length, 1);

  const offList = setBuiltinVision({ vlm_services: onList }, false);
  assert.equal(builtinVisionEnabled({ vlm_services: offList }), false);

  const rows = [{ id: 'builtin-vision', ready: true, downloaded: true }];
  assert.equal(builtinRowStates(rows, false, false)['conrod-spotter-2b'].on, false);
  assert.equal(builtinRowStates(rows, false, true)['conrod-spotter-2b'].on, true);
});

/* ── the plain default view: two choices, photographer words, no model ids ── */
test('the two plain choices are named in photographer words', () => {
  assert.equal(PC_CHOICE.title, 'On this PC');
  assert.equal(ONLINE_CHOICE.title, 'Other helper');
  assert.match(PC_CHOICE.cost, /Free/);
  assert.match(PC_CHOICE.cost, /Nothing leaves your computer/);
  assert.match(ONLINE_CHOICE.cost, /Paid per photo/);
  for (const text of [PC_CHOICE.cost, ONLINE_CHOICE.cost]) {
    assert.doesNotMatch(text, /model|provider|quant|VRAM|pipeline|inference|tokens/i);
  }
});

test('which choice is active: pc / online / both / none, with one plain line', () => {
  assert.equal(choiceState({ pc: true, online: false }), 'pc');
  assert.equal(choiceState({ pc: false, online: true }), 'online');
  assert.equal(choiceState({ pc: true, online: true }), 'both');
  assert.equal(choiceState({}), 'none');
  assert.deepEqual(['pc', 'online', 'both', 'none'].map(choiceLine), [
    'Photos are read on this PC.',
    'Photos are read by your online helper.',
    'Photos are read on this PC and by your online helper.',
    'Nothing is set up yet. Pick one of the two below.',
  ]);
  for (const state of ['pc', 'online', 'both', 'none']) {
    assert.doesNotMatch(choiceLine(state), /model|provider|quant|round robin/i);
  }
  // Installed but switched off is not "nothing is set up".
  assert.equal(choiceLine('none', { pcInstalled: true }), 'The helper on this PC is downloaded but switched off.');
  assert.equal(choiceLine('none', { pcInstalled: false }), 'Nothing is set up yet. Pick one of the two below.');
  // The summary names the actual source, and never calls a loopback service online.
  assert.equal(choiceLine('online', { helpers: [{ name: 'Local Ollama', local: true }] }), 'Photos are read by Local Ollama on this PC.');
  assert.equal(choiceLine('online', { helpers: [{ name: 'OpenCode', local: false }] }), 'Photos are read by OpenCode.');
  assert.equal(choiceLine('both', { helpers: [{ name: 'Local Ollama', local: true }] }), 'Photos are read on this PC and by Local Ollama.');
});

test('plain download size rounds the way the card says it', () => {
  assert.equal(plainSize(2_653_821_304), '2.6 GB');
  assert.equal(plainSize(5_866_161_155), '5.8 GB');
  assert.equal(plainSize(430_000_000), '430 MB');
  assert.equal(plainSize(0), '0 MB');
});

test('the On this PC card shows one plain state and one action', () => {
  // Nothing installed: the size and a Download.
  assert.deepEqual(pcChoice({ size: '2.6 GB' }), {
    state: 'missing', status: 'Not downloaded', detail: 'About 2.6 GB download', action: 'download',
  });
  // Running: no second Download, real size, no invented percent here.
  assert.equal(pcChoice({ running: true, size: '2.6 GB' }).state, 'busy');
  assert.equal(pcChoice({ running: true, size: '2.6 GB' }).action, 'none');
  // Real byte progress replaces the size line while it runs.
  assert.equal(pcChoice({ running: true, progress: '1.50 GB of 2.47 GB · 61%' }).detail, '1.50 GB of 2.47 GB · 61%');
  // The size stays visible next to the running percentage.
  assert.equal(pcChoice({ running: true, size: '2.6 GB', progress: '12% downloaded' }).detail, 'About 2.6 GB · 12% downloaded');
  // Installed: the switch, and it says when it is switched off.
  assert.equal(pcChoice({ downloaded: true, on: true }).status, 'Ready on this PC');
  assert.equal(pcChoice({ downloaded: true, on: false }).status, 'Downloaded, switched off');
  assert.equal(pcChoice({ downloaded: true, on: true }).action, 'switch');
  // The old local decision model is not offered by the default view.
  assert.equal(pcChoice({ available: false }).action, 'none');
  assert.equal(pcChoice({ available: false }).status, 'Not out yet');
  // A failed install keeps the engine's plain reason and offers Retry.
  const failed = pcChoice({ failed: 'Not enough disk space.' });
  assert.equal(failed.action, 'retry');
  assert.equal(failed.detail, 'Not enough disk space.');
  for (const view of [pcChoice({ size: '2.6 GB' }), pcChoice({ downloaded: true }), pcChoice({ available: false })]) {
    assert.doesNotMatch(`${view.status} ${view.detail}`, /model|gguf|VRAM|provider/i);
  }
});

test('the Online helper card lists services by name with the existing cost line', () => {
  const one = onlineChoice([{ key: 'opencode', type: 'opencode', enabled: true, apiKey: 'k', visionSel: 'glm-5.3-flash', decisionSel: 'jev-1.13' }]);
  assert.equal(one.active, true);
  assert.equal(one.services.length, 1);
  assert.equal(one.services[0].name, 'OpenCode');
  assert.match(one.services[0].cost, /per 1,000 photos/);
  assert.equal(one.services[0].needsKey, false);
  assert.doesNotMatch(`${one.services[0].name} ${one.services[0].cost}`, /glm|jev|model id/);

  // No key: named, but not in use, and the card can say it needs one.
  const noKey = onlineChoice([{ key: 'gemini', type: 'gemini', enabled: true, apiKey: '', visionSel: 'gemini-4-hydrogen', decisionSel: 'none' }]);
  assert.equal(noKey.active, false);
  assert.equal(noKey.services[0].needsKey, true);

  // A switched-off card never counts as in use.
  const off = onlineChoice([{ key: 'opencode', type: 'opencode', enabled: false, apiKey: 'k', visionSel: 'glm-5.3-flash', decisionSel: 'none' }]);
  assert.equal(off.active, false);

  // An Ollama host needs a host, not a key.
  const host = onlineChoice([{ key: 'ollama-1', type: 'ollama', enabled: true, host: 'http://h:11434', visionSel: 'qwen3-vl:8b', decisionSel: 'none' }]);
  assert.equal(host.active, true);
  assert.match(host.services[0].cost, /Free/);
  assert.equal(host.services[0].local, false, 'a host elsewhere is not this PC');
  const local = onlineChoice([{ key: 'ollama-1', type: 'ollama', enabled: true, host: 'http://localhost:11434', visionSel: 'qwen3-vl:8b', decisionSel: 'none' }]);
  assert.equal(local.services[0].local, true);
  assert.equal(isLoopbackHost('http://127.0.0.1:11434'), true);
  assert.equal(isLoopbackHost('http://192.168.1.5:11434'), false);

  // Nothing set up: no rows, no active helper, and no invented cost.
  assert.deepEqual(onlineChoice([]), { services: [], active: false });
});

test('the built-in card never names the old teacher model, and offers no precision choice', () => {
  const seen = [];
  const walk = (v) => {
    if (typeof v === 'string') seen.push(v);
    else if (v && typeof v === 'object') Object.values(v).forEach(walk);
  };
  walk(BUILTIN);
  walk(BUILTIN_ROW_ID);
  walk(ADD_DESC);
  walk(HELPERS);
  walk(SERVICE_TYPES);
  walk(Object.values(FIELDS).map((f) => [f.label, f.hint]));
  assert.ok(seen.length > 10);
  for (const text of seen) assert.doesNotMatch(text, /pplx|perplexity|teacher|int8|int4|8-bit|4-bit|Fast \(2B\)/i, text);
  const decider = BUILTIN.models.find((m) => m.role === 'decisions');
  assert.equal(decider.name, 'Conrod Decider');
  assert.equal(decider.dl, null, 'the size comes from the engine row or LOCAL_MODEL_FACTS, never a hand-typed string');
  assert.ok(LOCAL_MODEL_FACTS['conrod-decider-local'].download > 2.9e9);
});

test('both local models say their size the same plain way: one download, one video-memory figure', () => {
  assert.equal(needsLine('conrod-spotter-2b'), 'About 2.7 GB download · needs about 3.5 GB of video memory');
  assert.equal(needsLine('conrod-decider-local'), 'About 3.0 GB download · needs about 4.3 GB of video memory');
  // Once installed the download half goes; the memory half stays.
  assert.equal(needsLine('conrod-spotter-2b', null, { installed: true }), 'Needs about 3.5 GB of video memory');
  assert.equal(needsLine('conrod-decider-local', null, { installed: true }), 'Needs about 4.3 GB of video memory');
  // The engine's own figures win over the built-in ones.
  const GIB = 2 ** 30;
  assert.equal(needsLine('conrod-decider-local', { total_bytes: 1_500_000_000, vramBytes: 5.01 * GIB }),
    'About 1.5 GB download · needs about 5.1 GB of video memory');
  assert.deepEqual(localModelNeeds('conrod-decider-local', { total_bytes: 0, vramBytes: 0 }), LOCAL_MODEL_FACTS['conrod-decider-local']);
  // Rounded up to one decimal, never down; an exact figure stays exact.
  assert.equal(vramWords(4.25 * GIB), '4.3 GB');
  assert.equal(vramWords(3.5 * GIB), '3.5 GB');
  assert.equal(vramWords(3.4 * GIB), '3.4 GB');
  for (const line of [needsLine('conrod-spotter-2b'), needsLine('conrod-decider-local'), needsLine('conrod-decider-local', null, { installed: true })]) {
    assert.doesNotMatch(line, /q8|quant|int8|int4|gguf|vram|bit/i, line);
  }
});

test('the plain card and the memory warning carry the same figures', () => {
  const missing = pcChoice({ size: '2.7 GB', vram: vramWords(LOCAL_MODEL_FACTS['conrod-spotter-2b'].vram) });
  assert.equal(missing.detail, 'About 2.7 GB download · needs about 3.5 GB of video memory');
  assert.equal(pcChoice({ downloaded: true, on: true, vram: '3.5 GB' }).detail, 'needs about 3.5 GB of video memory');
  assert.equal(pcChoice({ size: '2.7 GB' }).detail, 'About 2.7 GB download', 'no figure, no claim');
  const GIB = 2 ** 30;
  const both = vramNotice({ visionFits: false, decisionFits: false, cardBytes: 2 * GIB });
  assert.equal(both.detail,
    'The photo helper needs about 3.5 GB of video memory; this PC has 2.0 GB. The moment judge needs about 4.3 GB of video memory; this PC has 2.0 GB.');
  assert.equal(vramNotice({ visionFits: true, decisionFits: false, cardBytes: 0 }).detail,
    'The moment judge needs about 4.3 GB of video memory; this PC has no usable graphics card.');
});

test('the wizard and the settings card show both models through the same wording helper', () => {
  const read = (p) => readFileSync(new URL(p, import.meta.url), 'utf8');
  const wizard = read('../src/components/SetupWizard.tsx');
  const card = read('../src/screens/AiSettingsCard.tsx');
  for (const [name, source] of [['wizard', wizard], ['settings card', card]]) {
    assert.match(source, /needsLine\(/, name);
    assert.match(source, /localModelNeeds\(/, name);
    assert.doesNotMatch(source, /\bQ8|quant|int8|int4|\b3\.4 GB/i, `${name} has no jargon or hard-coded size`);
  }
  assert.match(wizard, /needsLine\('conrod-spotter-2b'/);
  assert.match(wizard, /needsLine\('conrod-decider-local'/);
  assert.match(wizard, /installDecider\(\)/, 'the wizard can download the decider too');
  assert.match(card, /needsLine\(m\.id/, 'the Advanced rows for both models');
});
