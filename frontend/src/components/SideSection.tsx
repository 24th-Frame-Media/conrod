import { createContext, useContext, useState, type ReactNode } from 'react';
import { parseSectionOpen, sectionKey, type LayoutMode } from '../lib/layout.mjs';
import { Icon } from './basics';
import { t } from '../lib/i18n.mjs';

/** The layout mode the sidebar is showing, so each mode remembers which sections are open. */
export const SideModeContext = createContext<LayoutMode>('library');

const read = (key: string, fallback: boolean) => {
  try { return parseSectionOpen(localStorage.getItem(key), fallback); } catch { return fallback; }
};

type Props = {
  id: string; title: string; count?: ReactNode; defaultOpen?: boolean;
  /** Controls on the header's right: a Clear link, for one. */
  action?: ReactNode; children: ReactNode;
};

/** A collapsible sidebar section: sentence-case title, a count, and its open state remembered per mode. */
export function SideSection({ id, title, count, defaultOpen = true, action, children }: Props) {
  const mode = useContext(SideModeContext);
  const key = sectionKey(mode, id);
  const [state, setState] = useState(() => ({ key, open: read(key, defaultOpen) }));
  const open = state.key === key ? state.open : read(key, defaultOpen);
  const toggle = () => {
    const next = !open;
    try { localStorage.setItem(key, next ? '1' : '0'); } catch { /* not persisted */ }
    setState({ key, open: next });
  };
  return (
    <section className="side-section">
      <header className="side-head">
        <button type="button" className="side-toggle" aria-expanded={open} onClick={toggle}>
          <span className={`side-caret${open ? ' open' : ''}`}><Icon name="chevron" size={12} /></span>
          <span className="side-title">{t(title)}</span>
          {count != null && <span className="side-count">{count}</span>}
        </button>
        {action}
      </header>
      {open && <div className="side-body">{children}</div>}
    </section>
  );
}
