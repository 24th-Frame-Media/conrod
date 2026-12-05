import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { call, engine } from '../lib/api';
import { buildFacets, buildFacts, defaultFilters, keeperIds, visibleFrames, type Filters } from '../lib/review';
import { defaultPrefs, parsePrefs, prefsKey, type Grouping } from '../lib/album.mjs';
import { nearestVisible } from '../lib/stacks.mjs';
import { atLimit, capture, record, recordBatch, redo as redoHistory, undo as undoHistory, type UndoEntry } from '../lib/undo.mjs';
import { createCullQueue } from '../lib/cullQueue.mjs';
import { useLocale } from './useLocale';
import type { Frame, MarkValues, Review } from '../lib/types';
import type { Runner } from './hooks';
import { useToast } from './toast';

const emptyReview: Review = { frames: [], detections: [] };

/** One frame's local values after a mark, without waiting for a reload. */
const patchReview = (r: Review, id: number, values: MarkValues): Review => ({
  ...r,
  detections: r.detections.map((d) => d.image_id !== id ? d : {
    ...d,
    ...('stars' in values ? { stars: values.stars ?? null } : {}),
    ...('rejected' in values ? { rejected: values.rejected ? 1 : 0, ...(!values.rejected ? { cull_reason: null } : {}) } : {}),
  }),
  frames: r.frames.map((f) => (f.id !== id ? f : {
    ...f,
    ...('stars' in values ? { manual_stars: values.stars ?? null } : {}),
    ...('rejected' in values ? { rejected: values.rejected ? 1 : 0, ...(values.rejected ? { picked: 0 } : {}) } : {}),
    ...('picked' in values ? { picked: values.picked ? 1 : 0, ...(values.picked ? { rejected: 0 } : {}) } : {}),
  })),
});

const loadPrefs = (jobId: number | null) => {
  if (jobId == null) return defaultPrefs;
  try { return parsePrefs(localStorage.getItem(prefsKey(jobId))); } catch { return defaultPrefs; }
};
const filtersFor = (jobId: number | null): Filters => {
  const { view, sort, minStars } = loadPrefs(jobId);
  return { ...defaultFilters, view, sort, minStars };
};

/**
 * One album's frames and detections, the selection inside them, and the toolbar that narrows them.
 * Grouping, sort and filter are remembered per album, so a trip to the library and back changes nothing.
 */
export function useReview(jobId: number | null, run: Runner) {
  const [review, setReview] = useState<Review>(emptyReview);
  /** The newest payload, including optimistic patches, for key presses that land before React renders. */
  const reviewRef = useRef(review);
  reviewRef.current = review;
  /** True while the album's first payload is in flight, so an empty grid can say it is loading, not empty. */
  const [loading, setLoading] = useState(jobId != null);
  const [selected, setSelectedState] = useState<number | null>(null);
  /** The selection current at keydown: a press must never act on the frame of the previous render. */
  const selectedRef = useRef<number | null>(null);
  const select = useCallback((id: number | null) => { selectedRef.current = id; setSelectedState(id); }, []);
  /** How many decisions have aged out of the undo history, so the screen can say the limit was reached once. */
  const [undoLimitHit, setUndoLimitHit] = useState(0);
  const toast = useToast();
  const [filters, setFilters] = useState<Filters>(() => filtersFor(jobId));
  const [grouping, setGrouping] = useState<Grouping>(() => loadPrefs(jobId).grouping);
  /** The frame a stack was opened on; the open stack is whichever one holds it now, so regrouping cannot close it. */
  const [expanded, setExpanded] = useState<number | null>(null);
  const [viewJob, setViewJob] = useState(jobId);
  const current = useRef(jobId);
  useEffect(() => { current.current = jobId; });

  if (viewJob !== jobId) {
    setViewJob(jobId);
    setFilters(filtersFor(jobId));
    setGrouping(loadPrefs(jobId).grouping);
    setReview(emptyReview); reviewRef.current = emptyReview;
    selectedRef.current = null; setSelectedState(null); setExpanded(null); setLoading(jobId != null);
  }

  useEffect(() => {
    if (jobId == null) return;
    try { localStorage.setItem(prefsKey(jobId), JSON.stringify({ grouping, view: filters.view, sort: filters.sort, minStars: filters.minStars })); } catch { /* not persisted */ }
  }, [jobId, grouping, filters.view, filters.sort, filters.minStars]);

  const refresh = useCallback(async () => {
    if (jobId == null) return;
    setLoading(true);
    try {
      const r = await engine.review(jobId);
      if (current.current !== jobId) return; // the album changed while this was in flight
      reviewRef.current = r;
      setReview(r);
    } finally {
      if (current.current === jobId) setLoading(false);
    }
  }, [jobId]);

  useEffect(() => {
    if (jobId != null) void run(async () => { await refresh(); await call('filling', {jobId}); });
  }, [jobId, refresh, run]);

  // The facts carry the frame's plain-language notes, so a language switch rebuilds them.
  const locale = useLocale();
  const facts = useMemo(() => buildFacts(review), [review, locale]);
  const facets = useMemo(() => buildFacets(review.frames, facts), [review.frames, facts]);
  /** Every burst's keeper: manual picks if any, else the engine's pick. Always over the whole album. */
  const keepers = useMemo(() => keeperIds(review.frames, facts), [review.frames, facts]);
  /** The colour Conrod writes on keepers (a setting), so the colour-label filter can count them. App sets it. */
  const [pickLabel, setPickLabel] = useState<string | null>(null);
  const frames = useMemo(() => visibleFrames(review.frames, facts, filters, keepers, pickLabel), [review.frames, facts, filters, keepers, pickLabel]);
  const frame: Frame | null = useMemo(() => review.frames.find((f) => f.id === selected) ?? null, [review.frames, selected]);
  const patchFilters = useCallback((patch: Partial<Filters>) => setFilters((f) => ({ ...f, ...patch })), []);

  // A filter that hides the selection moves it to the nearest frame still on screen, never back to the first frame.
  const previous = useRef<number[]>([]);
  useEffect(() => {
    const visible = new Set(frames.map((f) => f.id));
    const before = previous.current;
    previous.current = frames.map((f) => f.id);
    const id = selectedRef.current;
    if (id != null && visible.has(id)) return;
    select(id != null ? nearestVisible(before, visible, id) ?? frames[0]?.id ?? null : frames[0]?.id ?? null);
  }, [frames, select]);

  const step = useCallback((delta: number) => {
    if (!frames.length) { select(null); return; }
    const currentId = selectedRef.current;
    const currentIndex = frames.findIndex((f) => f.id === currentId);
    const origin = currentIndex < 0 ? (delta < 0 ? frames.length : -1) : currentIndex;
    const index = Math.max(0, Math.min(frames.length - 1, origin + delta));
    select(frames[index]?.id ?? currentId);
  }, [frames, select]);

  /** The changes this visit can step back through, newest last; a new mark clears the redo side. */
  const past = useRef<UndoEntry[]>([]);
  const future = useRef<UndoEntry[]>([]);
  /** Engine writes run in the background, one at a time: a press never waits for the last save to finish. */
  const saves = useRef<ReturnType<typeof createCullQueue> | null>(null);
  const refreshNow = useRef(refresh);
  refreshNow.current = refresh;
  if (!saves.current) {
    saves.current = createCullQueue({
      save: async (id, values) => { await engine.mark(id, values); },
      // The engine refused a write: reload its truth rather than keep an optimistic value it never stored.
      onError: (error) => { toast(String(error), { tone: 'error' }); void refreshNow.current(); },
    });
  }
  /**
   * Apply a whole change list locally at once, then store it in the background. The grid and the cursor are
   * truthful immediately; a second press sees the first decision even if its engine call is still in flight.
   */
  const applyMany = useCallback((changes: { id: number; values: MarkValues }[]) => {
    if (!changes.length) return;
    const patched = changes.reduce((next, change) => patchReview(next, change.id, change.values), reviewRef.current);
    reviewRef.current = patched;
    setReview(patched);
    for (const change of changes) void saves.current!.enqueue(change.id, change.values);
  }, []);
  const groupSeq = useRef(0);

  /**
   * One undo step for any number of frames. The previous state of each frame is captured here, because the engine's
   * per-photo `mark` has no batch endpoint; undo replays every captured restore in one go.
   */
  const markMany = useCallback((changes: { id: number; values: MarkValues }[]) => {
    if (loading || !changes.length) return Promise.resolve(undefined);
    // At the cap the oldest decision stops being undoable; say so once instead of letting undo go quiet.
    if (atLimit(past.current)) setUndoLimitHit((n) => n + 1);
    const entries = changes.map((change) => ({
      id: change.id,
      restore: capture(reviewRef.current.frames.find((f) => f.id === change.id) ?? null, change.values),
      after: change.values,
    }));
    groupSeq.current += 1;
    past.current = recordBatch(past.current, entries, { id: entries[0].id, group: `batch-${groupSeq.current}` });
    future.current = [];
    return applyMany(changes);
  }, [loading, applyMany]);

  /**
   * A bulk edit from the selection bar: one undo step for the whole batch, patched
   * optimistically, then one mark per frame in parallel. Frames that fail are put
   * back and returned to the caller, which shows one toast for the batch.
   */
  const markBatch = useCallback(async (changes: { id: number; values: MarkValues }[]) => {
    if (loading || !changes.length) return [] as number[];
    const entries = changes.map((change) => ({
      id: change.id,
      restore: capture(reviewRef.current.frames.find((f) => f.id === change.id) ?? null, change.values),
      after: change.values,
    }));
    groupSeq.current += 1;
    if (atLimit(past.current)) setUndoLimitHit((n) => n + 1);
    past.current = recordBatch(past.current, entries, { id: entries[0].id, group: `bulk-${groupSeq.current}` });
    future.current = [];
    const optimistic = changes.reduce((next, change) => patchReview(next, change.id, change.values), reviewRef.current);
    reviewRef.current = optimistic;
    setReview(optimistic);
    const results = await Promise.allSettled(changes.map(async (change) => engine.mark(change.id, change.values)));
    const failed = changes.filter((_change, i) => results[i].status === 'rejected');
    if (failed.length) {
      const restore = new Map(entries.map((entry) => [entry.id, entry.restore]));
      const back = failed.reduce((next, change) => patchReview(next, change.id, restore.get(change.id) ?? {}), reviewRef.current);
      reviewRef.current = back;
      setReview(back);
      // Nothing landed: do not leave an undo step that would do nothing.
      if (failed.length === changes.length) past.current = past.current.slice(0, -1);
    }
    return failed.map((change) => change.id);
  }, [loading]);

  const mark = useCallback((values: MarkValues, id: number) => {
    return markMany([{ id, values }]);
  }, [markMany]);

  /** Undo one decision (a single mark or a whole stack action); returns the frame the view can go back to. */
  const undo = useCallback((): number | null => {
    const step = undoHistory(past.current, future.current);
    if (!step) return null;
    ({ past: past.current, future: future.current } = step);
    void applyMany(step.entry.changes.map((change) => ({ id: change.id, values: change.restore })));
    return step.entry.id;
  }, [applyMany]);

  const redo = useCallback((): number | null => {
    const step = redoHistory(past.current, future.current);
    if (!step) return null;
    ({ past: past.current, future: future.current } = step);
    void applyMany(step.entry.changes.map((change) => ({ id: change.id, values: change.after })));
    return step.entry.id;
  }, [applyMany]);

  /** The frame focused right now, even if the last render still shows an older one. */
  const frameNow = useCallback((): Frame | null => {
    const id = selectedRef.current;
    return id == null ? null : reviewRef.current.frames.find((f) => f.id === id) ?? null;
  }, []);

  return {
    review, refresh, loading, pickLabel, setPickLabel, selected, setSelected: select, selectedNow: () => selectedRef.current, frameNow,
    filters, patchFilters, grouping, setGrouping, expanded, setExpanded, facts, facets, keepers, frames, frame, step, mark, markMany, markBatch, undo, redo, undoLimitHit,
  };
}
export type ReviewModel = ReturnType<typeof useReview>;
