import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react';
import { engine, mocked } from '../lib/api';
import {
  ADD_DESC, ADD_ORDER, BUILTIN, BUILTIN_ROW_ID, DECISION_HELPER,
  HELPERS, ONLINE_CHOICE, PC_CHOICE, SERVICE_TYPES, SHARING, SHARING_HINT, SIMPLE_CONTROLS, THINK_HINT,
  addService, builtinRowStates, builtinVisionEnabled, cardsFromDraft, checkOutcome, choiceLine, choiceState,
  costLine, decisionCandidates, decisionFlag, decisionMeta, decisionServices, downloadProgress, helperView, isPicked, localJudgeEnabled, modelLine,
  localModelNeeds, momentsStatus, needsLine, onlineChoice, patchService, pcChoice, plainSize, poolCount, removeService, servingFor,
  setBuiltinVision, setSharing, sharingValue, summaryText, visionCandidates, visionServices, vramNotice, vramWords,
  PACK_AUTO, PACK_SECTION, activePackId, downloadAllIds, downloadAllLabel, downloadAllParts, packReadNames, packActions, packNeedsLine, packReads, packsBusy, packState, readerOptions, readerPacks,
  type AiHelper, type HelperFacts, type BuiltinModel, type Opt, type ReaderPackRow, type ServiceCard,
} from '../lib/aiCard.mjs';
import type { IdentifyVram, ModelInfo, ModelsStatus, SettingValue, Settings as SettingsMap, Toaster } from '../lib/types';
import { sizeWords } from '../lib/decider.mjs';
import { placeAnchoredMenu } from '../lib/anchoredMenu.mjs';
import { IdentifyConcurrency } from '../components/IdentifyConcurrency';
import { ModelUpdates } from '../components/ModelUpdates';
import { ModelSizeChoice } from '../components/ModelSizeChoice';
import { largestNeed, recommendForCard, setSize, simpleSizeOptions, sizeChoice, sizeDownloadBytes, sizeDownloadIds, sizeName, sizeOption, sizeToInstall } from '../lib/modelSize.mjs';
import { updatedLine } from '../lib/modelUpdates.mjs';
import { Icon } from '../components/basics';
import '../styles/aiSettings.css';
import { t, tn } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';

type Props = {
  draft: SettingsMap;
  saved: SettingsMap;
  models: ModelInfo[];
  identifyVram?: IdentifyVram | null;
  onChange: (key: string, value: SettingValue) => void;
  toast: Toaster;
  onModelsChanged?: () => void;
};

type CardModels = {
  vision: Opt[]; decision: Opt[]; decisionFreeText: boolean;
  liveOllama: { name: string; vision: boolean }[];
};

const hostShort = (url: string) => (url || '').replace(/^https?:\/\//, '').replace(/\/$/, '') || t('new host');

function Switch({ on, onChange, ariaLabel, mini }: { on: boolean; onChange: (v: boolean) => void; ariaLabel?: string; mini?: boolean }) {
  return (
    <button
      type="button"
      className={`switch${mini ? ' mini' : ''}${on ? ' on' : ''}`}
      aria-label={ariaLabel}
      aria-pressed={on}
      onClick={() => onChange(!on)}
    />
  );
}

/** The Photo helpers card. The default view offers two plain choices: the
 *  built-in models on this PC, or an online helper with its cost. Model
 *  dropdowns, the work-sharing mode, the per-service Thinking switch and every
 *  service card live behind the Advanced disclosure. */
export function AiSettingsCard({ draft, models, identifyVram, onChange, toast, onModelsChanged }: Props) {
  // Dev-mock shortcuts so a screenshot state opens straight from a URL.
  const dev = () => (import.meta.env.DEV && mocked ? new URLSearchParams(location.search) : new URLSearchParams());

  const cards = useMemo<ServiceCard[]>(() => cardsFromDraft(draft), [draft]);
  const routing = sharingValue(draft);

  const [modelLists, setModelLists] = useState<Record<string, CardModels>>({});
  // The plain view is the default; the technical rows live behind Advanced.
  // The dev states that open a row inside Advanced open it too.
  const [advanced, setAdvanced] = useState(() => {
    const p = dev();
    return p.get('aiadd') === '1' || Boolean(p.get('aipopup')) || p.get('aitest') === '1' || p.has('size');
  });
  const [addMenuOpen, setAddMenuOpen] = useState(() => dev().get('aiadd') === '1');
  const [openPopup, setOpenPopup] = useState<string | null>(() => dev().get('aipopup') || null);
  const [testing, setTesting] = useState<Record<string, 'testing' | 'ok' | 'fail'>>({});
  const [testErrors, setTestErrors] = useState<Record<string, string>>({});
  const [tested, setTested] = useState<Record<string, boolean>>({});
  const [refreshNonce, setRefreshNonce] = useState(0);
  // Which built-in model is installing right now (null = none): a real running
  // state that ends only when the manifest shows the model appeared.
  const [downloading, setDownloading] = useState<string | null>(null);
  // Live disk-truth rows from `models_status` (never the health list, which
  // carries cloud service rows). Null until the first re-check lands; the
  // Bootstrap `models` prop is only the fallback before then.
  const [liveRows, setLiveRows] = useState<ModelInfo[] | null>(null);
  const [installInfo, setInstallInfo] = useState<ModelsStatus['install']>(null);
  const [dlError, setDlError] = useState<Record<string, string>>({});
  // Reader packs: every entry in the engine's table, the waiting queue, and the
  // one pack command we just sent (before its tracker entry lands).
  const [packRows, setPackRows] = useState<ModelInfo[]>([]);
  const [packQueue, setPackQueue] = useState<string[]>([]);
  const [packDl, setPackDl] = useState<string | null>(null);
  const [packError, setPackError] = useState<Record<string, string>>({});
  const [confirmDel, setConfirmDel] = useState<string | null>(null);
  // A bundled helper's missing files, fetched from its row (one install at a time).
  const [helperDl, setHelperDl] = useState<string | null>(null);
  const [helperDlError, setHelperDlError] = useState<Record<string, string>>({});
  // Model updates: the engine's last check, and the update we just asked for.
  const [updates, setUpdates] = useState<ModelsStatus['updates'] | null>(null);
  const [updatePending, setUpdatePending] = useState<string | null>(null);
  // Model sizes: the engine's facts, and the size download we just asked for.
  const [sizes, setSizes] = useState<ModelsStatus['sizes'] | null>(null);
  const [sizeDl, setSizeDl] = useState<string | null>(null);
  const updatingRef = useRef<string | null>(null);
  const pollRef = useRef<number | null>(null);
  const sawInstallRef = useRef(false);
  const startedAtRef = useRef(0);
  // One ref for every pending timer so unmount never leaves one behind.
  const timeoutsRef = useRef<Set<number>>(new Set());
  const aliveRef = useRef(true);

  // Built-in rows read the engine's model manifest + the real use_decider /
  // built-in vision service settings directly, with no local overrides.
  const rowSource = liveRows ?? models;
  const builtinVisionOn = builtinVisionEnabled(draft);
  const builtinRows = useMemo(
    () => builtinRowStates(rowSource, Boolean(draft.use_decider), builtinVisionOn),
    [rowSource, draft.use_decider, builtinVisionOn],
  );

  // Anchors for the two viewport-clamped menus (see placeAnchoredMenu).
  const addAnchorRef = useRef<HTMLSpanElement | null>(null);
  const addMenuRef = useRef<HTMLDivElement | null>(null);
  const helperPopRef = useRef<HTMLSpanElement | null>(null);

  /* Re-place every open anchored menu when one opens, on window resize, and on
     any scroll (the Settings pane scrolls in its own container, so capture). */
  useLayoutEffect(() => {
    if (!openPopup && !addMenuOpen) return;
    const helperAnchor = openPopup
      ? document.querySelector<HTMLElement>(`.ai-settings .helper[data-h="${openPopup}"] .hm-more-wrap`)
      : null;
    const place = () => {
      if (openPopup && helperAnchor && helperPopRef.current) placeAnchoredMenu(helperAnchor, helperPopRef.current, 'left');
      if (addMenuOpen && addAnchorRef.current && addMenuRef.current) placeAnchoredMenu(addAnchorRef.current, addMenuRef.current, 'center');
    };
    place();
    window.addEventListener('resize', place);
    document.addEventListener('scroll', place, true);
    return () => {
      window.removeEventListener('resize', place);
      document.removeEventListener('scroll', place, true);
    };
  }, [openPopup, addMenuOpen]);

  /* Non-AI helpers run on Conrod's own bundled models, read from the app's
     live model rows. No cloud provider is involved, and a missing row is
     never assumed ready. */
  const bundled = useMemo(() => {
    const find = (needle: string) => rowSource.find((m) => m.name.toLowerCase().includes(needle));
    const mk = (needle: string, fallback: string) => {
      const m = find(needle);
      return { id: m ? (m.file || m.name) : fallback, ready: m ? Boolean(m.downloaded ?? m.ready) : false };
    };
    const quality = rowSource.find((m) => m.id === 'quality');
    return {
      'cars-people': [mk('detector', 'Vehicle detector (YOLO)'), mk('person', 'Person detector')],
      sharpness: [{ id: 'Edge sharpness', ready: true }, {
        // Edge sharpness is Conrod's own measure, not a downloadable model:
        // it is always here. The quality tie-break IS a model (opt-in).
        id: quality && quality.available === false ? 'Quality tie-break (not available yet)' : 'Quality tie-break',
        ready: quality ? Boolean(quality.downloaded ?? quality.ready) : false,
      }],
      faces: [mk('face', 'Face + eye model')],
      plates: [mk('plate', 'Plate reader (OCR)'), { id: 'Plate spell-check', ready: true }],
      'race-numbers': [mk('text', 'Text reader (OCR)'), mk('plate', 'Number OCR')],
    } as Record<string, { id: string; ready: boolean }[]>;
  }, [rowSource]);

  const ctx = useMemo(() => {
    const v = builtinRows['conrod-spotter-2b'];
    const builtinVision = v && v.on && v.downloaded ? ['conrod-spotter-2b'] : [];
    const d = builtinRows['conrod-decider-local'];
    const builtinDecisions = d && d.on && d.downloaded ? ['conrod-decider-local'] : [];
    const cardsCtx = cards.map((c) => ({
      type: c.type, enabled: c.enabled, visionSel: c.visionSel, decisionSel: c.decisionSel,
      apiKey: c.apiKey, tested: Boolean(tested[c.key]),
      liveModels: (modelLists[c.key] || {}).liveOllama || [],
    }));
    return { builtinVision, builtinDecisions, cards: cardsCtx, bundled, routing };
  }, [cards, builtinRows, tested, modelLists, bundled, routing]);

  const pool = poolCount(ctx);
  const summary = summaryText(ctx);
  // One source of truth for "who is judging moments". `draft` is the live settings
  // wire; `localInstalled` is the built-in local decider's own install state.
  const momentSt = momentsStatus(draft, Boolean(builtinRows['conrod-decider-local']?.downloaded));

  /* Fill each card's Vision/Decisions dropdowns from the engine's live model
     lists. Unknown/failed lists fall back to the known capable models; an
     OpenRouter decisions list with no decision-capable id becomes free text. */
  const listKey = refreshNonce + '::' + cards.map((c) => `${c.key}|${c.type}|${c.apiKey ? 1 : 0}`).join(';');
  useEffect(() => {
    let cancelled = false;
    const tasks = cards.map(async (c): Promise<[string, CardModels]> => {
      const def = SERVICE_TYPES[c.type];
      const key = def.kind === 'key' ? c.apiKey : c.host;
      if (c.type === 'ollama') {
        try {
          const res = await engine.ollamaModels(c.host);
          const live = res.models || [];
          return [c.key, { vision: visionCandidates('ollama', live), decision: [], decisionFreeText: false, liveOllama: live }];
        } catch {
          return [c.key, { vision: [], decision: [], decisionFreeText: false, liveOllama: [] }];
        }
      }
      let live: Opt[] = [];
      try { const res = await engine.providerModels(c.type, '', key); live = res.models || []; } catch { /* no list */ }
      // TODO(engine, backend-owned): OpenRouter decision enumeration is a
      // decision_models command (same { id/model, sees_photos, note? } shape as
      // OpenCode's); both render through this same path. Until it lands,
      // decisionCandidates falls back to the live model list / free text.
      let decisionLive: Opt[] = [];
      let engineFreeText = false;
      if (def.decisions && (c.type === 'opencode' || c.type === 'openrouter')) {
        try {
          const res = await engine.decisionModels(c.type, '', key, '');
          // Keep what the engine said about each model (sees photos, unverified) and its free-text answer.
          decisionLive = (res.models || []).map((m) => ({ id: m.id || m.name, name: m.name || m.id, image: m.image, unverified: m.unverified }));
          engineFreeText = Boolean(res.freeText);
        } catch { /* enumeration command not landed yet -> fallback below */ }
      }
      const dc = decisionCandidates(c.type, live, decisionLive, { freeText: engineFreeText });
      return [c.key, { vision: visionCandidates(c.type, live), decision: dc.models, decisionFreeText: dc.freeText, liveOllama: [] }];
    });
    Promise.all(tasks).then((entries) => { if (!cancelled) setModelLists(Object.fromEntries(entries)); });
    return () => { cancelled = true; };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [listKey]);

  /* Esc and outside clicks close the one open helper popup and the add menu. */
  useEffect(() => {
    const onDown = (e: MouseEvent) => {
      if (!(e.target instanceof Element)) return;
      if (!e.target.closest('.hm-more-wrap') && !e.target.closest('.hm-pop')) setOpenPopup(null);
      if (!e.target.closest('.add-tile') && !e.target.closest('.add-menu')) setAddMenuOpen(false);
    };
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { setOpenPopup(null); setAddMenuOpen(false); }
    };
    document.addEventListener('mousedown', onDown);
    document.addEventListener('keydown', onKey);
    return () => { document.removeEventListener('mousedown', onDown); document.removeEventListener('keydown', onKey); };
  }, []);

  const stopPolling = () => {
    if (pollRef.current != null) { window.clearInterval(pollRef.current); pollRef.current = null; }
  };
  /* Clear every pending test/install timer and the install poll on unmount. */
  useEffect(() => {
    aliveRef.current = true;
    return () => {
      aliveRef.current = false;
      stopPolling();
      for (const t of timeoutsRef.current) window.clearTimeout(t);
      timeoutsRef.current.clear();
    };
  }, []);

  /* Truth on open: re-read every local model row from disk the moment the
     card mounts, instead of trusting the Bootstrap snapshot (which can be
     stale, and whose health refresh carries cloud rows). */
  const refreshLive = async () => {
    try {
      const res = await engine.modelsStatus();
      if (!aliveRef.current) return;
      setLiveRows(res.rows || []);
      setInstallInfo(res.install ?? null);
      setPackRows((res.catalogue ?? res.packs ?? []) as ModelInfo[]);
      setPackQueue(res.queue ?? []);
      setUpdates(res.updates ?? null);
      setSizes(res.sizes ?? null);
      if (res.install && res.install.id) sawInstallRef.current = true;
      // An install already in flight (started here, or before the card opened)
      // keeps its live progress polling; a finished or failed one stops it.
      // A waiting queue keeps polling too, so a queued pack starts on its own.
      const queued = (res.queue ?? []).length > 0;
      // A running update check keeps polling until its answer lands.
      if ((res.install && !res.install.error) || queued || res.updates?.checking) {
        if (pollRef.current == null) pollRef.current = window.setInterval(() => { void refreshLive(); }, 1000);
      } else if (downloading == null) {
        stopPolling();
      }
    } catch { /* the engine will answer on the next poll */ }
  };
  useEffect(() => {
    void refreshLive();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /* A Download is finished only when the real manifest shows the model's files
     on disk (the engine flips `downloaded` only after hash verification). A
     failure is the engine's own plain reason, never a timer pretending success. */
  useEffect(() => {
    if (!downloading) return;
    const engineId = BUILTIN_ROW_ID[downloading];
    const st = builtinRowStates(liveRows ?? models, Boolean(draft.use_decider))[downloading];
    if (st?.downloaded) {
      stopPolling();
      setDownloading(null);
      setDlError((s) => { const n = { ...s }; delete n[downloading]; return n; });
      toast(t("The helper is ready on this PC."), { tone: 'ok' });
      onModelsChanged?.();
      return;
    }
    const fail = (reason: string) => {
      stopPolling();
      setDownloading(null);
      setDlError((s) => ({ ...s, [downloading]: reason }));
      toast(t('Download failed: {reason}', { reason }), { tone: 'error' });
    };
    if (installInfo && installInfo.id === engineId && installInfo.error) {
      fail(String(installInfo.error));
      return;
    }
    // The install ended (tracker cleared) without the model appearing: it was
    // stopped or died. Only conclude this once we actually saw it running.
    if (!installInfo && sawInstallRef.current) {
      fail(t('The download stopped before it could be checked. Check the free disk space, then try again.'));
      return;
    }
    if (!installInfo && !sawInstallRef.current && Date.now() - startedAtRef.current > 15000) {
      fail(t('The download did not start. The activity list says why.'));
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [liveRows, installInfo, downloading, draft.use_decider]);

  /* A failed install the engine still remembers shows on its row when the card
     opens: the plain reason and a Retry, not a silent Download button. */
  useEffect(() => {
    if (!installInfo?.error || downloading) return;
    const entry = Object.entries(BUILTIN_ROW_ID).find(([, eid]) => eid === installInfo.id);
    if (!entry) return;
    const [cardId] = entry;
    const reason = String(installInfo.error);
    setDlError((s) => (s[cardId] === reason ? s : { ...s, [cardId]: reason }));
  }, [installInfo, downloading]);

  /* A reader-pack download ends on disk truth, or with the engine's own reason. */
  useEffect(() => {
    if (!packDl) return;
    const row = packRows.find((p) => p.id === packDl);
    if (row?.downloaded) {
      setPackDl(null);
      setPackError((s) => { const n = { ...s }; delete n[packDl]; return n; });
      toast(t('{name} is ready on this PC.', { name: row.name }), { tone: 'ok' });
      onModelsChanged?.();
      return;
    }
    if (installInfo?.error && installInfo.id === packDl) {
      const reason = String(installInfo.error);
      setPackDl(null);
      setPackError((s) => ({ ...s, [packDl]: reason }));
      toast(t('Download failed: {reason}', { reason }), { tone: 'error' });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [packRows, installInfo, packDl]);

  /* ---------- reader packs: real engine commands ---------- */
  const downloadPack = (row: ReaderPackRow) => {
    const rowId = row.id;
    if (!rowId || packsBusy({ install: installInfo, queue: packQueue }) || packDl) return;
    if (row.published === false || row.available === false || row.downloaded) return;
    setPackDl(rowId);
    setPackError((s) => { const n = { ...s }; delete n[rowId]; return n; });
    setConfirmDel(null);
    void Promise.resolve(engine.installModels([rowId])).then(
      () => {
        if (!aliveRef.current) return;
        stopPolling();
        pollRef.current = window.setInterval(() => { void refreshLive(); }, 1000);
        void refreshLive();
      },
      (err) => {
        if (!aliveRef.current) return;
        stopPolling();
        setPackDl(null);
        const { reason } = checkOutcome(null, err);
        setPackError((s) => ({ ...s, [rowId]: reason }));
        toast(t('Download failed: {reason}', { reason }), { tone: 'error' });
      },
    );
  };
  const downloadAllPacks = () => {
    const ids = downloadAllIds(packRows);
    const all = downloadAllParts(packRows);
    if (!ids.length || packsBusy({ install: installInfo, queue: packQueue }) || packDl) return;
    setConfirmDel(null);
    void Promise.resolve(engine.installModels(ids)).then(
      () => {
        if (!aliveRef.current) return;
        stopPolling();
        pollRef.current = window.setInterval(() => { void refreshLive(); }, 1000);
        void refreshLive();
      },
      (err) => {
        if (!aliveRef.current) return;
        toast(t('Download failed: {reason}', { reason: checkOutcome(null, err).reason }), { tone: 'error' });
      },
    );
  };
  const usePack = (row: ReaderPackRow) => {
    if (!row.pack) return;
    onChange('vlm_pack', row.pack);
    if (!row.downloaded) downloadPack(row);
  };
  const removePack = (row: ReaderPackRow) => {
    if (!row.pack) return;
    setConfirmDel(null);
    void Promise.resolve(engine.removePack(row.pack)).then(
      () => {
        if (!aliveRef.current) return;
        toast(t('{name} reader removed.', { name: row.name }), { tone: 'ok' });
        void refreshLive();
        onModelsChanged?.();
      },
      (err) => {
        if (!aliveRef.current) return;
        toast(checkOutcome(null, err).reason, { tone: 'error' });
      },
    );
  };

  /* A size download ends on disk truth, or with the engine's own reason. */
  useEffect(() => {
    if (!sizeDl || !sizes) return;
    const [, modelId, size] = sizeDl.split(':');
    const model = modelId === 'spotter' ? sizes.spotter : modelId === 'decider' ? sizes.decider : null;
    const option = sizeOption(model, size);
    if (option?.installed) {
      setSizeDl(null);
      toast(t('{name} is ready on this PC.', { name: sizeName(size) }), { tone: 'ok' });
      onModelsChanged?.();
      return;
    }
    if (installInfo?.error && installInfo.id === sizeDl) {
      setSizeDl(null);
      toast(t('Download failed: {reason}', { reason: String(installInfo.error) }), { tone: 'error' });
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [sizes, installInfo, sizeDl]);

  /* ---------- model sizes: choose, download one, remove the other ---------- */
  const chooseSize = (size: string) => onChange('model_size', setSize(size).model_size);
  const downloadSize = (modelId: 'spotter' | 'decider', size: string) => {
    const model = sizes?.[modelId];
    const ids = sizeDownloadIds(modelId, sizeOption(model, size));
    if (!ids.length || sizeDl || (installInfo && !installInfo.error)) return;
    // The size just downloaded is the one to use.
    chooseSize(size);
    setSizeDl(ids[0]);
    void Promise.resolve(engine.installModels(ids)).then(
      () => {
        if (!aliveRef.current) return;
        stopPolling();
        pollRef.current = window.setInterval(() => { void refreshLive(); }, 1000);
        void refreshLive();
      },
      (err) => {
        if (!aliveRef.current) return;
        setSizeDl(null);
        toast(t('Download failed: {reason}', { reason: checkOutcome(null, err).reason }), { tone: 'error' });
      },
    );
  };
  const removeSize = (modelId: 'spotter' | 'decider', size: string) => {
    void Promise.resolve(engine.removeModelSize(modelId, size)).then(
      () => {
        if (!aliveRef.current) return;
        toast(t('{name} removed from this PC.', { name: sizeName(size) }), { tone: 'ok' });
        void refreshLive();
        onModelsChanged?.();
      },
      (err) => {
        if (!aliveRef.current) return;
        toast(checkOutcome(null, err).reason, { tone: 'error' });
      },
    );
  };
  const sizeBlock = (modelId: 'spotter' | 'decider') => (
    <ModelSizeChoice
      modelId={modelId}
      model={sizes?.[modelId]}
      choice={sizeChoice(draft)}
      freeBytes={sizes?.freeBytes}
      install={installInfo}
      queue={packQueue}
      modelOn={modelId === 'spotter' ? true : Boolean(draft.use_decider)}
      onChoose={chooseSize}
      onDownload={(size) => downloadSize(modelId, size)}
      onRemove={(size) => removeSize(modelId, size)}
    />
  );

  /* ---------- model updates: check now, install one ---------- */
  const startPolling = () => {
    stopPolling();
    pollRef.current = window.setInterval(() => { void refreshLive(); }, 1000);
    void refreshLive();
  };
  const checkUpdates = () => {
    setUpdates((u) => (u ? { ...u, checking: true } : u));
    void Promise.resolve(engine.checkModelUpdates()).then(
      () => { if (aliveRef.current) startPolling(); },
      (err) => {
        if (!aliveRef.current) return;
        // A failed check must not leave the card stuck on "Checking…".
        setUpdates((u) => (u ? { ...u, checking: false } : u));
        toast(checkOutcome(null, err).reason, { tone: 'error' });
      },
    );
  };
  const installUpdate = (id: string) => {
    if (updatePending || (installInfo && !installInfo.error)) return;
    setUpdatePending(id);
    updatingRef.current = id;
    void Promise.resolve(engine.installModelUpdate(id)).then(
      () => { if (aliveRef.current) startPolling(); },
      (err) => {
        if (!aliveRef.current) return;
        setUpdatePending(null);
        updatingRef.current = null;
        // A scan or a read in progress: the engine says why, in plain words.
        toast(checkOutcome(null, err).reason, { tone: 'error' });
      },
    );
  };
  /* The update we asked for ends when the tracker shows it (running), when
     the engine drops it from the list (done), or with the engine's reason. */
  useEffect(() => {
    const id = updatingRef.current;
    if (!id) return;
    const model = id.split(':')[0];
    const row = `update:${model}`;
    if (installInfo?.id === row) {
      if (updatePending) setUpdatePending(null);
      if (installInfo.error) {
        updatingRef.current = null;
        toast(t('Update failed: {reason}', { reason: String(installInfo.error) }), { tone: 'error' });
      }
      return;
    }
    const listed = (updates?.updates ?? []).some((u) => u.id === id);
    if (!listed && !installInfo && updates?.updated?.model === model) {
      updatingRef.current = null;
      setUpdatePending(null);
      const line = updatedLine(updates.updated);
      if (line) toast(line, { tone: 'ok' });
      onModelsChanged?.();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [installInfo, updates, updatePending]);
  const updatesBlock = (compact = false) => {
    const spotter = builtinRows['conrod-spotter-2b'];
    const decider = builtinRows['conrod-decider-local'];
    const anyInstalled = Boolean(spotter?.downloaded || decider?.downloaded || (updates?.updates ?? []).length);
    if (!updates || !anyInstalled) return null;
    return (
      <ModelUpdates
        snapshot={updates}
        install={installInfo}
        enabled={draft.check_model_updates !== false}
        onToggle={(on) => onChange('check_model_updates', on)}
        onCheck={checkUpdates}
        onInstall={installUpdate}
        pending={updatePending}
        compact={compact}
      />
    );
  };

  /* ---------- settings write-through ---------- */
  const applyPatch = (p: { vlm_services: unknown[]; moments_services: unknown[] }) => {
    onChange('vlm_services', p.vlm_services as unknown as SettingValue);
    onChange('moments_services', p.moments_services as unknown as SettingValue);
  };
  const patchCard = (key: string, patch: Record<string, unknown>) => applyPatch(patchService(draft, key, patch));
  const removeCard = (key: string) => applyPatch(removeService(draft, key));
  const chooseSharing = (value: string) => {
    const p = setSharing(value);
    onChange('vlm_strategy', p.vlm_strategy);
    onChange('moments_strategy', p.moments_strategy);
  };
  const doAdd = (type: string) => {
    const firstOllama = !cards.some((c) => c.type === 'ollama');
    const url = type === 'ollama' ? (firstOllama ? 'http://localhost:11434' : '') : undefined;
    applyPatch(addService(draft, type, { hostIndex: cards.filter((c) => c.type === 'ollama').length + 1, url }));
    setAddMenuOpen(false);
  };

  /* ---------- Test buttons: the REAL engine check commands ---------- */
  const testLabel = (key: string) => testing[key] === 'testing' ? t('Testing…')
    : testing[key] === 'ok' ? t('Ready')
      : testing[key] === 'fail' ? t('Try again') : t('Test');
  const finishTest = (key: string, res: unknown, err?: unknown) => {
    if (!aliveRef.current) return;
    const outcome = checkOutcome(res, err);
    setTesting((t) => ({ ...t, [key]: outcome.ready ? 'ok' : 'fail' }));
    if (outcome.ready) {
      setTestErrors((s) => { const n = { ...s }; delete n[key]; return n; });
      setTested((s) => ({ ...s, [key]: true }));
      setRefreshNonce((n) => n + 1);
    } else {
      // A bad key / offline host is never "tested": name the engine's plain reason.
      setTested((s) => { const n = { ...s }; delete n[key]; return n; });
      setTestErrors((s) => ({ ...s, [key]: outcome.reason }));
      toast(t('Not connected: {reason}', { reason: outcome.reason }), { tone: 'error' });
    }
    const timer = window.setTimeout(() => {
      timeoutsRef.current.delete(timer);
      if (aliveRef.current) setTesting((prev) => { const n = { ...prev }; delete n[key]; return n; });
    }, 3200);
    timeoutsRef.current.add(timer);
  };
  const test = (key: string, promise: Promise<unknown>) => {
    if (testing[key] === 'testing') return;
    setTesting((t) => ({ ...t, [key]: 'testing' }));
    setTestErrors((s) => { const n = { ...s }; delete n[key]; return n; });
    void Promise.resolve(promise).then(
      (res) => finishTest(key, res),
      (err) => finishTest(key, undefined, err),
    );
  };
  const testCard = (c: ServiceCard) => {
    const promise: Promise<unknown> = c.type === 'ollama' ? engine.ollamaModels(c.host)
      : c.type === 'openrouter' ? engine.openRouterCheck(c.apiKey)
        : c.type === 'opencode' ? engine.openCodeCheck(c.apiKey)
          : engine.providerModels(c.type, '', c.apiKey);
    test(c.key, promise);
  };
  // Dev QA only: `&aitest=1` runs each card's real check once on open, so a
  // failing-key state can be screenshotted without an interactive click.
  const autoTested = useRef(false);
  useEffect(() => {
    if (autoTested.current || !dev().get('aitest') || !cards.length) return;
    autoTested.current = true;
    for (const c of cards) testCard(c);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [cards]);

  /* ---------- built-in model rows: download -> real install commands ---------- */
  const downloadBuiltin = (id: string) => {
    const row = BUILTIN.models.find((m) => m.id === id);
    if (!row || builtinRows[id]?.downloaded || downloading) return;
    if (installInfo && !installInfo.error) return; // one install at a time on the card
    if (builtinRows[id]?.available === false) return; // nothing pinned to fetch
    setDownloading(id);
    setDlError((s) => { const n = { ...s }; delete n[id]; return n; });
    setInstallInfo(null);
    sawInstallRef.current = false;
    startedAtRef.current = Date.now();
    // Exactly the clicked model's assets (vision), or the decider's own
    // installer (weights + projector + runtime, VRAM-gated).
    const engineRow = rowSource.find((m) => m.id === BUILTIN_ROW_ID[id]);
    const assets = row.assets ?? engineRow?.assets ?? [];
    // The size choice decides which Spotter file set this Download fetches.
    const spotter = row.role === 'vision' && sizes
      ? sizeOption(sizes.spotter, sizeToInstall(sizeChoice(draft), sizes.spotter, sizes.freeBytes) ?? 'small')
      : null;
    const sized = spotter ? sizeDownloadIds('spotter', spotter) : [];
    if (spotter && !sized.length) return;
    const cmd = row.role === 'decisions'
      ? engine.installDecider()
      : engine.installModels(sized.length ? sized : assets.length ? [...assets] : []);
    void Promise.resolve(cmd).then(
      () => {
        if (!aliveRef.current) return;
        // Poll the live models status until the row's files are verified on
        // disk, or the engine reports a plain failure. No timer pretends an
        // install finished, and a multi-GB download is never cut off by a
        // short try-count.
        stopPolling();
        pollRef.current = window.setInterval(() => { void refreshLive(); }, 1000);
        void refreshLive();
      },
      (err) => {
        stopPolling();
        if (aliveRef.current) {
          setDownloading(null);
          const { reason } = checkOutcome(null, err);
          setDlError((s) => ({ ...s, [id]: reason }));
          toast(t('Download failed: {reason}', { reason }), { tone: 'error' });
        }
      },
    );
  };
  // Dev QA only: `&aidownload=1` starts one real built-in install on open, so
  // the running -> installed transition can be screenshotted.
  const autoDownloaded = useRef(false);
  useEffect(() => {
    if (autoDownloaded.current || !dev().get('aidownload')) return;
    autoDownloaded.current = true;
    const first = BUILTIN.models.find((m) => !builtinRows[m.id]?.downloaded);
    if (first) downloadBuiltin(first.id);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /* ---------- render helpers ---------- */
  const pickOptions = (card: ServiceCard, role: 'vision' | 'decisions') => {
    const def = SERVICE_TYPES[card.type];
    if (role === 'decisions' && !def.decisions) return null;
    const ml = modelLists[card.key] || { vision: [], decision: [], decisionFreeText: false, liveOllama: [] };
    if (role === 'vision') {
      const options = ml.vision || [];
      return { options, freeText: false, disabled: options.length === 0, placeholder: card.type === 'ollama' ? t('Test the host to list its models') : t('None offered') };
    }
    const options = ml.decision || [];
    return { options, freeText: ml.decisionFreeText || options.length === 0, disabled: false };
  };

  const pickRow = (card: ServiceCard, role: 'vision' | 'decisions', label: string) => {
    const o = pickOptions(card, role);
    if (!o) return null;
    const sel = role === 'vision' ? card.visionSel : card.decisionSel;
    const setSel = (v: string) => patchCard(card.key, role === 'vision' ? { visionSel: v } : { decisionSel: v });
    let control;
    if (o.freeText) {
      control = <input className="free-text" type="text" placeholder={t("Type the model id")} aria-label={t('{role} model', { role: label })}
        value={sel === 'none' ? '' : sel} onChange={(e) => setSel(e.target.value.trim() ? e.target.value : 'none')} />;
    } else if (o.disabled) {
      control = <select disabled aria-label={t('{role} model', { role: label })}><option>{o.placeholder}</option></select>;
    } else {
      control = (
        <select aria-label={t('{role} model', { role: label })} value={isPicked(sel) ? sel : 'none'} onChange={(e) => setSel(e.target.value)}>
          <option value="none">{t("None")}</option>
          {/* A saved model the list does not carry stays visible and in use, never shown as None. */}
          {isPicked(sel) && !o.options.some((x) => x.id === sel) && <option value={sel}>{t('{model} (not in the list)', { model: sel })}</option>}
          {o.options.map((x) => <option key={x.id} value={x.id}>{x.id}{role === 'decisions' ? decisionFlag(x) : ''}</option>)}
        </select>
      );
    }
    const cur = isPicked(sel) ? sel : null;
    return (
      <div className="pick">
        <div className="pick-line"><label>{label}</label>{control}</div>
        {role === 'decisions' && cur ? <div className="pick-meta">{decisionMeta(o.options.find((x) => x.id === cur))}</div> : null}
      </div>
    );
  };

  const builtinRow = (m: BuiltinModel) => {
    const st = builtinRows[m.id] || { on: false, downloaded: false, available: true };
    // The size choice covers both models: the Decider's chosen size can be on
    // disk while the engine's model row still says it is not downloaded.
    const sizeModel = m.role === 'vision' ? sizes?.spotter : sizes?.decider;
    const sizeTarget = sizeModel
      ? (sizeChoice(draft) === 'auto'
        ? recommendForCard(sizes?.freeBytes, [sizes?.spotter, sizes?.decider])
        : sizeChoice(draft))
      : null;
    const sized = sizeModel && sizeTarget ? sizeOption(sizeModel, sizeTarget) : null;
    const onDisk = m.role === 'decisions' ? Boolean(st.downloaded || sized?.installed) : Boolean(st.downloaded);
    // "In use" only when the switch is on AND the chosen size is installed.
    const inUse = m.role === 'decisions'
      ? Boolean(st.on && (!sizeModel || sized?.installed))
      : Boolean(st.on && st.downloaded);
    const missing = !onDisk;
    // The plain card's warning already says the photo helper does not fit; its own Download must not invite it.
    const noRoom = m.role === 'vision' && identifyVram?.visionFits === false;
    const engineId = BUILTIN_ROW_ID[m.id];
    // Running is the engine's own install state for this row (or a command we
    // just sent whose tracker entry has not landed yet), never a local guess.
    const running = downloading === m.id || Boolean(installInfo && installInfo.id === engineId && !installInfo.error);
    const anyRunning = downloading !== null || Boolean(installInfo && !installInfo.error);
    const failed = !running && missing && dlError[m.id];
    const prog = running && installInfo && installInfo.id === engineId
      ? downloadProgress(installInfo.done, installInfo.total)
      : null;
    const engineRow = rowSource.find((r) => r.id === BUILTIN_ROW_ID[m.id]);
    const needs = localModelNeeds(m.id, engineRow);
    const size = m.dl ?? (needs.download > 0 ? sizeWords(needs.download) : null);
    const meta = st.available === false ? t('not out yet')
      : running ? (prog ? t(prog.label) : t('Downloading…'))
        : m.role === 'decisions'
          ? (inUse ? t('on this PC')
            : onDisk ? t('Downloaded, switched off')
              : (size ? t('{size} · not downloaded', { size }) : t('not downloaded')))
          : missing ? (size ? t('{size} · not downloaded', { size }) : t('not downloaded'))
            : m.role === 'vision' ? t('on this PC · built-in')
              : t('on this PC');
    let ctl;
    if (st.available === false) {
      // No pinned source exists: never offer a Download that cannot work.
      ctl = <span className="mo-na">{t("Not out yet")}</span>;
    } else if (running) {
      ctl = <button className="btn small primary mo-dl running" disabled>
        <span className="mo-spin" aria-hidden="true" />{t("Downloading…")}</button>;
    } else if (missing) {
      ctl = <button className={`btn small primary mo-dl${failed ? ' retry' : ''}`} disabled={anyRunning || noRoom} title={noRoom ? t('This model needs more video memory than this PC has.') : undefined} onClick={() => downloadBuiltin(m.id)}>
        {noRoom ? t("Not enough video memory") : failed ? t("Try again") : t("Download")}
      </button>;
    } else if (m.role === 'vision') {
      ctl = <Switch mini on={st.on} ariaLabel={m.id} onChange={(v) => onChange('vlm_services', setBuiltinVision(draft, v) as unknown as SettingValue)} />;
    } else {
      ctl = <Switch mini on={st.on} ariaLabel={m.id} onChange={(v) => onChange('use_decider', v)} />;
    }
    return (
      <div className={`mo${st.on && st.downloaded ? '' : ' off'}`} key={m.id}>
        <div className="mo-line">{ctl}<div className="mo-name"><span className="mono">{t(m.name)}</span><span className="mo-meta">{meta}</span></div></div>
        {running && prog?.known && (
          <div className="mo-progress" role="progressbar" aria-valuenow={prog.pct ?? 0} aria-valuemin={0} aria-valuemax={100} aria-label={t('Downloading {model}', { model: m.id })}>
            <span style={{ width: `${prog.pct}%` }} />
          </div>
        )}
        {st.available !== false && <p className="mo-needs">{needsLine(m.id, engineRow, { installed: !missing })}</p>}
        {failed && <p className="mo-fail" role="status">{engineText(dlError[m.id])}</p>}
        {st.available !== false && sizeBlock(m.role === 'vision' ? 'spotter' : 'decider')}
      </div>
    );
  };

  /* ---------- reader packs: one plain list, shared by the plain card and Advanced ---------- */
  /** The reader row's state in the reader's own language. */
  const packWord = (view: { state: string; pct: number | null }) => {
    switch (view.state) {
      case 'unavailable': return t("Not out yet");
      case 'failed': return t("Download failed");
      case 'downloading': return view.pct == null ? t("Downloading") : t('Downloading {pct}%', { pct: view.pct });
      case 'queued': return t("Queued");
      case 'in-use': return t("In use");
      case 'installed': return t("Ready");
      default: return t("Not downloaded");
    }
  };

  const readerPacksBlock = (compact = false) => {
    const rows = readerPacks(packRows);
    if (!rows.length) return null;
    const selectId = `reader-pack-select-${compact ? 'advanced' : 'plain'}`;
    const options = readerOptions(packRows);
    const word = String(draft.vlm_pack ?? PACK_AUTO).trim() || PACK_AUTO;
    const selected = options.some((o) => o.id === word) ? word : PACK_AUTO;
    const active = activePackId(draft, packRows);
    const busy = packDl !== null || packsBusy({ install: installInfo, queue: packQueue });
    const ids = downloadAllIds(packRows);
    const all = downloadAllParts(packRows);
    return (
      <div className={`rp${compact ? ' compact' : ''}`}>
        <div className="rp-head"><h3>{t(PACK_SECTION.title)}</h3></div>
        {!compact && <p className="rp-sub">{t(PACK_SECTION.sub)}</p>}
        <div className="rp-select">
          <label htmlFor={selectId}>{t("Reader")}</label>
          <select id={selectId} value={selected} onChange={(e) => onChange('vlm_pack', e.target.value)}>
            {options.map((o) => <option key={o.id} value={o.id}>{o.name}</option>)}
          </select>
        </div>
        <p className="rp-hint">{t("Applies to every album. An album's shoot type still decides unless you pick one here.")}</p>
        <div className="rp-bulk">
          <button type="button" className="btn small primary" disabled={!ids.length || busy} onClick={downloadAllPacks}>
            {all.size ? t('Download all ({size})', { size: all.size }) : t("Download all")}
          </button>
          <span className="rp-licence">{t("Each under its own licence.")}</span>
        </div>
        <div className="rp-list">
          {rows.map((row) => {
            const key = row.id || row.pack || row.name;
            const view = packState(row, { install: installInfo, queue: packQueue, activeId: active });
            const act = packActions(row, view, { busy });
            const known = row.published !== false && row.available !== false;
            const failed = view.state === 'failed' ? (packError[key] || view.detail) : null;
            return (
              <div className={`rp-row ${view.state}`} key={key}>
                <div className="rp-main">
                  <div className="rp-title">
                    <span className="rp-name">{row.name}</span>
                    <span className={`rp-state ${view.state}`}>{packWord(view)}</span>
                  </div>
                  {packReadNames(row).length > 0 && (
                    <p className="rp-reads">{t('Reads {names}.', { names: packReadNames(row).join(', ') })}</p>
                  )}
                  {known && <p className="rp-meta">{packNeedsLine(row, { installed: Boolean(row.downloaded) })}</p>}
                  {view.state === 'downloading' && view.pct != null && (
                    <div className="rp-progress" role="progressbar" aria-valuenow={view.pct} aria-valuemin={0} aria-valuemax={100} aria-label={t("Downloading {name}", { name: row.name || t("reader") })}>
                      <span style={{ width: `${view.pct}%` }} />
                    </div>
                  )}
                  {failed && <p className="rp-fail" role="status">{engineText(failed)}</p>}
                </div>
                <div className="rp-act">
                  {act.retry && (
                    <button type="button" className="btn small primary" disabled={act.disabled} onClick={() => downloadPack(row)}>
                      {t("Retry")}
                    </button>
                  )}
                  {act.download && (
                    <button type="button" className="btn small primary" disabled={act.disabled} onClick={() => downloadPack(row)}>
                      {t("Download")}
                    </button>
                  )}
                  {act.use && <button type="button" className="btn small" onClick={() => usePack(row)}>{t("Use this one")}</button>}
                  {act.remove && confirmDel !== key && (
                    <button type="button" className="link danger" onClick={() => setConfirmDel(key)}>{t("Delete")}</button>
                  )}
                  {act.remove && confirmDel === key && (
                    <span className="rp-confirm">
                      {t("Remove?")}
                      <button type="button" className="link danger" onClick={() => removePack(row)}>{t("Remove")}</button>
                      <button type="button" className="link" onClick={() => setConfirmDel(null)}>{t("Keep")}</button>
                    </span>
                  )}
                </div>
              </div>
            );
          })}
        </div>
      </div>
    );
  };

  const builtinCard = () => (
    <section className="service" data-card="builtin">
      <div className="c-head"><span className="dot ok" /><h4>{t(BUILTIN.name)}</h4><span className="tag own">{t(BUILTIN.tag)}</span></div>
      <p className="note">{t(BUILTIN.note)}</p>
      <p className="cost-line">{t("Free. Nothing is uploaded.")}</p>
      <div className="mo-scroll">
        <h3 className="mo-group">{t("Reads photos")}</h3>
        {BUILTIN.models.filter((m) => m.role === 'vision').map(builtinRow)}
        {readerPacksBlock(true)}
        <h3 className="mo-group">{t("Makes decisions")}</h3>
        {momentSt.path === 'cloud' && (
          <p className="mo-served">{t('Moments are judged by {helper}', { helper: momentSt.label })}{t(". The download below is only for this PC's local model.")}</p>
        )}
        {BUILTIN.models.filter((m) => m.role === 'decisions').map(builtinRow)}
      </div>
      <div className="svc-foot">
        <span className="foot-label">{t("Always available")}</span>
      </div>
    </section>
  );

  const serviceCard = (card: ServiceCard) => {
    const def = SERVICE_TYPES[card.type];
    const title = card.type === 'ollama' ? t('{service} · {host}', { service: def.name, host: hostShort(card.host) }) : def.name;
    const picked: { id: string; local: boolean }[] = [];
    if (isPicked(card.visionSel)) picked.push({ id: card.visionSel, local: card.type === 'ollama' });
    if (def.decisions && isPicked(card.decisionSel)) picked.push({ id: card.decisionSel, local: false });
    const cost = costLine(picked);
    // Per-service thinking lives on the entry as `reasoning` (default false);
    // the backend applies it when building the VLM request (engine seam TODO).
    const think = card.reasoning;
    return (
      <section className={`service${card.enabled ? '' : ' svc-off'}`} data-card={card.key} key={card.key}>
        <div className="c-head">
          <span className={`dot ${card.enabled ? def.dot : 'off'}`} />
          <h4 title={title}>{title}</h4>
          <span className="tag">{t(def.tag)}</span>
        </div>
        <p className="note">{t(def.note)}</p>
        {def.kind === 'key'
          ? <input className="key" type="password" placeholder={def.keyPlaceholder ? t(def.keyPlaceholder) : undefined} value={card.apiKey} spellCheck={false}
              aria-label={t('{service} key', { service: def.name })} onChange={(e) => patchCard(card.key, { apiKey: e.target.value })} />
          : <input className="key mono" type="text" placeholder={t("http://host:11434")} value={card.host} spellCheck={false}
              aria-label={t("Ollama host address")} onChange={(e) => patchCard(card.key, { host: e.target.value })} />}
        <p className="cost-line" title={t("Estimate at about 900 tokens in and 250 out per photo, summed over the picked models.")}>{cost}</p>
        {testErrors[card.key]
          ? <p className="test-reason" role="status">{t('Not connected: {reason}', { reason: testErrors[card.key] })}</p>
          : null}
        <div className="mo-scroll">
          <h3 className="mo-group">{t("Reads photos")}</h3>
          {pickRow(card, 'vision', t('Vision'))}
          {def.decisions && <h3 className="mo-group">{t("Makes decisions")}</h3>}
          {def.decisions && pickRow(card, 'decisions', t('Decisions'))}
        </div>
        {def.thinking && (
          <div className="think-row">
            <Switch mini on={think} ariaLabel={t('Thinking for {service}', { service: def.name })} onChange={(v) => patchCard(card.key, { reasoning: v })} />
            <div><span className="think-label">{t("Thinking")}</span><p className="think-hint">{t(THINK_HINT)}</p></div>
          </div>
        )}
        <div className="svc-foot">
          <span className="foot-label">{t("Enabled")}</span>
          <Switch on={card.enabled} ariaLabel={t('Enable {service}', { service: title })} onChange={(v) => patchCard(card.key, { enabled: v })} />
          <span className="spacer" />
          <button className="link danger" onClick={() => removeCard(card.key)}>{t("Remove")}</button>
          <button className="btn small" onClick={() => testCard(card)}>{testLabel(card.key)}</button>
        </div>
      </section>
    );
  };

  const addTile = () => (
    <div className="add-tile" role="button" tabIndex={0} aria-haspopup="true" aria-expanded={addMenuOpen}
      onClick={() => setAddMenuOpen((o) => !o)}
      onKeyDown={(e) => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); setAddMenuOpen((o) => !o); } }}>
      <span className="plus">+</span>
      <span className="add-label" ref={addAnchorRef}>{t("Add service")}</span>
      <span className="add-hint">{t("OpenCode, OpenRouter, Local Ollama (one card per host), Gemini, Anthropic or OpenAI")}</span>
      {addMenuOpen && <div className="add-menu" ref={addMenuRef} onClick={(e) => e.stopPropagation()}>
        {ADD_ORDER.map((type) => {
          const added = type !== 'ollama' && cards.some((c) => c.type === type);
          return (
            <button type="button" key={type} disabled={added}
              onClick={(e) => { e.stopPropagation(); if (!added) doAdd(type); }}>
              <span className="am-name">{t(SERVICE_TYPES[type].name)}</span>
              <span className="am-desc">{t(ADD_DESC[type])}</span>
              {added && <span className="am-added"><Icon name="check" size={12} /> {t("Added")}</span>}
            </button>
          );
        })}
      </div>}
    </div>
  );

  const helperKeys = (h: AiHelper) => (SIMPLE_CONTROLS[h.id] || []).map((c) => c.key);
  const isHelperOn = (h: AiHelper) => {
    const keys = helperKeys(h);
    return keys.length
      ? keys.some((k) => (k in draft ? Boolean(draft[k]) : k === 'use_vlm' || k === 'identify_decision'))
      : true;
  };
  const toggleHelper = (h: AiHelper) => {
    const next = !isHelperOn(h);
    for (const k of helperKeys(h)) onChange(k, next);
  };

  /* ---------- helper rows: what is true, and what to do (see helperView) ---------- */
  const bundledRows: Record<string, string[]> = {
    'cars-people': ['detector', 'person'], faces: ['face'], plates: ['plate'], 'race-numbers': ['text', 'plate'],
  };
  const bundledSize = (id: string) => {
    const bytes = (bundledRows[id] || [])
      .map((n) => rowSource.find((m) => m.name.toLowerCase().includes(n)))
      .filter((m): m is ModelInfo => Boolean(m) && !(m!.downloaded ?? m!.ready))
      .reduce((sum, m) => sum + (m.bytes ?? 0), 0);
    return bytes > 0 ? plainSize(bytes) : null;
  };
  const builtinEngineIds = Object.values(BUILTIN_ROW_ID) as string[];
  const bundledInstall = Boolean(installInfo && !installInfo.error && !builtinEngineIds.includes(installInfo.id) && !installInfo.id.startsWith('update:'));
  const installBundled = (id: string) => {
    if (downloading || helperDl || (installInfo && !installInfo.error)) return;
    setHelperDl(id);
    setHelperDlError((s) => { const n = { ...s }; delete n[id]; return n; });
    // No ids: the engine fetches every missing required model, the same as Library's Setup.
    void Promise.resolve(engine.installModels()).then(
      () => {
        if (!aliveRef.current) return;
        stopPolling();
        pollRef.current = window.setInterval(() => { void refreshLive(); }, 1000);
        void refreshLive();
      },
      (err) => {
        if (!aliveRef.current) return;
        setHelperDl(null);
        setHelperDlError((s) => ({ ...s, [id]: checkOutcome(null, err).reason }));
      },
    );
  };
  /* A bundled download ends when the helper's files are on disk, or with the engine's reason. */
  useEffect(() => {
    if (!helperDl) return;
    if ((bundled[helperDl] || []).some((m) => m.ready)) {
      setHelperDl(null);
      if (!installInfo || installInfo.error) stopPolling();
      onModelsChanged?.();
      return;
    }
    if (installInfo?.error && !builtinEngineIds.includes(installInfo.id)) {
      stopPolling();
      setHelperDlError((s) => ({ ...s, [helperDl]: String(installInfo.error) }));
      setHelperDl(null);
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [bundled, installInfo, helperDl]);

  const openAdvanced = () => {
    setAdvanced(true);
    window.requestAnimationFrame(() => document.querySelector('.ai-settings .ai-adv')?.scrollIntoView({ block: 'start', behavior: 'smooth' }));
  };

  const pcVisionState = (): HelperFacts['pc'] => {
    const size = pcSize;
    if (pcRunning) return { state: 'downloading', pct: pcProg?.known ? pcProg.pct : null };
    if (pcRow.downloaded) return { state: pcRow.on ? 'ready' : 'off' };
    if (pcRow.available === false) return { state: 'unavailable' };
    if (pcModel && dlError[pcModel.id]) return { state: 'failed', error: dlError[pcModel.id] };
    return { state: 'missing', size };
  };

  const vramFacts = (fits: boolean | undefined, bytes: number | undefined) => (identifyVram
    ? { fits, bytes, card: identifyVram.cardBytes }
    : null);

  const helperFacts = (h: AiHelper, on: boolean): HelperFacts => {
    if (h.id === 'reads-cars') return { on, pc: pcVisionState(), online: visionServices(ctx.cards), vram: vramFacts(identifyVram?.visionFits, identifyVram?.visionBytes) };
    if (h.id === DECISION_HELPER) {
      const decider = builtinRows['conrod-decider-local'];
      const deciderEngineRow = rowSource.find((r) => r.id === BUILTIN_ROW_ID['conrod-decider-local']);
      const readsCars = HELPERS.find((x) => x.id === 'reads-cars');
      const pcVision = pcVisionState()?.state === 'ready';
      const onlineVision = visionServices(ctx.cards).some((s) => s.ready);
      return {
        on,
        pcJudge: Boolean(decider?.on) && localJudgeEnabled(draft),
        online: decisionServices(draft),
        // The engine's last resort (moments_vlm_fallback): the photo reader judges, when it can
        // read and the built-in Decider is off. With the Decider on, the reader is not asked.
        carReader: draft.use_decider !== true && draft.moments_vlm_fallback !== false && Boolean(readsCars && isHelperOn(readsCars)) && (pcVision || onlineVision),
        unreleased: decider?.available === false && !decider?.downloaded,
        vram: vramFacts(identifyVram?.decisionFits, localModelNeeds('conrod-decider-local', deciderEngineRow).vram),
      };
    }
    const list = servingFor(h.id, ctx);
    const quality = rowSource.find((m) => m.id === 'quality');
    return {
      on,
      ready: list.some((x) => x.ready),
      qualityPending: h.id === 'sharpness' && Boolean(draft.use_quality_score) && quality?.available === false,
      install: { running: helperDl === h.id || (bundledInstall && !list.some((x) => x.ready)), failed: helperDlError[h.id] || null, size: bundledSize(h.id) },
    };
  };

  const runAction = (h: AiHelper, kind: string) => {
    const vision = h.id === 'reads-cars';
    if (kind === 'download' || kind === 'retry') {
      if (vision) { if (pcModel) downloadBuiltin(pcModel.id); } else installBundled(h.id);
    } else if (kind === 'use-pc') {
      onChange('vlm_services', setBuiltinVision(draft, true) as unknown as SettingValue);
    } else {
      openAdvanced();
    }
  };

  const helperRow = (h: AiHelper) => {
    const on = isHelperOn(h);
    const view = helperView(h.id, helperFacts(h, on));
    const dot = view.tone === 'ok' ? 'ok' : view.tone === 'warn' ? 'amber' : 'off';
    const busy = downloading !== null || helperDl !== null || Boolean(installInfo && !installInfo.error);
    const fetches = view.action && (view.action.kind === 'download' || view.action.kind === 'retry');
    let modelInfo = null;
    if (advanced && h.id === DECISION_HELPER) {
      modelInfo = (
        <div className="hm-line">
          {momentSt.path === 'cloud'
            ? <span className="hm-model" title={momentSt.label}>{momentSt.label}{momentSt.others.length ? ` +${momentSt.others.length} more` : ''}</span>
            : momentSt.ready
              ? <span className="hm-model">{t("Conrod Decider")}</span>
              : <span className="hm-none">{t("local decision model")}</span>}
        </div>
      );
    } else if (advanced) {
      const line = modelLine(servingFor(h.id, ctx));
      const open = openPopup === h.id;
      modelInfo = (
        <div className="hm-line">
          {line.noModel ? <span className="hm-none">{t("no model yet")}</span> : (
            <>
              <span className="hm-model">{line.head}</span>
              {line.rest.length > 0 && (
                <span className={`hm-more-wrap${open ? ' open' : ''}`}>
                  <button className="hm-more" aria-expanded={open} aria-haspopup="true"
                    onClick={(e) => { e.stopPropagation(); setOpenPopup((cur) => cur === h.id ? null : h.id); }}>
                    +{line.rest.length} {t("more")} <svg width="9" height="9" viewBox="0 0 12 12" fill="none" aria-hidden="true"><path d="M3 4.5 6 7.5 9 4.5" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" /></svg>
                  </button>
                  {open && <span className="hm-pop" ref={helperPopRef}>
                    <span className="hm-pop-title">{t("Models in use")}</span>
                    {line.all.map((id) => <span key={id}>{id}</span>)}
                  </span>}
                </span>
              )}
            </>
          )}
        </div>
      );
    }
    return (
      <div className="helper" key={h.id} data-h={h.id}>
        <Switch mini on={on} ariaLabel={t(h.title)} onChange={() => toggleHelper(h)} />
        <div className="helper-main">
          <h4 className="helper-title" title={t(h.desc)}>{t(h.title)}</h4>
          {modelInfo}
        </div>
        <div className="helper-status" title={view.hover ? engineText(view.hover) : undefined}>
          {view.word && <><span className={`dot ${dot}`} /><span className={`ph-status ${view.tone}${view.word === t('Off') ? ' off' : ''}`}>{view.word}</span></>}
          {view.action && (
            <button type="button" className="btn small helper-act" disabled={Boolean(fetches && busy)}
              onClick={() => runAction(h, view.action!.kind)}>{view.action.label}</button>
          )}
        </div>
        {view.note && <p className="helper-why">{engineText(t(view.reason))}</p>}
      </div>
    );
  };

  /* ---------- the default view: two plain choices, no model ids ---------- */
  const pcModel = BUILTIN.models.find((m) => m.role === 'vision');
  const pcRow = pcModel ? builtinRows[pcModel.id] || { on: false, downloaded: false, available: true } : { on: false, downloaded: false, available: true };
  const pcEngineId = pcModel ? BUILTIN_ROW_ID[pcModel.id] : null;
  const pcRunning = Boolean(pcModel) && (downloading === pcModel!.id || Boolean(installInfo && installInfo.id === pcEngineId && !installInfo.error));
  const pcProg = pcRunning && installInfo && installInfo.id === pcEngineId
    ? downloadProgress(installInfo.done, installInfo.total)
    : null;
  const pcEngineRow = pcEngineId ? rowSource.find((r) => r.id === pcEngineId) : undefined;
  // The choice above decides which Spotter will actually be fetched and read,
  // so the status line names that size's bytes, not always the biggest build.
  const pcSpotSize = sizes && pcModel?.role === 'vision'
    ? sizeOption(sizes.spotter, sizeToInstall(sizeChoice(draft), sizes.spotter, sizes.freeBytes) ?? 'small')
    : null;
  const pcNeeds = pcSpotSize
    ? { download: sizeDownloadBytes(pcSpotSize), vram: Number(pcSpotSize.vramBytes) || 0 }
    : pcModel ? localModelNeeds(pcModel.id, pcEngineRow) : { download: 0, vram: 0 };
  const pcSize = pcNeeds.download > 0 ? plainSize(pcNeeds.download) : (pcModel?.dl ?? null);
  // The simple card's three radios, and the one "up to" figure the status line
  // uses: the largest need of the Spotter and the Decider for the chosen size.
  const sizeModels = sizes ? [sizes.spotter, sizes.decider] : [];
  const simpleChoices = sizes ? simpleSizeOptions(sizeModels, sizes.freeBytes, sizeChoice(draft)) : [];
  const chosenWord = sizeChoice(draft);
  const chosenSize = sizes
    ? (chosenWord === 'auto' ? recommendForCard(sizes.freeBytes, sizeModels) : chosenWord)
    : null;
  const bothVram = chosenSize ? largestNeed(sizeModels, chosenSize) : 0;
  const pcView = pcChoice({
    downloaded: pcRow.downloaded,
    on: pcRow.on,
    available: pcRow.available !== false,
    running: pcRunning,
    failed: pcModel ? dlError[pcModel.id] : null,
    size: pcSize,
    progress: pcProg?.known && pcProg.pct != null ? t('{percent}% downloaded', { percent: pcProg.pct }) : null,
    vram: bothVram > 0 ? vramWords(bothVram) : '',
    both: true,
  });
  const anyInstall = downloading !== null || Boolean(installInfo && !installInfo.error);
  const online = onlineChoice(cards);
  // The summary names the helper actually picked, and calls a loopback service local.
  const activeHelpers = online.services.filter((s) => s.active).map((s) => ({ name: s.name, local: s.local }));
  const choice = choiceState({ pc: pcRow.downloaded && pcRow.on, online: online.active });
  const vram = vramNotice(identifyVram);
  const noRoom = Boolean(vram && !vram.visionFits);

  const pcPlainCard = () => (
    <article className={`ai-choice${choice === 'pc' || choice === 'both' ? ' is-on' : ''}`} data-choice="pc">
      <div className="ai-choice-top">
        <h3>{t(PC_CHOICE.title)}</h3>
        {(choice === 'pc' || choice === 'both') && <span className="ai-choice-flag">{t("In use")}</span>}
      </div>
      <p className="ai-choice-cost">{t(PC_CHOICE.cost)}</p>
      <p className="ai-choice-detail">
        <span className="ai-choice-status">{pcView.status}</span>
        {pcView.detail ? <span className="ai-choice-detail-text"> · {engineText(pcView.detail)}</span> : null}
      </p>
      {sizes && (
        <fieldset className="ai-size">
          <legend>{t("Model size")}</legend>
          {simpleChoices.map((option) => (
            <label key={option.size} className={`ai-size-row${option.selected ? ' on' : ''}${option.ready ? '' : ' off'}`}>
              <input type="radio" name="ai-model-size" checked={option.selected} disabled={!option.ready} onChange={() => chooseSize(option.size)} />
              <span>
                <b>{option.label}</b>
                {option.detail && <small className={option.recommended ? 'ai-size-tag' : undefined}>{option.detail}</small>}
              </span>
            </label>
          ))}
        </fieldset>
      )}
      {pcRunning && pcProg?.known && (
        <div className="ai-choice-progress" role="progressbar" aria-valuenow={pcProg.pct ?? 0} aria-valuemin={0} aria-valuemax={100} aria-label={t("Download progress")}>
          <span style={{ width: `${pcProg.pct}%` }} />
        </div>
      )}
      <div className="ai-choice-act">
        {pcRunning
          ? <button className="btn small primary" disabled><span className="mo-spin" aria-hidden="true" />{t("Downloading…")}</button>
          : pcView.action === 'download' || pcView.action === 'retry'
            ? <button className="btn small primary" disabled={anyInstall || noRoom} title={noRoom ? t('The built-in photo helper needs more video memory than this PC has.') : undefined} onClick={() => pcModel && downloadBuiltin(pcModel.id)}>
                {noRoom ? t("Not enough video memory") : pcView.action === 'retry' ? t("Try again") : t("Download")}
              </button>
            : pcView.action === 'switch'
              ? <>
                  <span className="ai-choice-switch-label">{t("Use this PC")}</span>
                  <Switch mini on={pcRow.on} ariaLabel={t('Use this PC')} onChange={(v) => onChange('vlm_services', setBuiltinVision(draft, v) as unknown as SettingValue)} />
                </>
              : null}
      </div>
      {updatesBlock()}
      {readerPacksBlock()}
    </article>
  );

  const onlinePlainCard = () => (
    <article className={`ai-choice${online.active ? ' is-on' : ''}`} data-choice="online">
      <div className="ai-choice-top">
        <h3>{t(ONLINE_CHOICE.title)}</h3>
        {online.active && <span className="ai-choice-flag">{t("In use")}</span>}
      </div>
      <p className="ai-choice-cost">{t(ONLINE_CHOICE.cost)}</p>
      {online.services.length === 0 ? (
        <>
          <p className="ai-choice-detail">{t("No other helper is set up.")}</p>
          <div className="ai-choice-act">
            <button className="btn small" onClick={() => setAdvanced(true)}>{t("Add a helper service")}</button>
          </div>
        </>
      ) : (
        <>
          <div className="ai-choice-services">
            {online.services.map((s) => (
              <div className="ai-choice-service" key={s.key}>
                <span className="ai-choice-service-name">{t(s.name)}</span>
                {s.local && <span className="ai-choice-needs">{t("Runs on this PC")}</span>}
                <span className="ai-choice-service-cost">{s.cost}</span>
                {s.needsKey && <span className="ai-choice-needs">{t("Needs a key")}</span>}
              </div>
            ))}
          </div>
          <p className="ai-choice-detail">{t("Prices are estimates. Each service bills you directly.")}</p>
        </>
      )}
    </article>
  );

  return (
    <section className="ai-settings">
      <div className="ai-plain">
        <h2>{t("How Conrod reads photos")}</h2>
        <p className="ai-plain-state">{choiceLine(choice, { pcInstalled: pcRow.downloaded, helpers: activeHelpers })}</p>
        {vram && (
          <p className="ai-vram-note" role="status">
            <span>{vram.text}{vram.detail ? ` ${vram.detail}` : ''}</span>
          </p>
        )}
        <div className="ai-choices">
          {pcPlainCard()}
          {onlinePlainCard()}
        </div>
      </div>

      <details className="ai-adv" open={advanced} onToggle={(e) => setAdvanced(e.currentTarget.open)}>
        <summary>
          <span className="ai-adv-title">{t("Advanced")}</span>
          <span className="ai-adv-hint">{t("Extra settings for helpers and services.")}</span>
          <svg className="ai-adv-chev" width="10" height="10" viewBox="0 0 12 12" fill="none" aria-hidden="true">
            <path d="M3 4.5 6 7.5 9 4.5" stroke="currentColor" strokeWidth="1.4" strokeLinecap="round" strokeLinejoin="round" />
          </svg>
        </summary>
        <div className="ai-adv-body">
          <div className="strip">
            <span className={`dot ${summary.dot}`} />
            <span className="strip-text">{summary.text}</span>
            <span className="spacer" />
          </div>

          <hr className="divider" />

          <div className="svc-head"><h2>{t("AI services")}</h2></div>
          <p className="sub">{t("The helpers on this PC are always here. Add a service for more help and pick its models. Online prices are estimates per photo.")}</p>

          <div className="share-bar">
            <h3>{t("How work is shared")}</h3>
            <div className="seg" role="group" aria-label={t("How work is shared across services")}>
              {SHARING.map((s) => (
                <button key={s.id} className={routing === s.id ? 'on' : ''} aria-pressed={routing === s.id} onClick={() => chooseSharing(s.id)}>{t(s.name)}</button>
              ))}
            </div>
            <span className="share-hint">{t(SHARING_HINT)}</span>
            <span className="spacer" />
            <span className="pool">
              {pool.n ? <>{t('{models} in the pool · {services}', { models: tn('{n} model', '{n} models', pool.n, { n: pool.n }), services: tn('{n} service', '{n} services', pool.svc, { n: pool.svc }) })}</> : t("Nothing in the pool yet")}
            </span>
          </div>

          <div className="grid">
            {builtinCard()}
            {cards.map(serviceCard)}
            {addTile()}
          </div>

          <IdentifyConcurrency draft={draft} identifyVram={identifyVram} onChange={onChange} embedded />
        </div>
      </details>

      <section className="helpers">
        <h2 className="section-title">{t("Photo helpers")}</h2>
        <p className="sub">{advanced ? t("Each helper shows the model it runs on. Switch one off to skip it.") : t("Switch one off to skip it.")}</p>
        <div className="helper-list">{HELPERS.map(helperRow)}</div>
      </section>
    </section>
  );
}
