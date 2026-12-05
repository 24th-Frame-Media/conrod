import { useEffect, useState } from 'react';
import { engine } from '../lib/api';
import { clampWorkers, WORKER_POOLS } from '../lib/scan.mjs';
import type { Settings, WorkerLimits } from '../lib/types';
import type { Runner } from '../state/hooks';
import { t } from '../lib/i18n.mjs';

import { tx } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';
type PoolId = 'cull' | 'detect' | 'preview' | 'identify';

export type LocalConcurrency = {
  visible?: boolean;
  seats?: {
    decision: number;
    vision: number;
    decisionKey: string;
    visionKey: string;
  };
};

/** Worker counts per pool, within the engine's own limits. Saved at once; a pool is sized when a scan starts. */
export function WorkerPanel({
  run,
  onSaved,
  scanning,
  concurrency,
}: {
  run: Runner;
  onSaved: (s: Settings) => void;
  scanning: boolean;
  concurrency?: LocalConcurrency | null;
}) {
  const [limits, setLimits] = useState<WorkerLimits | null>(null);
  const [seats, setSeats] = useState<{ decision: number; vision: number }>({
    decision: concurrency?.seats?.decision ?? 1,
    vision: concurrency?.seats?.vision ?? 2,
  });

  useEffect(() => {
    let live = true;
    void run(async () => {
      const l = await engine.workerLimits();
      if (live) setLimits(l);
    });
    return () => { live = false; };
  }, [run]);

  const seatDecision = concurrency?.seats?.decision;
  const seatVision = concurrency?.seats?.vision;
  useEffect(() => {
    if (seatDecision == null && seatVision == null) return;
    setSeats((prev) => ({
      decision: seatDecision ?? prev.decision,
      vision: seatVision ?? prev.vision,
    }));
  }, [seatDecision, seatVision]);

  if (!limits) return null;

  const set = (key: string, pool: PoolId, value: number) => {
    const limit = limits[pool];
    const next = clampWorkers(value, limit);
    if (next === limit.current) return;
    setLimits({ ...limits, [pool]: { ...limit, current: next } });
    void run(async () => { onSaved(await engine.saveSettings({ [key]: next })); });
  };

  const maxIdentify = Math.max(1, limits.identify.max);
  const seatLimit = (current: number, fallback: number) => ({
    ...limits.identify,
    min: 1,
    max: maxIdentify,
    current,
    default: fallback,
  });
  const setSeat = (field: 'decision' | 'vision', key: string, value: number) => {
    const fallback = field === 'decision' ? 1 : 2;
    const cur = clampWorkers(seats[field], seatLimit(seats[field], fallback));
    const next = clampWorkers(value, seatLimit(cur, fallback));
    if (next === cur) return;
    setSeats((prev) => ({ ...prev, [field]: next }));
    void run(async () => { onSaved(await engine.saveSettings({ [key]: next })); });
  };

  const bothLocal = Boolean(concurrency?.visible && concurrency?.seats);
  const pools = bothLocal ? WORKER_POOLS.filter((p) => p.id !== 'identify') : WORKER_POOLS;
  const localRows = bothLocal
    ? [
        {
          id: 'decision' as const,
          key: concurrency?.seats?.decisionKey ?? 'identify_decision_workers',
          label: tx('Decision'),
          hint: tx('Decision model queue'),
          defaultCount: 1,
          current: clampWorkers(seats.decision, seatLimit(seats.decision, 1)),
        },
        {
          id: 'vision' as const,
          key: concurrency?.seats?.visionKey ?? 'identify_vision_workers',
          label: tx('Vision'),
          hint: tx('Vision model workers'),
          defaultCount: 2,
          current: clampWorkers(seats.vision, seatLimit(seats.vision, 2)),
        },
      ]
    : [];

  const later = WORKER_POOLS.some((p) => !limits[p.id as PoolId].live);
  return (
    <div className="rail-card worker-panel">
      <h4>{t("Workers")}</h4>
      <p className="muted">{later ? (scanning ? t("Applies next scan. This one keeps the pools it started with.") : t("Applies to the next scan.")) : t("Changes apply right away.")} {' '}{t('{n} cores', { n: limits.cores })}.</p>
      <ul>
        {pools.map((p) => {
          const poolId = p.id as PoolId;
          const l = limits[poolId];
          return (
            <li key={p.id}>
              <span className="wp-name"><b>{t(p.label)}</b><small className="muted">{l.hint ? engineText(l.hint) : t(p.hint)}</small></span>
              <span className="wp-step">
                <button className="ghost small" aria-label={t('Fewer {pool} workers', { pool: t(p.label).toLowerCase() })} disabled={l.current <= l.min} onClick={() => set(p.key, poolId, l.current - 1)}>−</button>
                <span className="mono wp-n" aria-live="polite" title={t('{min}–{max}, default {default}', { min: l.min, max: l.max, default: l.default })}>{l.current}</span>
                <button className="ghost small" aria-label={t('More {pool} workers', { pool: t(p.label).toLowerCase() })} disabled={l.current >= l.max} onClick={() => set(p.key, poolId, l.current + 1)}>+</button>
              </span>
            </li>
          );
        })}
        {localRows.map((row) => (
          <li key={row.id}>
            <span className="wp-name"><b>{t(row.label)}</b><small className="muted">{t(row.hint)}</small></span>
            <span className="wp-step">
              <button className="ghost small" aria-label={t('Fewer {pool} workers', { pool: t(row.label).toLowerCase() })} disabled={row.current <= 1} onClick={() => setSeat(row.id, row.key, row.current - 1)}>−</button>
              <span className="mono wp-n" aria-live="polite" title={t('1–{max}, default {default}', { max: maxIdentify, default: row.defaultCount })}>{row.current}</span>
              <button className="ghost small" aria-label={t('More {pool} workers', { pool: t(row.label).toLowerCase() })} disabled={row.current >= maxIdentify} onClick={() => setSeat(row.id, row.key, row.current + 1)}>+</button>
            </span>
          </li>
        ))}
      </ul>
    </div>
  );
}
