import { memo, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { asset } from '../lib/api';
import { isSingleton, scrollTopFor, stackLayout, visibleRows, type Stack } from '../lib/stacks.mjs';
import { endWord, filename, frameStars, type FrameFacts } from '../lib/review';
import { lowStarBadge } from '../lib/decisions.mjs';
import type { Frame, MarkValues } from '../lib/types';
import { BurstFilmstrip } from './BurstFilmstrip';
import { DecisionPill } from './DecisionPill';
import { FrameChips } from './FrameChips';
import { Icon } from './basics';
import { LoadableImage } from './Media';
import { KeeperMark, StarPill } from './Stars';
import { t, tx } from '../lib/i18n.mjs';

export type StackView = Stack<Frame> & { title: string; subtitle: string; photoWord?: string; ranks?: Map<number, number> };

const PAD = 16, GAP = 16, MIN_W = 230, LAYER_INSET = 8, CAPTION_H = 38;
/** Tall enough for the strip's action row, its composition chips (up to three labels plus the cleanest-background marker). */
const EXPANDED_H = 320;

type CardProps = {
  stack: StackView; selected: boolean; open: boolean;
  /** Frames in the burst when its lead is the engine's unaccepted suggestion. */
  suggestion?: number;
  /** The burst's size and best stars when no frame in it is worth keeping. */
  soft?: { size: number; best: number };
  /** What the card knows about its lead frame (chips, panning, the cull reason). */
  fact?: FrameFacts;
  left: number; top: number; width: number; height: number;
  /** A decision moved here: a brief highlight. */
  flash?: boolean;
  onToggle: (stack: StackView) => void;
  onPick?: (id: number) => void;
  onReject?: (id: number, rejected: boolean) => void;
  /** Keep or cull one frame from its pill. */
  onDecide?: (id: number, values: MarkValues) => void;
  /** The engine's cull (or this frame's reject), for the stack's overall tone. */
  culled: (frame: Frame) => boolean;
};

/**
 * One card of the stack grid. A real stack shows its cover, its count and the keeper it proposes; a stack holding
 * a single frame is that frame: thumbnail, stars, keep/cull pill and chips, with no stack chrome at all.
 */
const StackCard = memo(function StackCard({ stack, selected, open, suggestion, soft, fact, left, top, width, height, flash, onToggle, onPick, onReject, onDecide, culled }: CardProps) {
  const { lead } = stack;
  const count = stack.frames.length;
  const single = isSingleton(stack);
  const suggested = !single && suggestion != null && !lead.picked;
  // The card's edge says where the whole stack stands: a keeper and no undecided frame, all culled, or still mixed.
  const live = stack.frames.filter((f) => !culled(f));
  const pool = live.length ? live : stack.frames;
  const best = pool.reduce((top, f) => Math.max(top, frameStars(f)), 0);
  const lowStar = single ? null : lowStarBadge(best);
  const allCulled = stack.frames.every((f) => f.rejected || culled(f));
  const culledCount = stack.frames.filter((f) => f.rejected || culled(f)).length;
  const decided = stack.frames.every((f) => f.picked || f.rejected || culled(f));
  const tone = single ? null : allCulled ? 'culled' : decided && stack.keepers.length ? 'kept' : 'mixed';
  const toneTitle = tone === 'kept'
    ? tx('Every frame in this stack is kept or culled, and it has a keeper')
    : tone === 'culled' ? tx('Every frame in this stack is culled')
    : tx('Some frames in this stack are still undecided');
  const state = single ? (lead.rejected ? ' rejected' : fact?.cull ? ' culled' : '') : '';
  const cls = `burst-stack${single ? ' singleton' : ''}${open ? ' open' : ''}${selected ? ' selected' : ''}${suggested ? ' suggested' : ''}${state}${flash ? ' flash' : ''}${tone ? ` tone-${tone}` : ''}`;
  return (
    <article className={cls} role="listitem" aria-current={selected || undefined} title={single ? lead.path : t(toneTitle)}
      style={{ left, top, width, height }} onClick={() => onToggle(stack)}>
      <div className="burst-layers" style={single ? undefined : { '--layers': Math.min(count, 4) } as CSSProperties}>
        <LoadableImage src={asset(lead.thumb_path)} alt={single ? filename(lead.path) : stack.title} />
        {single ? (
          <>
            <DecisionPill frame={lead} onDecide={(values) => onDecide?.(lead.id, values)} />
            <StarPill frame={lead} />
            {fact?.panned && <span className="focus panning" title={t("Subject sharp against a blurred background. Kept, never auto-culled")}>{t("panned")}</span>}
            {fact?.sharpEnd && <span className="focus panning" title={t('Sharp at the {end} end, softer at the other: the subject turning through the pan. A look, not a fault', { end: endWord(fact.sharpEnd) })}>{t('{end} end sharp', { end: endWord(fact.sharpEnd) })}</span>}
            <button className="icon-btn" aria-label={fact?.cull ? t('Undo reject') : t('Reject')} title={fact?.cull ? t('Undo reject (U)') : t('Reject (X)')}
              onClick={(e) => { e.stopPropagation(); onReject?.(lead.id, !fact?.cull); }}><Icon name={fact?.cull ? 'undo' : 'x'} size={14} /></button>
            {fact?.cull && (
              <span className={`state-mark ${lead.rejected ? 'rejected' : 'culled'}`} title={fact.cullDetail ?? fact.cull}>
                <Icon name={lead.rejected ? 'x' : 'eye'} size={11} />{lead.rejected ? t("Rejected") : t("Culled")}
              </span>
            )}
            {lead.status !== 'done' && <span className="stack-count">{lead.status}</span>}
          </>
        ) : (
          <>
            <StarPill frame={lead} />
            {lowStar && <span className="low-stars" title={t('No highly rated frame in this burst (best is {best}★)', { best })}>{lowStar}</span>}
            {culledCount > 0 && culledCount < count && (
              <span className="culled-count" title={t('{culled} of {count} frames in this burst are culled. The rest are still in play.', { culled: culledCount, count })}>
                {t('Culled {culled}/{count}', { culled: culledCount, count })}
              </span>
            )}
            {count > 1 || stack.total > count ? <span className="stack-count" title={stack.total > count ? t('{count} of {total} frames match the filter', { count, total: stack.total }) : t('{count} frames', { count })}>{stack.total > count ? `${count}/${stack.total}` : count}</span> : null}
            {suggested ? (
              <button type="button" className="suggest"
                aria-label={t('Keep {stack}, the suggested keeper of its burst', { stack: stack.title })}
                title={t('Suggested keeper: the engine ranks this frame best of {frames} frames in its burst. Click to keep it.', { frames: suggestion ?? count })}
                onClick={(e) => { e.stopPropagation(); onPick?.(lead.id); }}>
                <KeeperMark inline /><span>{t("Suggested")}</span>
              </button>
            ) : soft ? (
              <span className="no-keeper" title={t('All {count} frames in this burst are soft (best {best} of 5). Nothing here is worth keeping, so no keeper is proposed.', { count: soft.size, best: soft.best })}>
                {t("No keeper")}</span>
            ) : stack.keepers.length > 0 ? (
              <KeeperMark label={lead.picked ? t('Keeper, picked by you') : t('Keeper, the engine’s best of the burst')} />
            ) : null}
          </>
        )}
      </div>
      <div className="burst-caption">
        {single ? (
          <>
            <b className="selectable" title={lead.path}>{filename(lead.path)}</b>
            <FrameChips facts={fact} />
          </>
        ) : (
          <>
            <b>{stack.title}</b>
            <span>{stack.subtitle}</span>
          </>
        )}
      </div>
    </article>
  );
});

/**
 * Shared renderer for grouped-photo grids (burst, duplicate or vehicle stacks). Windowed: only the rows near the
 * viewport are mounted, so a 3 000-frame shoot costs what a 50-frame one does. The open stack's strip sits under its row.
 */
export function StackGrid({ stacks, selectedKey, selectedId, expandedKey, keeperIds, facts, suggestions, softBursts, culled, chrome = 0, flashId, onToggle, onSelect, onOpen, onPick, onDecide, onReject, onStackAction, ariaLabel, empty, minW = MIN_W }: {
  stacks: StackView[]; selectedKey: string | null; selectedId: number | null; expandedKey: string | null; keeperIds: ReadonlySet<number>;
  /** Height of the toolbar above the scroller: "into view" starts below it, never under it. */
  chrome?: number;
  /** A frame a decision just moved to: the card holding it gets a brief highlight. */
  flashId?: number | null;
  /** What each card knows about its frames: chips, panning, the cull reason. */
  facts?: Map<number, FrameFacts>;
  suggestions?: Map<number, number>;
  softBursts?: Map<number, { size: number; best: number }>;
  culled: (frame: Frame) => boolean; onToggle: (stack: StackView) => void; onSelect: (id: number) => void; onOpen: () => void; onPick?: (id: number) => void;
  /** Keep or cull one frame from the strip's pill. */
  onDecide?: (id: number, values: MarkValues) => void;
  /** Reject or restore a lone frame from its card. */
  onReject?: (id: number, rejected: boolean) => void;
  /** The strip's two bulk buttons: keep the focused frame and cull the rest, or cull the whole stack. */
  onStackAction?: (stack: StackView, mode: 'keep' | 'cull') => void;
  ariaLabel: string; empty: ReactNode;
  /** The narrowest a card may be, from the size slider. */
  minW?: number;
}) {
  const wrap = useRef<HTMLDivElement>(null);
  const inner = useRef<HTMLDivElement>(null);
  const [size, setSize] = useState({ w: 900, h: 600 });
  const [top, setTop] = useState(0);

  // A scroll fires many times a frame; keep the latest offset in a ref and commit it once per frame.
  const pendingTop = useRef(0);
  const topFrame = useRef(0);
  const onScroll = (e: React.UIEvent<HTMLDivElement>) => {
    pendingTop.current = e.currentTarget.scrollTop;
    if (topFrame.current) return;
    topFrame.current = requestAnimationFrame(() => {
      topFrame.current = 0;
      setTop(pendingTop.current);
    });
  };
  useEffect(() => () => { if (topFrame.current) cancelAnimationFrame(topFrame.current); }, []);

  useLayoutEffect(() => {
    const measure = () => setSize({ w: inner.current!.clientWidth, h: wrap.current!.clientHeight });
    const observer = new ResizeObserver(measure);
    observer.observe(wrap.current!); observer.observe(inner.current!);
    measure();
    return () => observer.disconnect();
  }, []);

  const cols = Math.max(1, Math.floor((size.w + GAP) / (minW + GAP)));
  const width = (size.w - GAP * (cols - 1)) / cols;
  const cardH = Math.round(((width - LAYER_INSET) * 2) / 3) + 9 + CAPTION_H;
  const expandedIndex = useMemo(() => {
    if (expandedKey == null) return -1;
    const i = stacks.findIndex((s) => s.key === expandedKey);
    return i >= 0 && !isSingleton(stacks[i]) ? i : -1;
  }, [stacks, expandedKey]);
  // The drawer is as tall as its content: the tallest caption and the chip rows decide it, never a fixed guess.
  const expRef = useRef<HTMLDivElement>(null);
  const [expandedH, setExpandedH] = useState(EXPANDED_H);
  const layout = useMemo(() => stackLayout({ count: stacks.length, cols, rowH: cardH, gap: GAP, pad: PAD, expandedIndex, expandedH: expandedH }), [stacks.length, cols, cardH, expandedIndex, expandedH]);
  const [first, last] = visibleRows(layout, top, size.h);
  const showStrip = expandedIndex >= 0 && layout.expandedTop + expandedH > top - 200 && layout.expandedTop < top + size.h + 200;
  useLayoutEffect(() => {
    if (!showStrip) { setExpandedH(EXPANDED_H); return; }
    const el = expRef.current;
    if (!el) return;
    const measure = () => setExpandedH(Math.max(EXPANDED_H, Math.ceil(el.getBoundingClientRect().height)));
    const observer = new ResizeObserver(measure);
    observer.observe(el);
    measure();
    return () => observer.disconnect();
  }, [showStrip, expandedKey, size.w]);

  // Bring the focused stack into view when the focus moves, not when the list refreshes underneath it.
  const selectedIndex = useMemo(() => (selectedKey == null ? -1 : stacks.findIndex((s) => s.key === selectedKey)), [stacks, selectedKey]);
  const latest = useRef({ layout, selectedIndex, size, chrome });
  useEffect(() => { latest.current = { layout, selectedIndex, size, chrome }; });
  useEffect(() => {
    const { layout: l, selectedIndex: index, size: s, chrome: c } = latest.current;
    const el = wrap.current;
    if (index < 0 || !el) return;
    const next = scrollTopFor(l, index, el.scrollTop, s.h, PAD, c);
    if (next != null) el.scrollTo({ top: next, behavior: 'auto' });
  }, [selectedKey, expandedKey]);

  const items = stacks.slice(first * layout.cols, Math.min(stacks.length, last * layout.cols));
  const openStack = expandedIndex >= 0 ? stacks[expandedIndex] : null;
  // The open strip's own summary: manual keeps, the stack's best live stars, and whether that clears four stars.
  const openFrames = openStack?.frames ?? [];
  const openLive = openFrames.filter((f) => !culled(f));
  const openBest = (openLive.length ? openLive : openFrames).reduce((top, f) => Math.max(top, frameStars(f)), 0);
  const openLowStar = openStack ? lowStarBadge(openBest) : null;
  const openKept = openFrames.filter((f) => f.picked && !f.rejected).length;

  return (
    <div className="burst-grid" ref={wrap} onScroll={onScroll} style={{ '--review-chrome': `${chrome}px` } as CSSProperties}>
      <div className="burst-grid-inner" ref={inner} role="list" aria-label={ariaLabel} style={{ height: layout.height }}>
        {items.map((stack, n) => {
          const i = first * layout.cols + n;
          const soft = !stack.keepers.length && stack.key.startsWith('b') && stack.lead.burst_key != null ? softBursts?.get(stack.lead.burst_key) : undefined;
          return <StackCard key={stack.key} stack={stack} selected={stack.key === selectedKey} open={stack.key === expandedKey} suggestion={suggestions?.get(stack.lead.id)} soft={soft}
            fact={facts?.get(stack.lead.id)}
            left={(i % layout.cols) * (width + GAP)} top={layout.rowTop(Math.floor(i / layout.cols))} width={width} height={cardH} onToggle={onToggle} onPick={onPick} onDecide={onDecide} onReject={onReject} culled={culled} flash={flashId != null && stack.frames.some((f) => f.id === flashId)} />;
        })}
        {showStrip && openStack && (
          <div className="burst-expanded" ref={expRef} style={{ top: layout.expandedTop }}>
            <div className="burst-expanded-head">
              <b>{openStack.title} · {openStack.frames.length} {openStack.photoWord ?? 'frames'}{openStack.total > openStack.frames.length ? ` of ${openStack.total}` : ''}</b>
              {!openStack.keepers.length && openStack.lead.burst_key != null && softBursts?.get(openStack.lead.burst_key) && (
                <span className="no-keeper-note">{t('· No keeper: all {frames} frames are soft', { frames: softBursts.get(openStack.lead.burst_key)!.size })}</span>
              )}
              <span className="stack-hint">{t("In shooting order · ← → to move, Esc to close")}</span>
            </div>
            <div className="stack-actions">
              <span className={`stack-kept${openKept ? ' has' : ' none'}`} title={t('{kept} of {frames} frames in this stack are kept', { kept: openKept, frames: openFrames.length })}>{t('kept {kept} / {frames}', { kept: openKept, frames: openFrames.length })}</span>
              {openLowStar && <span className="low-stars inline" title={t('No highly rated frame in this burst (best is {best}★)', { best: openBest })}>{openLowStar}</span>}
              <button type="button" className="ghost small" title={t("Keep the focused frame and cull every other frame of this stack (B)")}
                onClick={() => onStackAction?.(openStack, 'keep')}>{t("Keep this, cull rest")}</button>
              <button type="button" className="ghost small" title={t("Cull every frame of this stack (Shift+B)")}
                onClick={() => onStackAction?.(openStack, 'cull')}>{t("Cull stack")}</button>
            </div>
            <BurstFilmstrip
              frames={openStack.frames}
              keeperIds={keeperIds}
              selectedId={selectedId}
              culled={culled}
              rankOf={(frame) => openStack.ranks?.get(frame.id)}
              composition
              onSelect={onSelect}
              onOpen={onOpen}
              onDecide={onDecide}
              itemWidth={Math.round(width - LAYER_INSET)}
            />
          </div>
        )}
      </div>
      {!stacks.length && empty}
    </div>
  );
}
