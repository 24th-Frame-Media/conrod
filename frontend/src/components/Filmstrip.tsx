import { useContext, useEffect, useRef, type CSSProperties } from 'react';
import { asset } from '../lib/api';
import { burstHead, burstWindow } from '../lib/filmstrip.mjs';
import { filename, frameStars } from '../lib/review';
import type { Stack } from '../lib/stacks.mjs';
import type { Frame } from '../lib/types';
import { Icon } from './basics';
import { LoadableImage } from './Media';
import { PanelResizer } from './PanelResizer';
import { ShellLayoutContext } from './ShellSlots';
import { t } from '../lib/i18n.mjs';

type Props = {
  /** Every burst the loupe walks, in order, and the one the current frame is in. */
  stacks: Stack<Frame>[]; index: number;
  selectedId: number | null; keeperIds: ReadonlySet<number>;
  culled: (frame: Frame) => boolean;
  onSelect: (id: number) => void;
};

/** The bottom strip of the loupe and compare: the current burst, a gap, then the bursts either side. Click a thumb to go to it. */
export function Filmstrip({ stacks, index, selectedId, keeperIds, culled, onSelect }: Props) {
  const layout = useContext(ShellLayoutContext);
  const scroller = useRef<HTMLDivElement>(null);
  const { from, to } = burstWindow(stacks.length, index);
  const here = stacks[index];
  useEffect(() => {
    const el = scroller.current, item = el?.querySelector<HTMLElement>('.film-item.selected');
    if (!el || !item) return;
    // Keep the current frame in the middle, both on open and after every arrow key: the frames either side stay in view.
    const elRect = el.getBoundingClientRect(), itemRect = item.getBoundingClientRect();
    const left = el.scrollLeft + (itemRect.left - elRect.left) - (el.clientWidth - itemRect.width) / 2;
    const max = Math.max(0, el.scrollWidth - el.clientWidth);
    el.scrollLeft = Math.max(0, Math.min(max, left));
  }, [selectedId, index, layout.stripHidden]);

  if (layout.stripHidden) {
    return (
      <button type="button" className="film-reopen" onClick={() => layout.toggle('strip')} title={t("Show the filmstrip (F6)")} aria-label={t("Show the filmstrip")}>
        <Icon name="chevron" size={12} style={{ transform: 'rotate(180deg)' }} />
      </button>
    );
  }
  return (
    <section className="film" aria-label={t("Burst filmstrip")} style={{ height: layout.stripH }}>
      <PanelResizer edge="top" size={layout.stripH} onSize={layout.setStripH} onReset={layout.resetStripH} label={t('Resize the filmstrip')} />
      <button type="button" className="film-collapse" onClick={() => layout.toggle('strip')} title={t("Hide the filmstrip (F6)")} aria-label={t("Hide the filmstrip")}>
        <Icon name="chevron" size={12} />
      </button>
      <div className="film-head">
        <span>{here ? burstHead({ burst: index + 1, frames: here.frames.length, keepers: here.frames.filter((f) => keeperIds.has(f.id)).length }) : ''}</span>
        {index + 1 < stacks.length && <span className="film-next">{t('Burst {n} ›', { n: (index + 2).toLocaleString() })}</span>}
      </div>
      <div className="film-scroll" ref={scroller}
        style={{ '--film-item': `${Math.max(56, Math.round((layout.stripH - 34) * 1.5))}px` } as CSSProperties}>
        {stacks.slice(from, to).map((stack, i) => (
          <div key={stack.key} className={`film-burst${from + i === index ? ' here' : ''}`}>
            {stack.frames.map((f) => {
              const selected = f.id === selectedId;
              const kept = keeperIds.has(f.id);
              const out = culled(f);
              return (
                <button key={f.id} type="button" className={`film-item${selected ? ' selected' : ''}${out ? ' culled' : ''}`} onClick={() => onSelect(f.id)} title={frameStars(f) ? t('{file} · {stars} stars', { file: filename(f.path), stars: frameStars(f) }) : filename(f.path)}>
                  <LoadableImage src={asset(f.thumb_path)} alt={filename(f.path)} />
                  {kept && <span className={`film-mark keep${f.picked ? ' picked' : ''}`} aria-label={t("Keeper")}><Icon name="check" size={11} /></span>}
                  {!kept && out && <span className="film-mark cull" aria-label={t("Culled")}><Icon name="x" size={11} /></span>}
                </button>
              );
            })}
          </div>
        ))}
      </div>
    </section>
  );
}
