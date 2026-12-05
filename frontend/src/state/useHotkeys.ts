import { useEffect, useLayoutEffect, useRef } from 'react';
import { applyDecision } from '../lib/decisions.mjs';
import { isEditableTarget, ownsActivationKeys } from '../lib/hotkeyScope.mjs';
import type { MarkValues, Page } from '../lib/types';

export type Hotkeys = {
  page: Page;
  viewerOpen: boolean;
  /** Read at key time, so they describe the frame that is selected now, not the one at the last render. */
  rejected: () => boolean;
  picked: () => boolean;
  /** Left/right (and j/k): move within the current burst, clamped at its edges (flat view: one frame). */
  stepFrame: (delta: number, repeat?: boolean) => void;
  /** Up/down: jump to the previous/next burst, landing on its lead (flat view: one row). */
  stepBurst: (delta: number) => void;
  /** Tab / Shift+Tab: done with this burst, go to the next (previous) one. */
  nextBurst: (delta: number) => void;
  /** N: the next frame nobody has decided on yet. */
  nextUndecided: () => void;
  /** Enter: open the loupe on the focused photo; on a closed stack it opens the burst in place. */
  enter: () => void;
  mark: (values: MarkValues) => void;
  /** B / Shift+B while culling: decide the whole stack around the focused frame. */
  stackAction: (mode: 'keep' | 'cull') => void;
  /** S: enter or leave multi-select; Ctrl+A: select every frame in the current filter. */
  toggleSelection: () => void;
  selectAll: () => void;
  /** Ctrl+Z / Ctrl+Shift+Z while culling: undo (redo) the last decision. */
  undo: () => void;
  redo: () => void;
  openViewer: () => void;
  closeOverlays: () => void;
  toggleHelp: () => void;
  /** 1.3: G = grid, E = loupe (Viewer), C = compare. */
  setView: (view: 'grid' | 'loupe' | 'compare') => void;
  /** F6 filmstrip, F7 sidebar, F8 inspector: each toggles its own panel, on any page. */
  togglePanel: (panel: 'strip' | 'side' | 'insp') => void;
  /** Backslash: every panel away, and back. */
  toggleAllPanels: () => void;
  /** Ctrl+I: the import sheet. */
  openImport: () => void;
  /** + and -: the thumbnail size in a grid. Returns true when it took the key (the loupe keeps + and - for zoom). */
  stepSize: (delta: 1 | -1) => boolean;
};

/** One window-level key handler; it always sees the latest props and never fires from a text field. */
export function useHotkeys(keys: Hotkeys) {
  const latest = useRef(keys);
  useLayoutEffect(() => { latest.current = keys; });
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      // Typing fields own every key; a button in the toolbar or sidebar does not. Navigation keys stay live there,
      // so Shift+Tab goes back a burst even after focus has landed on a chrome button.
      if (isEditableTarget(target) || e.altKey) return;
      const h = latest.current;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'i' && !e.shiftKey) { e.preventDefault(); h.openImport(); return; }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'a' && h.page === 'Review' && !e.shiftKey && !document.querySelector('dialog[open]')) { e.preventDefault(); h.selectAll(); return; }
      // Undo and redo are the only shortcuts with a modifier.
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'z') {
        if (h.page !== 'Review') return;
        e.preventDefault();
        if (e.shiftKey) h.redo(); else h.undo();
        return;
      }
      if (e.ctrlKey || e.metaKey) return;
      const k = e.key.toLowerCase();
      // Enter and Space still press a focused button in the toolbar, a dialog, the Inspector, the
      // viewer panel or the zoom tools (hotkeyScope.mjs).
      const inChrome = ownsActivationKeys(target);
      if (k === 'escape') { h.closeOverlays(); return; }
      if (k === '?') { e.preventDefault(); h.toggleHelp(); return; }
      if ((k === '+' || k === '=' || k === '-' || k === '_') && !document.querySelector('dialog[open]') && h.stepSize(k === '+' || k === '=' ? 1 : -1)) { e.preventDefault(); return; }
      if (k === 'f6') { e.preventDefault(); h.togglePanel('strip'); return; }
      if (k === 'f7') { e.preventDefault(); h.togglePanel('side'); return; }
      if (k === 'f8') { e.preventDefault(); h.togglePanel('insp'); return; }
      if (k === '\\' && !document.querySelector('dialog[open]')) { e.preventDefault(); h.toggleAllPanels(); return; }
      if (h.page !== 'Review') return;
      // Navigation keys work from the grid and from a chrome button; only a typing field keeps them (guarded above).
      if (k === 'tab') { e.preventDefault(); h.nextBurst(e.shiftKey ? -1 : 1); return; }
      if (k === 'arrowright' || k === 'j') { e.preventDefault(); h.stepFrame(1, e.repeat); }
      else if (k === 'arrowleft' || k === 'k') { e.preventDefault(); h.stepFrame(-1, e.repeat); }
      else if (k === 'arrowdown') { e.preventDefault(); h.stepBurst(1); }
      else if (k === 'arrowup') { e.preventDefault(); h.stepBurst(-1); }
      else {
        // A modal owns its own keys; the pills and the toolbar are the way to decide while one is open.
        if (document.querySelector('dialog[open]')) return;
        if (/^[0-5]$/.test(k)) { e.preventDefault(); h.mark({ stars: Number(k) }); }
        else if (k === 'x' || k === 'delete') h.mark(applyDecision(null, 'cull'));
        else if (k === 'p') h.mark(applyDecision(null, 'keep'));
        else if (k === 'u') h.mark({ ...applyDecision(null, 'clear'), stars: null });
        else if (k === 'b') { e.preventDefault(); h.stackAction(e.shiftKey ? 'cull' : 'keep'); }
        else if (k === 's') { e.preventDefault(); h.toggleSelection(); }
        else if (k === 'n') h.nextUndecided();
        else if (k === 'enter' && !inChrome) { e.preventDefault(); h.enter(); }
        else if (k === ' ' && !document.querySelector('dialog[open]') && !inChrome) { e.preventDefault(); h.openViewer(); }
        else if (k === 'g') h.setView('grid');
        else if (k === 'e') h.setView('loupe');
        else if (k === 'c') h.setView('compare');
      }
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, []);
}
