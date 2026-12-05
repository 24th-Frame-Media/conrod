import { useEffect, useRef, useState } from 'react';
import { asset, call } from '../lib/api';
import { Confirm, Empty, Icon } from '../components/basics';
import { GlobalStatsModal } from '../components/GlobalStatsModal';
import { coverTint, etaText, pct } from '../lib/format';
import { estimateEta, overallCount } from '../lib/scan.mjs';
import { stepName } from '../lib/progressWords.mjs';
import {
  SORT_OPTIONS, albumCount, albumMenu, cardView, groupAlbums, groupTitle,
  statusCounts, stripWork, visibleJobs,
} from '../lib/library.mjs';
import { CELL_STEPS, cellIndex } from '../lib/layout.mjs';
import { InSide } from '../components/ShellSlots';
import { SideSection } from '../components/SideSection';
import { useToast } from '../state/toast';
import type { ScanLive } from '../state/useScanProgress';
import type { Job } from '../lib/types';
import '../styles/library.css';
import { fmtNumber, t } from '../lib/i18n.mjs';

type Props = {
  jobs: Job[]; scanning: boolean; live: Record<number, ScanLive>; activeJob: number | null;
  /** Albums waiting their turn, first to run first. */
  queue: number[];
  /** Thumbnail width in px (one of the five slider steps) and its setter; App owns it so + and - can step it. */
  cell: number; onCell: (px: number) => void;
  onOpen: (job: Job) => void; onNewScan: () => void; onResume: (job: Job) => void;
  /** Open the Identify screen for an album whose reading stopped after a finished scan. */
  onResumeIdentify: (job: Job) => void;
  onDelete: (job: Job) => void; onUnqueue: (job: Job) => void;
  /** Refresh the album list after a rename or a rescan, so the card and the sidebar agree. */
  onJobsChanged: () => Promise<unknown> | void;
  /** Open the setup wizard again (the empty state offers it). */
  onSetup: () => void;
};

/** One album cover card. The same six parts in every state: chip, overflow,
 *  3:2 cover (or placeholder), badge, name + meta, one primary action. */
function JobCard({ job, active, live, queue, scanningElsewhere, groupLabel, onOpen, onResume, onResumeIdentify, onUnqueue, onAsk, onRename, onRescan }: {
  job: Job; active: boolean; live?: ScanLive; queue: number[]; scanningElsewhere: boolean; groupLabel: string;
  onOpen: () => void; onResume: () => void; onResumeIdentify: () => void; onUnqueue: () => void; onAsk: () => void;
  onRename: (label: string) => void; onRescan: () => void;
}) {
  // While this album scans, follow the live pipeline: overall progress, not just frames written.
  const prog = active ? live?.progress : undefined;
  const count = prog ? overallCount(prog) : null;
  const percent = count ? count.percent : pct(job.done, job.total);
  const stage = prog ? stepName(prog.stage) || prog.pipeline.stages.find((s) => s.id === prog.stage)?.label : undefined;
  const etaLeft = prog && count && live
    ? estimateEta(live.history, { now: Date.now(), startedAt: live.startedAt, done: count.done, total: count.total, stage: prog.stage })
    : null;
  const eta = etaLeft != null ? etaText(etaLeft) : '';
  const view = cardView(job, { queue, scanningElsewhere, percent, stage, eta, queuePosition: queue.indexOf(job.id) });

  const [cover, setCover] = useState<string>();
  const [coverBad, setCoverBad] = useState(false);
  // Ask for the album's cached loupe view (a full preview JPEG) when it exists;
  // the engine falls back to the 420 px thumbnail when the view is missing.
  // One retry on a broken image settles on the thumbnail, then the placeholder.
  const coverRetry = useRef(false);
  useEffect(() => {
    let alive = true;
    coverRetry.current = false;
    void call<{ path: string } | null>('cover', { jobId: job.id, full: true })
      .then((c) => { if (alive) { setCover(asset(c?.path)); setCoverBad(false); } })
      .catch(() => undefined);
    return () => { alive = false; };
  }, [job.id, job.done]);
  const coverFailed = () => {
    if (coverRetry.current) { setCoverBad(true); return; }
    coverRetry.current = true;
    void call<{ path: string } | null>('cover', { jobId: job.id })
      .then((c) => { setCover(asset(c?.path)); setCoverBad(false); })
      .catch(() => setCoverBad(true));
  };

  // The ⋯ overflow holds the album actions the engine already exposes.
  const [menuOpen, setMenuOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!menuOpen) return;
    const away = (e: PointerEvent) => { if (menuRef.current && !menuRef.current.contains(e.target as Node)) setMenuOpen(false); };
    window.addEventListener('pointerdown', away);
    return () => window.removeEventListener('pointerdown', away);
  }, [menuOpen]);
  const menu = albumMenu(job, { activeJob: active ? job.id : null, queue });
  const pick = (id: string) => {
    setMenuOpen(false);
    if (id === 'open') onOpen();
    else if (id === 'rename') {
      const next = window.prompt(t('Rename album to:'), job.label);
      if (next && next.trim() && next.trim() !== job.label) onRename(next.trim());
    } else if (id === 'rescan') onRescan();
    else if (id === 'forget') onAsk();
  };

  const runPrimary = () => {
    if (view.primary.action === 'unqueue') onUnqueue();
    else if (view.primary.action === 'resume') onResume();
    else if (view.primary.action === 'identify') onResumeIdentify();
    else onOpen();
  };
  const showPlaceholder = view.placeholder || !cover || coverBad;

  return (
    <article className="lib-card" tabIndex={0} onClick={onOpen}
      onKeyDown={(e) => { if (e.key === 'Enter' && e.target === e.currentTarget) onOpen(); }}>
      <div className="lib-shot" style={{ background: coverTint(job.id) }}>
        {showPlaceholder ? (
          <div className="lib-placeholder"><Icon name="folder" size={30} /><span>{t("No preview yet")}</span></div>
        ) : (
          <img className="lib-cover" src={cover} alt="" onError={coverFailed} />
        )}
        {view.chip.text !== groupLabel && <span className={`lib-chip lib-chip--${view.chip.tone}`} title={view.why || undefined}>{view.chip.text}</span>}
        <div className="lib-overflow" ref={menuRef}>
          <button className="lib-overflow-btn" aria-label={t("Album options")} aria-haspopup="menu" aria-expanded={menuOpen}
            onClick={(e) => { e.stopPropagation(); setMenuOpen((v) => !v); }}>&#8943;</button>
          {menuOpen && (
            <div className="lib-menu" role="menu">
              {menu.map((item) => (
                <button key={item.id} className={`lib-menu-item${item.danger ? ' danger' : ''}`} role="menuitem"
                  disabled={item.disabled}
                  onClick={(e) => { e.stopPropagation(); pick(item.id); }}>{t(item.label)}</button>
              ))}
            </div>
          )}
        </div>
        {view.badge && <span className="lib-badge">{view.badge}</span>}
        {view.bar && <div className="lib-bar"><div className="lib-bar-fill" style={{ width: `${view.percent}%` }} /></div>}
      </div>
      <div className="lib-name" title={job.root}>{job.label}</div>
      <div className="lib-meta">{view.meta}</div>
      <button className="lib-primary" title={view.primary.hint || undefined}
        onClick={(e) => { e.stopPropagation(); runPrimary(); }}>{view.primary.label}</button>
      {view.primary.hint && <div className="lib-hint">{view.primary.hint}</div>}
    </article>
  );
}

/** Home: a 48px top bar (title, search, sort, size, statistics, import) over two labelled groups of cover cards.
 *  The status filter lives in the sidebar; what is running lives in its activity block. */
export function Library({ jobs, scanning, live, activeJob, queue, cell, onCell, onOpen, onNewScan, onResume, onResumeIdentify, onDelete, onUnqueue, onJobsChanged, onSetup }: Props) {
  const toast = useToast();
  const [doomed, setDoomed] = useState<Job | null>(null);
  const [statsOpen, setStatsOpen] = useState(false);
  const [search, setSearch] = useState('');
  const [status, setStatus] = useState('all');
  const [sort, setSort] = useState('newest');

  // One running scan: trust the engine's active slot rather than a stale DB `scanning` status.
  const scanJob = activeJob != null ? (jobs.find((j) => j.id === activeJob) ?? null) : null;
  const aScanIsRunning = scanning || scanJob != null;
  const scanLive = scanJob ? live[scanJob.id] : undefined;
  const scanProg = scanLive?.progress;
  const scanCount = scanProg ? overallCount(scanProg) : null;
  const scanPercent = scanCount ? scanCount.percent : scanJob ? pct(scanJob.done, scanJob.total) : 0;
  const scanStage = scanProg ? stepName(scanProg.stage) || scanProg.pipeline.stages.find((s) => s.id === scanProg.stage)?.label : undefined;
  const scanEtaLeft = scanProg && scanCount && scanLive
    ? estimateEta(scanLive.history, { now: Date.now(), startedAt: scanLive.startedAt, done: scanCount.done, total: scanCount.total, stage: scanProg.stage })
    : null;
  const scanEta = scanEtaLeft != null ? etaText(scanEtaLeft) : '';
  const scan = scanJob ? { label: scanJob.label, percent: scanPercent, stage: scanStage, eta: scanEta } : null;
  const queueLabels = queue.map((id) => jobs.find((j) => j.id === id)?.label).filter((l): l is string => Boolean(l));
  const errorJob = jobs.find((j) => j.status === 'error');
  const otherUnfinished = jobs.some((j) => j.id !== scanJob?.id && (j.total === 0 || ['stopped', 'incomplete', 'queued'].includes(j.status)));
  const work = stripWork({
    scan, queueLabels,
    error: errorJob ? { label: errorJob.label, kind: 'folder_unreachable' } : null,
    elsewhere: aScanIsRunning && otherUnfinished,
  });
  const photos = jobs.reduce((n, j) => n + j.total, 0);
  const ctx = { activeJob, queue };

  const visible = visibleJobs(jobs, { search, status, activeJob, queue });
  const groups = groupAlbums(visible, { activeJob, queue, sort });
  const counts = statusCounts(jobs, ctx);
  const clearFilters = () => { setSearch(''); setStatus('all'); setSort('newest'); };
  const renameAlbum = (job: Job, label: string) => {
    void call('rename_job', { jobId: job.id, label })
      .then(() => onJobsChanged())
      .then(() => toast(t("Album renamed."), { tone: 'ok' }))
      .catch((e) => toast(String(e), { tone: 'error' }));
  };
  const rescanAlbum = (job: Job) => {
    void call('rescan', { jobId: job.id })
      .then(() => onJobsChanged())
      .then(() => toast(t("Rescan started. Progress in Activity.")))
      .catch((e) => toast(String(e), { tone: 'error' }));
  };

  return (
    <div className="lib">
      <header className="screen-bar">
        <div className="screen-bar-title">
          <h1>{t("Albums")}</h1>
          <span className="screen-bar-sub">{t(albumCount(jobs.length))} · {t('{count} photos', { count: fmtNumber(photos) })}</span>
        </div>
        <div className="spacer" />
        {jobs.length > 0 && (
          <>
            <input className="lib-search" type="search" placeholder={t("Search albums")} aria-label={t("Search albums")}
              value={search} onChange={(e) => setSearch(e.target.value)} />
            <select value={sort} aria-label={t("Sort albums")} onChange={(e) => setSort(e.target.value)}>
              {SORT_OPTIONS.map((o) => <option key={o.value} value={o.value}>{t(o.label)}</option>)}
            </select>
            <label className="size-slider" title={t("Thumbnail size")}>
              <Icon name="images" size={14} />
              <input type="range" min={0} max={CELL_STEPS.length - 1} step={1} value={cellIndex(cell)} aria-label={t("Thumbnail size")}
                onChange={(e) => onCell(CELL_STEPS[Number(e.target.value)])} />
            </label>
          </>
        )}
        <button className="ghost bar-stats" title={t("Totals across every album")} onClick={() => setStatsOpen(true)}>{t("Statistics")}</button>
        <button className="primary lib-import" onClick={onNewScan}><Icon name="plus" size={15} /> {t('Import photos')}</button>
      </header>

      {work.tone === 'bad' && <div className="lib-alert selectable" role="alert">{t(work.text)}</div>}

      {jobs.length > 0 && (
        <InSide>
          <SideSection id="status" title={t("Status")}>
            {counts.map((o) => (
              <button key={o.value} type="button" className={`side-row${status === o.value ? ' on' : ''}`} aria-pressed={status === o.value}
                title={t(albumCount(o.count))} onClick={() => setStatus(o.value)}>
                <span className="side-row-label">{t(o.label)}</span>
                <span className="side-count">{fmtNumber(o.count)}</span>
              </button>
            ))}
          </SideSection>
        </InSide>
      )}

      <div className="lib-scroll">
      {jobs.length === 0 ? (
        <Empty icon="folder" title={t("No albums yet")}>
          <p>{t('Drop a folder with photos anywhere on this window, or press')} <b>{t("Import photos")}</b>{t(". Conrod measures sharpness, groups bursts and suggests keepers.")}</p>
          <div className="actions-row end" style={{ justifyContent: 'center' }}>
            <button className="primary" onClick={onNewScan}><Icon name="plus" size={15} /> {t('Import photos')}</button>
            <button className="ghost" onClick={onSetup}>{t("Set up Conrod")}</button>
          </div>
        </Empty>
      ) : (
        <div className="lib-zone">
          {visible.length === 0 ? (
            <Empty icon="images" title={t("No albums match these filters")}>
              <button className="ghost" onClick={clearFilters}>{t("Clear filters")}</button>
            </Empty>
          ) : (
            [
              { key: 'attention', label: t('Needs attention'), items: groups.attention },
              { key: 'ready', label: t('Ready to review'), items: groups.ready },
            ].map(({ key, label, items }) => items.length ? (
              <section className="lib-group" key={key}>
                <h2 className="lib-group-head" aria-label={t(groupTitle(label, items.length))}>
                  {label} <span className="lib-group-count">· {fmtNumber(items.length)}</span>
                </h2>
                <div className="lib-cards" style={{ '--cell': `${cell}px` } as React.CSSProperties}>
                  {items.map((job) => (
                    <JobCard key={job.id} job={job} active={job.id === activeJob} live={live[job.id]} queue={queue}
                      scanningElsewhere={aScanIsRunning} groupLabel={label}
                      onOpen={() => onOpen(job)} onResume={() => onResume(job)} onResumeIdentify={() => onResumeIdentify(job)} onUnqueue={() => onUnqueue(job)}
                      onAsk={() => setDoomed(job)} onRename={(label) => renameAlbum(job, label)} onRescan={() => rescanAlbum(job)} />
                  ))}
                </div>
              </section>
            ) : null)
          )}
        </div>
      )}
      </div>

      {doomed && (
        <Confirm title={t("Forget this album?")} action={t('Forget album')} onCancel={() => setDoomed(null)}
          onConfirm={() => { onDelete(doomed); setDoomed(null); }}>
          <p><b>{doomed.label}</b>{t(": its results and saved crops go. Your photos and any XMP already written are not touched.")}</p>
          {(doomed.id === activeJob || queue.includes(doomed.id)) && (
            <p className="warn-note">
              {doomed.id === activeJob
                ? t("This album is being scanned. Stop the scan first, then forget it.")
                : t("This album is waiting to scan. Forgetting it also takes it out of the queue.")}
            </p>
          )}
        </Confirm>
      )}
      <GlobalStatsModal visible={statsOpen} onClose={() => setStatsOpen(false)} />
    </div>
  );
}
