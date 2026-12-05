import type { ModelUpdate, ModelUpdates, ModelUpdated, InstallInfo } from './types';

export function parseTag(tag: string | null | undefined): { version: number | null; quant: string | null };
export function quantBits(quant: string | null | undefined): number | null;
export function quantWords(quant: string | null | undefined): string;
export function updateHeadline(update: ModelUpdate): string;
export function updateWhat(update: ModelUpdate): string;
export function lastCheckedLine(checkedAt: number | null | undefined, nowMs?: number): string;
export function progressRow(update: ModelUpdate): string;
export function updateInstalling(install: InstallInfo | null | undefined): boolean;

export type UpdateRowState = { state: 'ready' | 'installing' | 'failed' | 'waiting'; pct: number | null; error: string | null };
export function updateRowState(update: ModelUpdate, install: InstallInfo | null | undefined): UpdateRowState;
export function updatedLine(updated: ModelUpdated | null | undefined): string | null;
export function waitingCount(updates: ModelUpdate[] | null | undefined): number;
export function settingsDot(status: { modelUpdates?: number } | null | undefined): boolean;

export type UpdateRow = UpdateRowState & { id: string; update: ModelUpdate; headline: string; what: string };
export type UpdatesView = {
  rows: UpdateRow[];
  checking: boolean;
  enabled: boolean;
  checked: string;
  error: string | null;
  updated: string | null;
  upToDate: boolean;
};
export function updatesView(snapshot: ModelUpdates | null | undefined, install: InstallInfo | null | undefined, nowMs?: number): UpdatesView;
