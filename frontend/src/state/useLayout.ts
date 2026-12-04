import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react';
import {
  DEFAULT_CELL, parseCell,
  clampInsp, clampSide, clampStrip, defaultsFor, inspectorOverlays, layoutKey, parseLayout, resolveLayout, toggleAll, togglePanel,
  type LayoutMode, type LayoutState, type LayoutStored, type Panel,
} from '../lib/layout.mjs';

const read = (mode: LayoutMode): LayoutStored => {
  try { return parseLayout(localStorage.getItem(layoutKey(mode))); } catch { return {}; }
};
const write = (mode: LayoutMode, stored: LayoutStored) => {
  try { localStorage.setItem(layoutKey(mode), JSON.stringify(stored)); } catch { /* not persisted */ }
};

const useViewport = () => {
  const [size, setSize] = useState({ w: window.innerWidth, h: window.innerHeight });
  useEffect(() => {
    const on = () => setSize({ w: window.innerWidth, h: window.innerHeight });
    window.addEventListener('resize', on);
    return () => window.removeEventListener('resize', on);
  }, []);
  return size;
};

export type Layout = LayoutState & {
  mode: LayoutMode; overlay: boolean; vars: CSSProperties;
  toggle: (panel: Panel) => void; toggleAll: () => void;
  setSideW: (w: number) => void; setInspW: (w: number) => void; setStripH: (h: number) => void;
  resetSideW: () => void; resetInspW: () => void; resetStripH: () => void;
  show: (panel: Panel) => void;
};

/** Panel layout for one mode: what shows and how wide, remembered per mode in localStorage. */
export function useLayout(mode: LayoutMode): Layout {
  const { w: vw, h: vh } = useViewport();
  const [stored, setStored] = useState<{ mode: LayoutMode; value: LayoutStored }>(() => ({ mode, value: read(mode) }));
  // A mode change reads that mode's own choices; until the state catches up, read them directly.
  const value = stored.mode === mode ? stored.value : read(mode);
  const away = useRef<Panel[] | null>(null);
  const resolved = useMemo(() => resolveLayout(mode, vw, vh, value), [mode, vw, vh, value]);
  const latest = useRef({ resolved, value });
  latest.current = { resolved, value };
  const patch = useCallback((change: LayoutStored) => {
    const next = { ...latest.current.value, ...change };
    write(mode, next);
    setStored({ mode, value: next });
  }, [mode]);
  const unset = useCallback((...keys: (keyof LayoutStored)[]) => {
    const next = { ...latest.current.value };
    for (const k of keys) delete next[k];
    write(mode, next);
    setStored({ mode, value: next });
  }, [mode]);
  return {
    ...resolved,
    mode,
    overlay: inspectorOverlays(mode, vw),
    vars: {
      '--side-w': `${resolved.sideHidden ? 0 : resolved.sideW}px`,
      '--insp-w': `${resolved.inspHidden ? 0 : resolved.inspW}px`,
      '--strip-h': `${resolved.stripHidden ? 0 : resolved.stripH}px`,
    } as CSSProperties,
    toggle: (panel) => patch(togglePanel(mode, latest.current.resolved, panel)),
    toggleAll: () => {
      const out = toggleAll(mode, latest.current.resolved, away.current);
      away.current = out.away;
      patch(out.patch);
    },
    show: (panel) => patch({ [`${panel}Hidden`]: false }),
    setSideW: (w) => patch({ sideW: clampSide(w, vw) }),
    setInspW: (w) => patch({ inspW: clampInsp(w, vw) }),
    setStripH: (h) => patch({ stripH: clampStrip(h, vh) }),
    resetSideW: () => unset('sideW'),
    resetInspW: () => unset('inspW'),
    resetStripH: () => unset('stripH'),
  };
}

export { defaultsFor };

/** The thumbnail width for one grid ("albums" or "bursts"), one of the five slider steps, remembered. */
export function useCellSize(kind: 'albums' | 'bursts'): [number, (px: number) => void] {
  const key = `conrod.cell.${kind}`;
  const [cell, setCell] = useState(() => {
    try { return parseCell(localStorage.getItem(key), DEFAULT_CELL[kind]); } catch { return DEFAULT_CELL[kind]; }
  });
  const set = useCallback((px: number) => {
    setCell(px);
    try { localStorage.setItem(key, String(px)); } catch { /* not persisted */ }
  }, [key]);
  return [cell, set];
}
