export const PREFETCH_RADIUS: number;
export function prefetchIds(
  order: readonly number[],
  currentId: number | null | undefined,
  opts?: { radius?: number; cached?: ReadonlySet<number>; also?: readonly (number | null | undefined)[] },
): number[];
