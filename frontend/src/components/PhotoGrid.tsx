import { memo, useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react';
import { asset } from '../lib/api';
import { endWord, filename, type FrameFacts } from '../lib/review';
import type { Frame, MarkValues } from '../lib/types';
import { KeeperMark, RankBadge, StarPill } from './Stars';
import { LoadableImage } from './Media';
import { Icon } from './basics';
import { DecisionPill } from './DecisionPill';
import { FrameChips } from './FrameChips';
import { t } from '../lib/i18n.mjs';

const GAP = 16, MIN_W = 190, BODY_H = 64, PAD = 16;

type CardModifiers = { shift?: boolean; meta?: boolean; ctrl?: boolean };
type CardProps = {
  checked?: boolean; onToggle?: (id: number, mods?: CardModifiers) => void;
  /** Selection mode: a plain click toggles instead of only moving the focused card. */
  selecting?: boolean;
  frame: Frame; facts: FrameFacts | undefined; rank?: number; selected: boolean; keeper: boolean;
  /** The frame is alone in its burst: drawn as a plain frame, with no keeper mark or burst chrome. */
  single?: boolean;
  /** Frames in the burst when this frame is the engine's unaccepted suggestion. */
  suggestion?: number;
  left: number; top: number; width: number; height: number;
  /** Just moved here by a decision: a brief highlight, never a permanent mark. */
  flash?: boolean;
  onSelect: (id: number) => void; onOpen: () => void; onReject: (id: number, rejected: boolean) => void;
  onPick?: (id: number) => void;
  onDecide?: (id: number, values: MarkValues) => void;
};

/** A card's keeper, its suggestion, and the green "Suggested" pill that accepts it in one click. */
const Card = memo(function Card({ frame, facts, rank, selected, keeper, single, suggestion, left, top, width, height, flash, onSelect, onOpen, onReject, onPick, onDecide, checked, onToggle, selecting }: CardProps) {
  const suggested = !single && keeper && !frame.picked && !frame.rejected && !facts?.cull;
  const out = Boolean(frame.rejected || facts?.cull);
  // One state class, never both: a rejection wins over the engine's cull, and neither stacks with the other.
  const cls = ['card', selected && 'selected current', checked && 'checked', frame.rejected ? 'rejected' : facts?.cull && 'culled', frame.picked && !out && 'picked', suggested && 'suggested', flash && 'flash']
    .filter(Boolean).join(' ');
  return (
    <div className={cls} style={{ left, top, width, height }} role="option" aria-selected={selected}
      onClick={(e) => {
        const modified = e.shiftKey || e.metaKey || e.ctrlKey;
        onSelect(frame.id);
        if (selecting || modified) onToggle?.(frame.id, { shift: e.shiftKey, meta: e.metaKey, ctrl: e.ctrlKey });
      }} onDoubleClick={onOpen}>
      <div className="frame-box">
        {onToggle && <input className={`select-box${checked ? ' on' : ''}`} type="checkbox" aria-label={t('Select {file}', { file: filename(frame.path) })}
          checked={Boolean(checked)} onClick={(e) => e.stopPropagation()}
          onChange={(e) => {
            const native = e.nativeEvent as MouseEvent;
            onToggle(frame.id, { shift: native.shiftKey, meta: native.metaKey, ctrl: native.ctrlKey });
          }} />}
        <LoadableImage className="thumb" loading="lazy" decoding="async" draggable={false} src={asset(frame.thumb_path)} alt={filename(frame.path)} />
        <DecisionPill frame={frame} onDecide={(values) => onDecide?.(frame.id, values)} />
        <StarPill frame={frame} />
        {facts?.panned && <span className="focus panning" title={t("Subject sharp against a blurred background. Kept, never auto-culled")}>{t("panned")}</span>}
        {facts?.sharpEnd && <span className="focus panning" title={t('Sharp at the {end} end, softer at the other: the subject turning through the pan. A look, not a fault', { end: endWord(facts.sharpEnd) })}>{t('{end} end sharp', { end: endWord(facts.sharpEnd) })}</span>}
        {suggested ? (
          <button type="button" className="suggest"
            aria-label={t("Keep this frame, the suggested keeper of its burst")}
            title={t('Suggested keeper: the engine ranks this frame best of {frames} frames in its burst. Click to keep it (or press P).', { frames: suggestion ?? t('its') })}
            onClick={(e) => { e.stopPropagation(); onPick?.(frame.id); }}>
            <KeeperMark inline /><span>{t("Suggested")}</span>
          </button>
        ) : keeper && !single && !frame.picked && !out ? (
          <KeeperMark label={frame.picked ? t('Keeper, picked by you') : t('Keeper, the engine’s best of the burst')} />
        ) : null}
        {rank != null && !keeper && !single && <RankBadge rank={rank} />}
        {out && (
          <span className={`state-mark ${frame.rejected ? 'rejected' : 'culled'}`} title={facts?.cullDetail ?? facts?.cull ?? undefined}>
            <Icon name={frame.rejected ? 'x' : 'eye'} size={11} />{frame.rejected ? t("Rejected") : t("Culled")}
          </span>
        )}
        <button className="icon-btn" aria-label={facts?.cull ? t('Undo reject') : t('Reject')} title={facts?.cull ? t('Undo reject (U)') : t('Reject (X)')}
          onClick={(e) => { e.stopPropagation(); onReject(frame.id, !facts?.cull); }}><Icon name={facts?.cull ? 'undo' : 'x'} size={14} /></button>
        {frame.status !== 'done' && <span className="stack-count">{frame.status}</span>}
      </div>
      <div className="body">
        <div className="cap selectable" title={frame.path}>{filename(frame.path)}</div>
        <FrameChips facts={facts} />
      </div>
    </div>
  );
});

type Props = {
  checked?: Set<number>; onToggle?: (id: number, mods?: CardModifiers) => void;
  /** Selection mode: every card keeps its checkbox in view, and a plain click toggles it. */
  selecting?: boolean;
  frames: Frame[]; facts: Map<number, FrameFacts>; ranks?: Map<number, number>; keepers?: Set<number>;
  /** Frames alone in their burst: drawn as plain frames, with no stack keeper mark or burst rank. */
  singletons?: ReadonlySet<number>;
  /** Burst size behind each suggested keeper, by frame id (`suggestionSizes`). */
  suggestions?: Map<number, number>;
  selected: number | null; empty: ReactNode;
  /** The frame a decision just moved to: a brief highlight. */
  flashId?: number | null;
  onSelect: (id: number) => void; onOpen: () => void; onReject: (id: number, rejected: boolean) => void;
  /** Accept a suggested keeper (same as pressing P on it). */
  onPick?: (id: number) => void;
  /** Keep or cull one photo from its pill; never moves the selection. */
  onDecide?: (id: number, values: MarkValues) => void;
  /** Cards per row, so up/down can move one row. */
  onCols?: (cols: number) => void;
  /** Height of the toolbar above the scroller: "into view" starts below it, never under it. */
  chrome?: number;
  /** The narrowest a card may be, from the size slider. */
  minW?: number;
};

/** Windowed grid: only the rows in view are mounted, so a 5 000-frame album scrolls like a 50-frame one. */
export function PhotoGrid({ frames, facts, ranks, keepers, singletons, suggestions, selected, flashId, empty, onSelect, onOpen, onReject, onPick, onDecide, checked, onToggle, selecting, onCols, minW = MIN_W, chrome = 0 }: Props) {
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
  useEffect(() => { onCols?.(cols); }, [cols, onCols]);
  const width = (size.w - GAP * (cols - 1)) / cols;
  const height = Math.round((width * 2) / 3) + BODY_H + 2;
  const rowH = height + GAP;
  const rows = Math.ceil(frames.length / cols);
  const first = Math.max(0, Math.floor((top - PAD) / rowH) - 1);
  const last = Math.min(rows, Math.ceil((top + size.h) / rowH) + 1);

  // Keep the selected card in view when the selection moves, not when the list refreshes.
  const layout = useRef({ frames, cols, rowH, chrome });
  useEffect(() => { layout.current = { frames, cols, rowH, chrome }; });
  useEffect(() => {
    const { frames: list, cols: c, rowH: h, chrome: chromeH } = layout.current;
    const i = list.findIndex((f) => f.id === selected);
    const el = wrap.current;
    if (i < 0 || !el) return;
    const y = Math.floor(i / c) * h;
    const behavior = matchMedia('(prefers-reduced-motion: reduce)').matches ? 'auto' : 'smooth';
    if (y < el.scrollTop + chromeH) el.scrollTo({ top: Math.max(0, y - chromeH - PAD), behavior });
    else if (y + h + PAD * 2 > el.scrollTop + el.clientHeight) el.scrollTo({ top: y + h + PAD * 2 - el.clientHeight, behavior });
  }, [selected]);

  return (
    <div className={`grid-wrap${selecting ? ' selecting' : ''}`} ref={wrap} onScroll={onScroll} style={{ '--review-chrome': `${chrome}px` } as CSSProperties}>
      <div className="grid-inner" ref={inner} role="listbox" aria-label={t("Photographs")} style={{ height: Math.max(0, rows * rowH - GAP) }}>
        {frames.slice(first * cols, last * cols).map((f, n) => {
          const i = first * cols + n;
          return (
            <Card checked={checked?.has(f.id)} onToggle={onToggle} selecting={selecting} key={f.id} frame={f} facts={facts.get(f.id)} rank={ranks?.get(f.id)} keeper={Boolean(keepers?.has(f.id))} single={singletons?.has(f.id)} suggestion={suggestions?.get(f.id)} selected={selected === f.id} flash={flashId === f.id}
              left={(i % cols) * (width + GAP)} top={Math.floor(i / cols) * rowH} width={width} height={height}
              onSelect={onSelect} onOpen={onOpen} onReject={onReject} onPick={onPick} onDecide={onDecide} />
          );
        })}
      </div>
      {!frames.length && empty}
    </div>
  );
}
