export type GridGuardInput = {
  /** The album payload is still in flight (first load or a refresh). */
  loading?: boolean;
  /** The frames the grid would act on, after the toolbar's filters. */
  frames?: readonly unknown[] | null;
};

/** False while loading or when no frame is visible; true when the grid can act. */
export function canUseGrid(input?: GridGuardInput | null): boolean;
