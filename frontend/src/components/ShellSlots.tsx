import { createContext, useContext, type ReactNode } from 'react';
import { createPortal } from 'react-dom';
import { t } from '../lib/i18n.mjs';

/** Places the shell owns and a screen fills: the sidebar's mode tabs and filters, and the inspector column.
 *  A screen keeps its own state and portals what it shows into the slot, so no state moves up to App. */
export type Slots = { sideTop: HTMLElement | null; side: HTMLElement | null; insp: HTMLElement | null };
export const SlotsContext = createContext<Slots>({ sideTop: null, side: null, insp: null });

const into = (pick: keyof Slots) => function Into({ children }: { children: ReactNode }) {
  const el = useContext(SlotsContext)[pick];
  return el ? createPortal(children, el) : null;
};
export const InSideTop = into('sideTop');
export const InSide = into('side');
export const InInspector = into('insp');

/** What the filmstrip needs from the shell's layout state. */
export type ShellLayout = { stripHidden: boolean; stripH: number; toggle: (panel: 'strip' | 'side' | 'insp') => void; setStripH: (h: number) => void; resetStripH: () => void };
export const ShellLayoutContext = createContext<ShellLayout>({ stripHidden: false, stripH: 120, toggle: () => {}, setStripH: () => {}, resetStripH: () => {} });
