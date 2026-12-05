export const PANE_COUNTS: readonly number[];
export const DEFAULT_PANES: number;
export function parsePanes(raw: unknown): number;
export function paneIds(opts: { stackIds?: readonly number[]; leftId: number | null | undefined; rightId?: number | null; count?: number }): (number | null)[];
export function clampFocus(focus: number, panes: number): number;
export function keeperState(
  frame: { picked?: number | boolean } | null | undefined,
  opts?: { excluded?: boolean; suggested?: boolean },
): '' | 'keeper' | 'suggested' | 'rejected' | 'undecided';
export function paneState(frame: { picked?: number | boolean } | null | undefined, excluded: boolean, suggested?: boolean): string;
