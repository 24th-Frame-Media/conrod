import type { InstallKind } from './types';

/** 'flatpak' explains Flatpak's own update path; 'standard' uses Tauri's updater. */
export type UpdatesUi = 'flatpak' | 'standard';
export function updatesView(installKind: InstallKind | null | undefined): UpdatesUi;
