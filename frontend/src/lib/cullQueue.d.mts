import type { MarkValues } from './types';

/** A serial queue for engine writes made by fast keyboard culling. */
export type CullQueue = {
  enqueue(id: number, values: MarkValues): Promise<void>;
  drain(): Promise<void>;
  readonly pending: number;
};

export function createCullQueue(options: {
  save(id: number, values: MarkValues): Promise<void>;
  onError?(error: unknown): void;
}): CullQueue;

/** One press resolved against the cursor current at keydown, with the frame it decided. */
export function pressFrame(options: {
  at: number | null;
  values: MarkValues;
  apply?(id: number, values: MarkValues): void;
  next?(id: number, values: MarkValues): number | null;
}): { id: number; next: number | null } | null;
