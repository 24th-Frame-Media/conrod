import type { ReactNode } from 'react';
import { Icon } from './basics';
import { SideModeContext, SideSection } from './SideSection';
import { statusBucket } from '../lib/library.mjs';
import type { Job, Page } from '../lib/types';
import type { LayoutMode } from '../lib/layout.mjs';
import { COMPACT_WIDTH } from '../lib/layout.mjs';

type Props = {
  page: Page; mode: LayoutMode;
  jobs: Job[]; jobId: number | null; activeJob: number | null; queue: number[];
  onLibrary: () => void; onOpenJob: (id: number) => void;
  onImport: () => void; onSettings: () => void; onHelp: () => void;
  /** The sections above the album list that belong to the open album: modes and filters. */
  top?: ReactNode;
  /** Sections after the album list: the filters. */
  children?: ReactNode;
  /** The activity block, pinned above the footer. */
  activity?: ReactNode;
};

const DOT: Record<string, string> = { scanning: 'running', queued: 'queued', error: 'failed', retry: 'failed', stopped: 'stopped', done: 'done', indexed: 'done' };
/** The album's status dot, from the same buckets the library groups by. */
const dotOf = (job: Job, activeJob: number | null, queue: number[]) => DOT[statusBucket(job, { activeJob, queue }) as string] ?? '';

/** The left column: where you are going (albums, the activity block), what filters the open album (sections), and a pinned footer. */
export function Sidebar({ page, mode, jobs, jobId, activeJob, queue, onLibrary, onOpenJob, onImport, onSettings, onHelp, top, children, activity }: Props) {
  const inAlbum = page === 'Review' || page === 'Scan' || page === 'Identify';
  const ordered = [...jobs].sort((a, b) => b.created_at - a.created_at);
  return (
    <SideModeContext.Provider value={mode}>
      <nav className="sidebar" aria-label="Albums and filters">
        <div className="side-scroll">
          {top}
          <button type="button" className={`side-row${page === 'Library' ? ' on' : ''}`} aria-current={page === 'Library' ? 'page' : undefined} onClick={onLibrary}>
            <Icon name="images" size={15} />
            <span className="side-row-label">All albums</span>
            <span className="side-count">{jobs.length}</span>
          </button>
          <SideSection id="albums" title="Albums" defaultOpen={!(inAlbum && window.innerWidth < COMPACT_WIDTH)}>
            <ul className="side-list">
              {ordered.map((j) => {
                const on = inAlbum && j.id === jobId;
                return (
                  <li key={j.id}>
                    <button type="button" className={`side-row album${on ? ' on' : ''}`} aria-current={on ? 'page' : undefined} onClick={() => onOpenJob(j.id)} title={j.label}>
                      <span className={`side-dot ${dotOf(j, activeJob, queue)}`} aria-hidden="true" />
                      <span className="side-row-label">{j.label}</span>
                      <span className="side-count">{j.total.toLocaleString()}</span>
                    </button>
                  </li>
                );
              })}
              {jobs.length === 0 && <li className="side-empty">No albums yet</li>}
            </ul>
          </SideSection>
          {children}
        </div>
        {activity}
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
    </SideModeContext.Provider>
  );
}
