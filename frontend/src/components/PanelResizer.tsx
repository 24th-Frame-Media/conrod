import { useRef, type PointerEvent as ReactPointerEvent } from 'react';
import { t } from '../lib/i18n.mjs';

type Props = {
  /** Which edge of the panel the handle sits on; it decides which way a drag grows the panel. */
  edge: 'right' | 'left' | 'top';
  /** The panel's current size in px. */
  size: number;
  onSize: (px: number) => void;
  onReset: () => void;
  label: string;
};

/** A 4px drag handle on a panel's inner edge. Double-click puts the panel back to its default size. */
export function PanelResizer({ edge, size, onSize, onReset, label }: Props) {
  const start = useRef<{ at: number; size: number } | null>(null);
  const at = (e: ReactPointerEvent) => (edge === 'top' ? e.clientY : e.clientX);
  const sign = edge === 'right' ? 1 : -1;
  return (
    <div
      className={`panel-resizer ${edge}`}
      role="separator"
      aria-orientation={edge === 'top' ? 'horizontal' : 'vertical'}
      aria-label={t(label)}
      onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); start.current = { at: at(e), size }; }}
      onPointerMove={(e) => { if (start.current) onSize(start.current.size + sign * (at(e) - start.current.at)); }}
      onPointerUp={(e) => { start.current = null; e.currentTarget.releasePointerCapture(e.pointerId); }}
      onDoubleClick={onReset}
    />
  );
}
