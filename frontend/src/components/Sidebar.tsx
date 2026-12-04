import type { ReactNode } from 'react';
import { Icon } from './basics';
import type { Page } from '../lib/types';

type Props = {
  page: Page;
  onLibrary: () => void;
  onImport: () => void;
  onSettings: () => void;
  onHelp: () => void;
  children?: ReactNode;
};

/** The left column: where you are going (albums, the activity block), what filters the open album (sections), and a pinned footer. */
export function Sidebar({ page, onLibrary, onImport, onSettings, onHelp, children }: Props) {
  return (
    <nav className="sidebar" aria-label="Albums and filters">
      <div className="side-scroll">
        <button type="button" className={`side-row${page === 'Library' ? ' on' : ''}`} aria-current={page === 'Library' ? 'page' : undefined} onClick={onLibrary}>
          <Icon name="images" size={15} />
          <span className="side-row-label">All albums</span>
        </button>
        {children}
      </div>
      <div className="side-foot">
        <button type="button" className="side-row" onClick={onImport} title="Import photos (Ctrl I)">
          <Icon name="plus" size={15} />
          <span className="side-row-label">Import photos</span>
          <kbd>Ctrl I</kbd>
        </button>
        <button type="button" className={`side-row${page === 'Settings' ? ' on' : ''}`} aria-current={page === 'Settings' ? 'page' : undefined} onClick={onSettings}>
          <Icon name="cog" size={15} />
          <span className="side-row-label">Settings</span>
        </button>
        <button type="button" className="side-row" onClick={onHelp} title="Keyboard shortcuts (?)">
          <Icon name="keyboard" size={15} />
          <span className="side-row-label">Shortcuts</span>
          <kbd>?</kbd>
        </button>
      </div>
    </nav>
  );
}
