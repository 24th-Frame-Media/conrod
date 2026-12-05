import type { ReactNode } from 'react';
import { Icon } from './basics';
import { SideSection } from './SideSection';
import { statusBucket } from '../lib/library.mjs';
import type { Job, Page } from '../lib/types';
import { COMPACT_WIDTH } from '../lib/layout.mjs';
import { t } from '../lib/i18n.mjs';

type Props = {
  page: Page;
  jobs: Job[]; jobId: number | null; activeJob: number | null; queue: number[];
  onLibrary: () => void; onOpenJob: (id: number) => void;
  onImport: () => void; onSettings: () => void; onHelp: () => void;
  /** Where a screen puts the mode tabs (above the album list) and its filter sections (below it). */
  topRef: (el: HTMLElement | null) => void; slotRef: (el: HTMLElement | null) => void;
  /** The activity block, pinned above the footer. */
  activity?: ReactNode;
  /** A newer build of one of Conrod's models is waiting: a small dot on Settings. */
  updateWaiting?: boolean;
};

const DOT: Record<string, string> = { scanning: 'running', queued: 'queued', error: 'failed', retry: 'failed', stopped: 'stopped', done: 'done', indexed: 'done' };
/** The album's status dot, from the same buckets the library groups by. */
const dotOf = (job: Job, activeJob: number | null, queue: number[]) => DOT[statusBucket(job, { activeJob, queue }) as string] ?? '';

/** The left column: where you are going (albums, the activity block), what filters the open album (sections), and a pinned footer. */
export function Sidebar({ page, jobs, jobId, activeJob, queue, onLibrary, onOpenJob, onImport, onSettings, onHelp, topRef, slotRef, activity, updateWaiting = false }: Props) {
  const inAlbum = page === 'Review' || page === 'Scan' || page === 'Identify';
  const ordered = [...jobs].sort((a, b) => b.created_at - a.created_at);
  return (
      <nav className="sidebar" aria-label={t("Albums and filters")}>
        <div className="side-scroll">
          <div className="side-slot" ref={topRef} />
          <button type="button" className={`side-row${page === 'Library' ? ' on' : ''}`} aria-current={page === 'Library' ? 'page' : undefined} onClick={onLibrary}>
            <Icon name="images" size={15} />
            <span className="side-row-label">{t("All albums")}</span>
            <span className="side-count">{jobs.length}</span>
          </button>
          <SideSection id="albums" title={t("Albums")} defaultOpen={!(inAlbum && window.innerWidth < COMPACT_WIDTH)}>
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
              {jobs.length === 0 && <li className="side-empty">{t("No albums yet")}</li>}
            </ul>
          </SideSection>
          <div className="side-slot" ref={slotRef} />
        </div>
        {activity}
        <div className="side-foot">
          <button type="button" className="side-row" onClick={onImport} title={t("Import photos (Ctrl I)")}>
            <Icon name="plus" size={15} />
            <span className="side-row-label">{t("Import photos")}</span>
            <kbd>Ctrl I</kbd>
          </button>
          <button type="button" className={`side-row${page === 'Settings' ? ' on' : ''}`} aria-current={page === 'Settings' ? 'page' : undefined} onClick={onSettings}>
            <Icon name="cog" size={15} />
            <span className="side-row-label">{t("Settings")}</span>
            {updateWaiting && (
              <>
                <span className="side-dot update" aria-hidden="true" title={t('A model update is ready')} />
                <span className="sr-only">{t('A model update is ready')}</span>
              </>
            )}
          </button>
          <button type="button" className="side-row" onClick={onHelp} title={t("Keyboard shortcuts (?)")}>
            <Icon name="keyboard" size={15} />
            <span className="side-row-label">{t("Shortcuts")}</span>
            <kbd>?</kbd>
          </button>
        </div>
      </nav>
  );
}
