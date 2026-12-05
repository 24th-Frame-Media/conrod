export type AiHelper = {
  id: string;
  title: string;
  desc: string;
  keys?: readonly string[];
  capability?: 'vision' | 'decision';
};
export type ServiceModel = {
  id: string;
  role: string;
  img?: boolean;
  pM?: number;
  cM?: number;
  local?: boolean;
  on?: boolean;
};
export type ServiceTypeDef = {
  name: string;
  tag: string;
  dot: string;
  kind: 'key' | 'host';
  decisions: boolean;
  thinking: boolean;
  keyPlaceholder?: string;
  note: string;
  models: readonly ServiceModel[];
};
export type BuiltinModel = {
  id: string;
  /** Product name shown in the app; the id stays the engine's key. */
  name: string;
  role: 'vision' | 'decisions';
  group: string;
  dl?: string | null;
  on: boolean;
  assets: readonly string[] | null;
};
export type ServiceCard = {
  key: string;
  type: string;
  apiKey: string;
  host: string;
  enabled: boolean;
  reasoning: boolean;
  visionSel: string;
  decisionSel: string;
};
export type SharingOption = { id: string; name: string };
export type ServingModel = { id: string; ready: boolean };
export type ModelLine = { head: string | null; rest: string[]; all: string[]; noModel: boolean };
/** `image`: sees photos / does not / unknown, as the engine's decision_models said. */
export type Opt = { id: string; name: string; image?: boolean | null; unverified?: boolean };
export type LiveModel = { id?: string; model?: string; name?: string; vision?: boolean };
export type ManifestModelRow = {
  id?: string;
  name?: string;
  file?: string;
  ready?: boolean;
  downloaded?: boolean;
  available?: boolean;
};
export type BuiltinRowState = { downloaded: boolean; on: boolean; available: boolean };
export type AiPoolCard = {
  type?: string;
  enabled: boolean;
  visionSel: string;
  decisionSel: string;
  apiKey?: string;
  tested?: boolean;
  liveModels?: readonly { name: string; vision: boolean }[];
};
export type AiPoolCtx = {
  builtinVision?: readonly string[];
  builtinDecisions?: readonly string[];
  cards?: readonly AiPoolCard[];
  bundled?: Record<string, readonly ServingModel[]>;
  routing?: string;
};
export type MomentsStatus = {
  path: 'cloud' | 'local';
  service: string | null;
  model: string | null;
  label: string;
  status: string;
  ready: boolean;
  others: string[];
};
export type CheckOutcome = { ready: boolean; reason: string };

export const HELPERS: readonly AiHelper[];
export const SIMPLE_CONTROLS: Record<string, readonly { key: string; label: string }[]>;
export const IN_TOK: number;
export const OUT_TOK: number;
export const SERVICE_TYPES: Record<string, ServiceTypeDef>;
export const ADD_ORDER: readonly string[];
export const ADD_DESC: Record<string, string>;
export const THINK_HINT: string;
export const BUILTIN: { name: string; tag: string; note: string; models: readonly BuiltinModel[] };
export const BUILTIN_ROW_ID: Record<string, string>;
export const SHARING: readonly SharingOption[];
export const SHARING_HINT: string;
export const DECISION_HELPER: string;

export function sharingValue(settings?: Record<string, unknown>): string;
export function setSharing(value: string): { vlm_strategy: string; moments_strategy: string };
export function fmtUsd(v: number, deep?: boolean): string;
export function photoCost(id: string): { varies: true } | { free: true } | { usd: number };
export function isPicked(sel: unknown): boolean;
export function costLine(picked?: readonly { id: string; local: boolean }[]): string;
export function decisionModels(type: string): readonly ServiceModel[];
export function makeCard(type: string, opts?: Record<string, unknown>): {
  key: string;
  type: string;
  enabled: boolean;
  thinking: boolean;
  reasoning: boolean;
  sel: { vision: string; decisions: string };
  opts: Record<string, unknown>;
  apiKey: string;
  url: string;
  tested: boolean;
};
export function defaultThinking(): boolean;
export function visionCandidates(type: string, live?: readonly LiveModel[]): Opt[];
export function decisionCandidates(
  type: string,
  live?: readonly LiveModel[],
  decisionLive?: readonly LiveModel[],
  engine?: { freeText?: boolean },
): { models: Opt[]; freeText: boolean };
/** " (text only)" / " (unverified)" for a decision model option; '' when nothing to flag. */
export function decisionFlag(model: Opt | undefined): string;
/** The line under a picked decision model: whether it sees photos. */
export function decisionMeta(model: Opt | undefined): string;
export function providerToType(provider: string): string | null;
export function cardsFromDraft(settings?: Record<string, unknown>): ServiceCard[];
export function addService(
  settings: Record<string, unknown>,
  type: string,
  opts?: Record<string, unknown>,
): { vlm_services: unknown[]; moments_services: unknown[] };
export function removeService(
  settings: Record<string, unknown>,
  key: string,
): { vlm_services: unknown[]; moments_services: unknown[] };
export function patchService(
  settings: Record<string, unknown>,
  key: string,
  patch?: Record<string, unknown>,
): { vlm_services: unknown[]; moments_services: unknown[] };
export function servingFor(helperId: string, ctx?: AiPoolCtx): ServingModel[];
export function modelLine(list: readonly ServingModel[]): ModelLine;
export type ServiceState = { service: string; ready: boolean };
export type HelperAction = { kind: 'download' | 'retry' | 'key' | 'use-pc' | 'add-helper'; label: string };
export type HelperView = { word: string; tone: 'ok' | 'quiet' | 'warn'; reason: string; hover: string; action: HelperAction | null; note: boolean };
export type HelperFacts = {
  on: boolean;
  ready?: boolean;
  qualityPending?: boolean;
  install?: { running?: boolean; pct?: number | null; failed?: string | null; size?: string | null };
  pc?: { state: 'ready' | 'off' | 'missing' | 'unavailable' | 'downloading' | 'failed'; size?: string | null; pct?: number | null; error?: string | null };
  online?: readonly ServiceState[];
  pcJudge?: boolean;
  carReader?: boolean;
  unreleased?: boolean;
  /** The engine's per-model fit for this row: how much it needs and what the card has. */
  vram?: { fits?: boolean; bytes?: number; card?: number } | null;
};
export function briefReason(message: unknown): string;
export function helperView(helperId: string, facts?: HelperFacts): HelperView;
export function vramNeedReason(bytes?: number, cardBytes?: number): string;
export function vramConsequence(input?: { visionFits?: boolean; decisionFits?: boolean }): string;
/** `detail` names how much video memory each short-changed model needs and what this PC has. */
export type VramNotice = { visionFits: boolean; decisionFits: boolean; text: string; detail: string };
export function vramNotice(vram?: { visionFits?: boolean; decisionFits?: boolean; cardBytes?: number } | null): VramNotice | null;
export const LOCAL_MODEL_FACTS: Record<string, { download: number; vram: number }>;
/** A video-memory figure rounded up to one decimal ("4.3 GB"). */
export function vramWords(bytes: number): string;
export function localModelNeeds(id: string, row?: { total_bytes?: number; vramBytes?: number } | null): { download: number; vram: number };
/** "About 3.0 GB download · needs about 4.3 GB of video memory" (second half only once installed). */
export function needsLine(id: string, row?: { total_bytes?: number; vramBytes?: number } | null, options?: { installed?: boolean }): string;
export function decisionServices(settings?: Record<string, unknown>): ServiceState[];
export function localJudgeEnabled(settings?: Record<string, unknown>): boolean;
export function visionServices(cards?: readonly unknown[]): ServiceState[];
export function momentsStatus(settings?: Record<string, unknown>, localInstalled?: boolean): MomentsStatus;
export function poolCount(ctx?: AiPoolCtx): { n: number; svc: number };
export function summaryText(ctx?: AiPoolCtx): { text: string; dot: string };
export function checkOutcome(res: unknown, err?: unknown): CheckOutcome;
export function builtinVisionEnabled(settings?: Record<string, unknown>): boolean;
export function setBuiltinVision(settings?: Record<string, unknown>, enabled?: boolean): unknown[];
export function builtinRowStates(
  models?: readonly ManifestModelRow[],
  useDecider?: boolean,
  useBuiltinVision?: boolean,
): Record<string, BuiltinRowState>;
export function downloadProgress(done: number, total: number): { known: boolean; pct: number | null; label: string };

/** One reader pack row (`models_status.catalogue`), in photographer words. */
export type ReaderPackRow = {
  id?: string;
  pack?: string;
  name: string;
  reads?: readonly string[];
  published?: boolean;
  available?: boolean;
  downloaded?: boolean;
  total_bytes?: number;
  bytes?: number;
  vramBytes?: number;
  isStock?: boolean;
};
export type PackView = {
  state: 'unavailable' | 'failed' | 'downloading' | 'queued' | 'installed' | 'in-use' | 'missing';
  word: string;
  pct: number | null;
  detail: string;
  inUse: boolean;
};
export type PackActions = { download: boolean; use: boolean; remove: boolean; retry: boolean; disabled: boolean };
export const PACK_AUTO: string;
export const PACK_SECTION: { title: string; sub: string };
export function readerPacks(rows?: readonly ReaderPackRow[]): ReaderPackRow[];
export function packReads(row?: ReaderPackRow | null): string;
export function packReadNames(row?: ReaderPackRow | null): string[];
export function downloadAllParts(rows?: readonly ReaderPackRow[]): { size: string };
export function packSizeWords(bytes?: number): string;
export function packNeedsLine(row?: ReaderPackRow | null, options?: { installed?: boolean }): string;
export function activePackId(settings?: Record<string, unknown>, rows?: readonly ReaderPackRow[]): string | null;
export function packState(
  row?: ReaderPackRow | null,
  context?: { install?: { id?: string; done?: number; total?: number; error?: string | null } | null; queue?: readonly string[]; activeId?: string | null },
): PackView;
export function packsBusy(context?: { install?: { id?: string; error?: string | null } | null; queue?: readonly string[] }): boolean;
export function packActions(row?: ReaderPackRow | null, view?: PackView | null, options?: { busy?: boolean }): PackActions;
export function missingPacks(rows?: readonly ReaderPackRow[]): ReaderPackRow[];
export function downloadAllLabel(rows?: readonly ReaderPackRow[]): string;
export function downloadAllIds(rows?: readonly ReaderPackRow[]): string[];
export function readerOptions(rows?: readonly ReaderPackRow[]): { id: string; name: string }[];

/** The default view's two plain choices, in photographer words. */
export type ChoiceState = 'pc' | 'online' | 'both' | 'none';
export type PcChoiceView = {
  state: 'missing' | 'busy' | 'ready' | 'unavailable' | 'failed';
  status: string;
  detail: string;
  action: 'download' | 'retry' | 'switch' | 'none';
};
export type OnlineService = { key: string; name: string; cost: string; needsKey: boolean; active: boolean; local: boolean };
export const PC_CHOICE: { title: string; cost: string };
export const ONLINE_CHOICE: { title: string; cost: string };
export function choiceState(input?: { pc?: boolean; online?: boolean }): ChoiceState;
export function choiceLine(state: ChoiceState, options?: { pcInstalled?: boolean; helpers?: readonly { name: string; local?: boolean }[] }): string;
export function isLoopbackHost(host: string): boolean;
export function plainSize(bytes: number): string;
export function pcChoice(input?: {
  downloaded?: boolean;
  on?: boolean;
  available?: boolean;
  running?: boolean;
  failed?: string | null;
  size?: string | null;
  progress?: string | null;
  /** A plain figure such as "3.5 GB" (see vramWords). */
  vram?: string;
  /** The figure covers both models, said as "up to X with both models". */
  both?: boolean;
}): PcChoiceView;
export function onlineChoice(cards?: readonly ServiceCard[]): { services: OnlineService[]; active: boolean };
