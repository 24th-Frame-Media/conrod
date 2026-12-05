import type { InstallInfo, ModelSizeModel, ModelSizeOption } from './types';

export type SizeWord = 'best' | 'small';
export type SizeChoiceWord = 'auto' | SizeWord;

export const SIZE_AUTO: 'auto';
export const SIZES: readonly SizeWord[];
export const SIZED_MODELS: readonly ('spotter' | 'decider')[];

export function sizeChoice(settings: Record<string, unknown> | null | undefined): SizeChoiceWord;
export function sizeName(size: string | null | undefined): string;
export function sizeLabel(size: string | null | undefined, vramBytes: number | null | undefined): string;
export function sizeOption(model: ModelSizeModel | null | undefined, size: string): ModelSizeOption | null;
export function recommendSize(freeBytes: number | null | undefined, options: readonly { size: string; vramBytes: number }[] | null | undefined): SizeWord | null;
export function largestNeed(models: readonly (ModelSizeModel | null | undefined)[], size: string): number;
export function recommendForCard(freeBytes: number | null | undefined, models: readonly (ModelSizeModel | null | undefined)[]): SizeWord | null;
export function sizeToInstall(choice: string, model: ModelSizeModel | null | undefined, freeBytes: number | null | undefined): SizeWord | null;
export function sizeRowId(modelId: string, size: string): string;
export function sizeDownloadIds(modelId: string, option: ModelSizeOption | null | undefined): string[];
export function sizeDownloadBytes(option: ModelSizeOption | null | undefined): number;
export function sizeDownloadWords(option: ModelSizeOption | null | undefined): string;
export function sizeNeedsWords(option: ModelSizeOption | null | undefined): string;
export function sizesBusy(opts?: { install?: InstallInfo | null; queue?: readonly string[] }): boolean;

export type SizeRow = {
  size: string;
  label: string;
  download: string;
  selected: boolean;
  recommended: boolean;
  inUse: boolean;
  pct: number | null;
  error: string | null;
  state: 'in-use' | 'installed' | 'downloading' | 'queued' | 'failed' | 'missing' | 'too-big';
  actions: { download: boolean; retry: boolean; use: boolean; disabled: boolean };
};
export function sizeRow(
  model: ModelSizeModel | null | undefined,
  option: ModelSizeOption | null | undefined,
  opts?: { choice?: string; install?: InstallInfo | null; queue?: readonly string[]; recommended?: string | null; active?: boolean },
): SizeRow;
export function sizeStateWord(row: SizeRow | null | undefined): string;
export function otherSizeToRemove(
  model: ModelSizeModel | null | undefined,
  opts?: { install?: InstallInfo | null; queue?: readonly string[] },
): { size: SizeWord; label: string; hint: string; disabled: boolean } | null;
export function autoRow(
  model: ModelSizeModel | null | undefined,
  opts?: { choice?: string; freeBytes?: number | null },
): { size: 'auto'; label: string; detail: string; selected: boolean };
export type WizardSizeOption = {
  size: SizeWord;
  label: string;
  detail: string;
  ready: boolean;
  recommended: boolean;
  selected: boolean;
};
export function wizardSizeOptions(
  models: readonly (ModelSizeModel | null | undefined)[],
  freeBytes: number | null | undefined,
  choice?: string,
): WizardSizeOption[];
export function wizardSizeChoice(
  choice: string,
  models: readonly (ModelSizeModel | null | undefined)[],
  freeBytes: number | null | undefined,
): SizeChoiceWord;
export type SimpleSizeOption = WizardSizeOption & { size: SizeChoiceWord };
export function simpleSizeOptions(
  models: readonly (ModelSizeModel | null | undefined)[],
  freeBytes: number | null | undefined,
  choice?: string,
): SimpleSizeOption[];
export function setSize(size: string): { model_size: SizeChoiceWord };
