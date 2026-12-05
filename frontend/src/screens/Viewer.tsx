import { useState, useEffect, useRef } from 'react';
import { asset } from '../lib/api';
import { zoomKeyIgnored } from '../lib/hotkeyScope.mjs';
import { filename } from '../lib/review';
import type { ReviewModel } from '../state/useReview';
import { usePreview, usePrefetchPreviews, type Runner } from '../state/hooks';
import { ZoomImage, type ZoomImageHandle } from '../components/ZoomImage';
import type { DetectionState } from '../components/Inspector';
import { Icon } from '../components/basics';
import { useIdle } from '../state/useIdle';
import { t, tx } from '../lib/i18n.mjs';

type Props = {
  rv: ReviewModel;
  run: Runner;
  showBoxes: boolean;
  onToggleBoxes: () => void;
  /** A step along the navigation Review owns (±1, or ±Infinity for the first and last frame of the burst), and where the frame sits. */
  onStep: (delta: number) => void;
  onClose: () => void;
  position: string;
  detection: DetectionState;
};

/** The full frame: an edge-to-edge stage with floating zoom and outline pills, arrows on hover and a caption. Everything else is in the inspector. */
export function Viewer({ rv, run, showBoxes, onToggleBoxes, onStep, onClose, position, detection }: Props) {
  const { frame, facts } = rv;
  const preview = usePreview(frame?.id ?? null, run);
  // Warm the frames the arrows will reach next, so a step lands on a ready preview instead of a blank stage.
  usePrefetchPreviews(rv.frames, frame?.id ?? null);
  const zoomImgRef = useRef<ZoomImageHandle>(null);
  const { idle, wake } = useIdle(2000);

  // Keyboard shortcuts: L toggles box labels, O the outlines, Space/Z 1:1 zoom, +/- zoom, F the detected box, Home/End the burst's ends.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      // A field, a select or a focused button keeps its own keys (Space presses the button).
      if (zoomKeyIgnored(e.target, e.key)) return;
      if (e.ctrlKey || e.metaKey || e.altKey) return;
      if (e.key === 'l' || e.key === 'L') {
        e.preventDefault();
        zoomImgRef.current?.toggleLabels();
      } else if (e.key === 'o' || e.key === 'O') {
        e.preventDefault();
        onToggleBoxes();
      } else if (e.key === 'z' || e.key === 'Z' || e.key === ' ') {
        e.preventDefault();
        zoomImgRef.current?.toggleZoom();
      } else if (e.key === '+' || e.key === '=') {
        e.preventDefault();
        zoomImgRef.current?.zoomIn();
      } else if (e.key === '-' || e.key === '_') {
        e.preventDefault();
        zoomImgRef.current?.zoomOut();
      } else if (e.key === 'f' || e.key === 'F') {
        e.preventDefault();
        zoomImgRef.current?.cycleBoxFocus();
      } else if (e.key === 'Home') {
        e.preventDefault();
        onStep(Number.NEGATIVE_INFINITY);
      } else if (e.key === 'End') {
        e.preventDefault();
        onStep(Number.POSITIVE_INFINITY);
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onToggleBoxes, onStep]);

  if (!frame) return null;
  const dets = facts.get(frame.id)?.dets ?? [];
  const fact = facts.get(frame.id);
  const rejected = Boolean(frame.rejected || fact?.cull);
  const kept = rv.keepers.has(frame.id);

  return (
    <div className={`loupe${idle ? ' idle' : ''}${rejected ? ' rejected' : kept ? ' keeper' : ''}`} onPointerMove={wake} onPointerDown={wake}>
      <div className="frame-stage-big">
        <ZoomImage
          ref={zoomImgRef}
          frame={frame}
          dets={dets}
          src={asset(preview)}
          alt={filename(frame.path)}
          showBoxes={showBoxes}
          onToggleBoxes={onToggleBoxes}
          selectedDetId={detection.selectedId}
          hoveredDetId={detection.hoveredId}
          onSelectDet={detection.onSelect}
          onHoverDet={detection.onHover}
          categoryFilter={detection.categoryFilter}
        />
        <button type="button" className="loupe-close" onClick={onClose} title={t('Back to the grid (G)')} aria-label={t('Back to the grid')}>
          {t('Grid')}<kbd>G</kbd>
        </button>
        {(rejected || kept) && (
          <span className={`loupe-state ${rejected ? 'rejected' : 'keeper'}`} title={rejected ? t(fact?.cullDetail ?? tx('Rejected')) : t('Keeper')}>
            <Icon name={rejected ? 'x' : 'check'} size={13} />{rejected ? t("Rejected") : t("Keeper")}
          </span>
        )}
        <button type="button" className="frame-step previous" title={t("Previous frame (←)")} aria-label={t("Previous frame")} onClick={() => onStep(-1)}>
          <Icon name="chevLeft" size={20} />
        </button>
        <button type="button" className="frame-step following" title={t("Next frame (→)")} aria-label={t("Next frame")} onClick={() => onStep(1)}>
          <Icon name="chevRight" size={20} />
        </button>
        <p id="frame-caption" className="loupe-caption mono selectable" title={frame.path}>{[filename(frame.path), position].filter(Boolean).join(' · ')}</p>
      </div>
    </div>
  );
}
