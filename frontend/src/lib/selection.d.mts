export function toggleId(selected: ReadonlySet<number>, id: number): Set<number>;
export function rangeIds(ids: number[], anchor: number | null, target: number): number[];
export function addRange(selected: ReadonlySet<number>, ids: number[], anchor: number | null, target: number): Set<number>;
export function selectAll(ids: number[]): Set<number>;
export function clearSelection(): Set<number>;
export function pruneSelection(selected: ReadonlySet<number>, ids: number[] | Set<number>): Set<number>;
export function selectionCountLabel(n: number): string;
