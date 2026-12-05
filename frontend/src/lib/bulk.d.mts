import type { Frame, MarkValues } from './types';

export type BulkChange = { id: number; values: MarkValues };
export type BulkPlanChange = BulkChange & { restore: MarkValues };

export function bulkChanges(ids: number[], values: MarkValues): BulkChange[];
export function bulkPlan(frames: Frame[], ids: number[], values: MarkValues): BulkPlanChange[];
