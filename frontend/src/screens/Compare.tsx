import { useEffect, useRef, useState } from 'react';
import { StarControl } from '../components/Stars';
import { Icon } from '../components/basics';
import { asset } from '../lib/api';
import { zoomKeyIgnored } from '../lib/hotkeyScope.mjs';
import { PANE_COUNTS, keeperState, paneState } from '../lib/comparePanes.mjs';
import { filename, frameStars, frameExcluded } from '../lib/review';
import type { ReviewModel } from '../state/useReview';
import { usePreview, usePrefetchPreviews, type Runner } from '../state/hooks';
import { ZoomImage, type ZoomImageHandle } from '../components/ZoomImage';
import type { Frame } from '../lib/types';
import { t } from '../lib/i18n.mjs';

type View = { scale: number; x: number; y: number };

type Props = {
  rv: ReviewModel; run: Runner; showBoxes: boolean; onToggleBoxes: () => void;
  /** One frame per pane, left to right; null is an empty slot (a two-up with nothing to compare against). */
  panes: (Frame | null)[];
  /** The pane the inspector, the keys and the arrows follow. */
  focus: number; onFocus: (pane: number) => void;
  /** How many photos to compare: 1, 2 or 4. */
  count: number; onCount: (count: number) => void;
  onClose: () => void;
};

function Pane({ frame, run, rv, showBoxes, onToggleBoxes, active, onActivate, zoomRef, linked, onView }: {
  frame: Frame | null; run: Runner; rv: ReviewModel; showBoxes: boolean; onToggleBoxes: () => void;
  active: boolean; onActivate: () => void; zoomRef: (handle: ZoomImageHandle | null) => void;
  linked: View; onView: (view: View) => void;
}) {
  const preview = usePreview(frame?.id ?? null, run);
  const dets = frame ? rv.facts.get(frame.id)?.dets ?? [] : [];
  const stars = frame ? frameStars(frame) : 0;
  const excluded = frame ? frameExcluded(frame, dets) : false;
  const suggested = frame ? rv.keepers.has(frame.id) : false;
  const state = keeperState(frame, { excluded, suggested });
  const words = paneState(frame, excluded, suggested);
  return (
    <div className={`compare-pane${active ? ' active' : ''}${frame?.picked ? ' keeper' : ''}${state === 'rejected' ? ' rejected' : ''}`} onClick={onActivate}>
      {frame ? (
        <>
          <div className="frame-stage-big">
            <ZoomImage ref={zoomRef} frame={frame} dets={dets} src={asset(preview)} alt={filename(frame.path)} showBoxes={showBoxes} onToggleBoxes={onToggleBoxes}
              compact linked={linked} onViewChange={onView} />
          </div>
          <div className="compare-pane-foot">
            <span className="mono muted selectable" title={frame.path}>{filename(frame.path)}</span>
            <span className={`pane-state ${state}`}>{frame.picked ? <Icon name="check" size={12} /> : null}{words}</span>
            <span className="spacer" />
            <StarControl value={stars} onChange={(n) => void rv.mark({ stars: n }, frame.id)} />
          </div>
        </>
      ) : (
        <div className="empty muted">{t("No next frame or burst pick to compare against")}</div>
      )}
    </div>
  );
}

/** Compare 1, 2 or 4 photos of a burst with one linked zoom. The focused pane has the frame; the inspector and the keys follow it. */
export function Compare({ rv, run, showBoxes, onToggleBoxes, panes, focus, onFocus, count, onCount, onClose }: Props) {
  const zooms = useRef<(ZoomImageHandle | null)[]>([]);
  const [linked, setLinked] = useState<View>({ scale: 1, x: 0, y: 0 });
  // Panes report every change; only a real difference moves the others, so two panes never ping-pong.
  const onView = (view: View) => setLinked((prev) => (prev.scale === view.scale && prev.x === view.x && prev.y === view.y ? prev : view));
  const focused = () => zooms.current[focus] ?? zooms.current.find(Boolean) ?? null;
  const labelsOn = useRef(true);

  // The focused frame and the other panes are on screen; the frames after them are one arrow away.
  usePrefetchPreviews(rv.frames, panes[focus]?.id ?? null, panes.map((pane) => pane?.id ?? null));

  // One zoom for all: an action on the focused pane reaches the others through the link. Labels and the box focus replay on every pane.
  const every = (fn: (z: ZoomImageHandle) => void) => zooms.current.forEach((z) => z && fn(z));
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // A field, a select or a focused button keeps its own keys (Space presses the button).
      if (zoomKeyIgnored(e.target, e.key)) return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      const k = e.key.toLowerCase();
      if (k === 'z' || k === ' ') { e.preventDefault(); focused()?.toggleZoom(); }
      else if (k === '+' || k === '=') { e.preventDefault(); focused()?.zoomIn(); }
      else if (k === '-' || k === '_') { e.preventDefault(); focused()?.zoomOut(); }
      else if (k === 'l') { e.preventDefault(); every((z) => z.toggleLabels()); }
      else if (k === 'o') { e.preventDefault(); onToggleBoxes(); }
      else if (k === 'f') { e.preventDefault(); every((z) => z.cycleBoxFocus()); }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  });
  void labelsOn;

  // Four-up is honest about a short burst: show the panes there are and say how many frames it has.
  const shortBurst = count >= 4 && panes.length < 4 ? Math.max(1, panes.length) : 0;
  const shortNote = shortBurst === 1
    ? t('This burst has one frame; four-up needs four.')
    : t('This burst has {frames} frames; four-up needs four.', { frames: shortBurst });

  return (
    <div className="compare">
      <div className={`compare-view panes-${Math.max(1, panes.length)}`}>
        {panes.map((frame, i) => (
          <Pane key={i} frame={frame} run={run} rv={rv} showBoxes={showBoxes} onToggleBoxes={onToggleBoxes} active={focus === i} onActivate={() => onFocus(i)}
            zoomRef={(handle) => { zooms.current[i] = handle; }} linked={linked} onView={onView} />
        ))}
      </div>
      {shortBurst > 0 && <div className="compare-note muted">{shortNote}</div>}
      <div className="zoom-tools compare-tools" role="group" aria-label={t("Compare zoom")}>
        <div className="zoom-presets">
          <button type="button" title={t("Fit to view (Space / Z)")} onClick={() => focused()?.fit()}>{t("Fit")}</button>
          <button type="button" title={t("100% on every photo")} onClick={() => focused()?.oneToOne()}>1:1</button>
        </div>
        <div className="zoom-divider" />
        <div className="zoom-stepper">
          <button type="button" title={t("Zoom out (−)")} aria-label={t("Zoom out")} onClick={() => focused()?.zoomOut()}>−</button>
          <button type="button" title={t("Zoom in (+)")} aria-label={t("Zoom in")} onClick={() => focused()?.zoomIn()}>+</button>
        </div>
        <div className="zoom-divider" />
        <span className="compare-linked" title={t("Zoom and pan move every photo together")}>{t("Linked")}</span>
        <div className="zoom-presets" role="group" aria-label={t("Photos to compare")}>
          {PANE_COUNTS.map((n) => (
            <button key={n} type="button" className={count === n ? 'active' : ''} aria-pressed={count === n} title={n === 1 ? t('One photo') : t('{photos} photos side by side', { photos: n })} onClick={() => onCount(n)}>{n}</button>
          ))}
        </div>
      </div>
      <button className="ghost small compare-close" onClick={onClose}>{t('Close')} <kbd>Esc</kbd></button>
    </div>
  );
}
