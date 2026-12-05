import { forwardRef, useImperativeHandle, useMemo, useRef, useState, type CSSProperties } from 'react';
import { boxOf, plateBoxOf } from '../lib/review';
import { afBox } from '../lib/viewer.mjs';
import { stageRatio } from '../lib/zoom.mjs';
import { ZoomPanImage, type ZoomPanRef } from './Media';
import { getCategory, type CategoryFilter } from './DetectionsTable';
import type { Detection, Frame } from '../lib/types';
import { t } from '../lib/i18n.mjs';

export type ZoomImageHandle = {
  toggleZoom: () => void;
  zoomIn: () => void;
  zoomOut: () => void;
  toggleLabels: () => void;
  fit: () => void;
  oneToOne: () => void;
  /** Zoom to the detected subject box; repeat calls cycle vehicle -> plate -> face -> fit. */
  cycleBoxFocus: () => void;
};

type Props = {
  frame: Frame;
  dets: Detection[];
  src?: string;
  alt: string;
  showBoxes: boolean;
  onToggleBoxes: () => void;
  selectedDetId?: number | null;
  hoveredDetId?: number | null;
  onSelectDet?: (id: number | null) => void;
  onHoverDet?: (id: number | null) => void;
  categoryFilter?: CategoryFilter;
  /** Compare: hide this stage's own zoom bar and outline pills, and follow the other panes' zoom. */
  compact?: boolean;
  linked?: { scale: number; x: number; y: number } | null;
  onViewChange?: (view: { scale: number; x: number; y: number }) => void;
};

/** One zoomable/pannable photo stage with the detection-box overlay; shared by Viewer and Compare. */
export const ZoomImage = forwardRef<ZoomImageHandle, Props>(function ZoomImage(
  { frame, dets, src, alt, showBoxes, onToggleBoxes, selectedDetId = null, hoveredDetId = null, onSelectDet, onHoverDet, categoryFilter = 'all', compact = false, linked, onViewChange },
  ref,
) {
  const zoomRef = useRef<ZoomPanRef>(null);
  const [showLabels, setShowLabels] = useState(true);
  const [focusIndex, setFocusIndex] = useState<number | null>(null);
  /** The photo's own shape once the file is decoded: the stage takes it, so a tall photo is never
      cropped to a wide box. It belongs to the frame it was measured on. */
  const [shape, setShape] = useState<{ id: number; ratio: number | null }>({ id: frame.id, ratio: null });
  const photoRatio = shape.id === frame.id ? shape.ratio : null;
  const onAspect = (ratio: number | null) => setShape({ id: frame.id, ratio });

  const visibleBoxes = useMemo(() => dets.filter((d) => {
    const cat = getCategory(d);
    if (categoryFilter === 'vehicles') return cat === 'vehicle' || cat === 'plate';
    if (categoryFilter === 'animals') return cat === 'animal';
    if (categoryFilter === 'people') return cat === 'person';
    if (categoryFilter === 'landmarks') return cat === 'landmark';
    // 'all': show vehicles, animals, people, and plates; landmarks (eyes) are hidden unless selected/hovered.
    if (cat === 'landmark') return selectedDetId === d.id || hoveredDetId === d.id;
    return true;
  }), [dets, categoryFilter, selectedDetId, hoveredDetId]);

  // 1.5: vehicle -> plate (from attributes, no separate detection row) -> face, in that order.
  const focusBoxes = useMemo(() => {
    const vehicle = dets.find((d) => getCategory(d) === 'vehicle');
    const face = dets.find((d) => (d.region_type ?? '') === 'face');
    const boxes: [number, number, number, number][] = [];
    if (vehicle) { const b = boxOf(vehicle, frame); if (b) boxes.push(b); }
    if (vehicle) { const b = plateBoxOf(vehicle, frame); if (b) boxes.push(b); }
    if (face) { const b = boxOf(face, frame); if (b) boxes.push(b); }
    return boxes;
  }, [dets, frame]);

  useImperativeHandle(ref, () => ({
    toggleZoom: () => { setFocusIndex(null); zoomRef.current?.toggleZoom(); },
    zoomIn: () => zoomRef.current?.zoomIn(),
    zoomOut: () => zoomRef.current?.zoomOut(),
    toggleLabels: () => setShowLabels((v) => !v),
    fit: () => { setFocusIndex(null); zoomRef.current?.reset(); },
    oneToOne: () => { setFocusIndex(null); zoomRef.current?.zoom1to1(); },
    cycleBoxFocus: () => {
      if (!focusBoxes.length) return;
      const next = focusIndex == null ? 0 : focusIndex + 1 >= focusBoxes.length ? null : focusIndex + 1;
      setFocusIndex(next);
      if (next == null) zoomRef.current?.reset();
      else zoomRef.current?.zoomToBox(focusBoxes[next]);
    },
  }), [focusBoxes, focusIndex]);

  const ratio = photoRatio ?? stageRatio(frame.width, frame.height, 0, 0);
  const af = afBox(frame);

  // One click target for the whole photo: a press on a box selects that detection, then either way the click
  // toggles zoom at the point. Only a non-drag press reaches here, so panning never toggles.
  const surfaceClick = (x: number, y: number, target: HTMLElement | null) => {
    const boxEl = target?.closest<HTMLElement>('.box[data-det]');
    const id = boxEl ? Number(boxEl.dataset.det) : null;
    if (id != null && Number.isFinite(id)) onSelectDet?.(id === selectedDetId ? null : id);
    setFocusIndex(null);
    zoomRef.current?.toggleZoom(x, y);
  };

  return (
    <div className="stage-inner" style={{ '--ar': ratio } as CSSProperties}>
      <ZoomPanImage ref={zoomRef} src={src} alt={alt} onAspect={onAspect} onSurfaceClick={surfaceClick} hideTools={compact} linked={linked} onViewChange={onViewChange}>
        {showBoxes && (
          <div className="overlay">
            {af && (
              <div
                className="box box-af"
                style={{
                  left: `${af[0] * 100}%`,
                  top: `${af[1] * 100}%`,
                  width: `${(af[2] - af[0]) * 100}%`,
                  height: `${(af[3] - af[1]) * 100}%`,
                }}
              >
                <span className="box-label label-af">AF</span>
              </div>
            )}
            {visibleBoxes.map((d) => {
              const b = boxOf(d, frame);
              if (!b) return null;
              const cat = getCategory(d);
              const isSelected = selectedDetId === d.id;
              const isHovered = hoveredDetId === d.id;
              const shouldShowLabel = showLabels || isSelected || isHovered;
              return (
                <div
                  key={d.id}
                  data-det={d.id}
                  className={`box box-${cat}${d.panning ? ' pan' : ''}${isSelected ? ' active-box' : ''}${isHovered ? ' hovered' : ''}`}
                  style={{
                    left: `${b[0] * 100}%`,
                    top: `${b[1] * 100}%`,
                    width: `${(b[2] - b[0]) * 100}%`,
                    height: `${(b[3] - b[1]) * 100}%`,
                    pointerEvents: 'auto',
                  }}
                  onMouseEnter={() => onHoverDet?.(d.id)}
                  onMouseLeave={() => onHoverDet?.(null)}
                >
                  {shouldShowLabel && <span className={`box-label label-${cat}`}>{d.cls} {d.sharpness.toFixed(2)}</span>}
                </div>
              );
            })}
          </div>
        )}
      </ZoomPanImage>

      {!compact && <div className="viewer-stage-controls">
        <button type="button" className={`stage-pill-btn${showBoxes ? ' on' : ''}`} onClick={onToggleBoxes} title={t("Toggle detection boxes (O)")}>
          {t("Outlines")}<kbd>O</kbd>
        </button>
        {showBoxes && (
          <button type="button" className={`stage-pill-btn${showLabels ? ' on' : ''}`} onClick={() => setShowLabels((v) => !v)} title={t("Toggle box text labels (L)")}>
            {t("Labels")}<kbd>L</kbd>
          </button>
        )}
      </div>}
    </div>
  );
});
