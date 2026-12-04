import { createContext, useContext, type ReactNode } from 'react';
import { createPortal } from 'react-dom';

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
