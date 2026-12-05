import { useEffect, useState } from 'react';
import { getCurrentWindow, type Window } from '@tauri-apps/api/window';
import { inTauri, mocked } from '../lib/api';
import { pct, plural } from '../lib/format';
import { applyTheme, storedTheme } from '../lib/theme.mjs';
import { overallCount } from '../lib/scan.mjs';
import type { DevInfo, Job, ReloadState, Status } from '../lib/types';
import type { ScanLive } from '../state/useScanProgress';
import { DevCluster } from './DevStatus';
import { Icon, Mark } from './basics';
import { t } from '../lib/i18n.mjs';

/** Minimise / maximise / close. Only drawn when the window has no OS frame of its own. */
function WindowControls() {
  const [decorated, setDecorated] = useState(true);
  const [maximized, setMaximized] = useState(false);
  useEffect(() => {
    if (!inTauri) return;
    const win = getCurrentWindow();
    const sync = () => void win.isMaximized().then(setMaximized);
    let off: (() => void) | undefined;
    let dead = false;
    void win.isDecorated().then(setDecorated);
    sync();

    void win.onResized(sync).then((u) => { if (dead) u(); else off = u; });
    return () => { dead = true; off?.(); };
  }, []);
  if (inTauri ? decorated : !mocked) return null;
  const act = (f: (w: Window) => Promise<void>) => () => { if (inTauri) void f(getCurrentWindow()); };
  return (
    <div className="winctl" role="group" aria-label={t("Window controls")}>
      <button aria-label={t("Minimise")} onClick={act((w) => w.minimize())}><Icon name="min" /></button>
      <button aria-label={maximized ? t('Restore') : t('Maximise')} onClick={act((w) => w.toggleMaximize())}><Icon name={maximized ? 'restore' : 'max'} /></button>
      <button className="close" aria-label={t("Close")} onClick={act((w) => w.close())}><Icon name="x" /></button>
    </div>
  );
}

export type Crumb = { label: string; onClick?: () => void; mono?: boolean };

type Props = { crumbs: Crumb[]; jobs: Job[]; status: Status; dev: DevInfo | null; reloadState: ReloadState; scan?: ScanLive };

/** The 40px title bar: brand, where you are (Library › Album › Photo), library counts, theme and the window controls. Drag it to move the window. */
export function TitleBar({ crumbs, jobs, status, dev, reloadState, scan }: Props) {
  const active = status.tasks.find((t) => t.state === 'running' || t.state === 'paused');
  // The thin bar follows the same overall counter as the Scan screen: no second percent from a task's frames.
  const scanPercent = scan?.progress ? overallCount(scan.progress).percent : null;
  const barPercent = scanPercent ?? (active && active.total > 0 ? pct(active.done, active.total) : null);
  const photos = jobs.reduce((n, j) => n + j.total, 0);
  const [theme, setTheme] = useState(storedTheme);
  return (
    <header className="topbar" data-dev={dev ? '' : undefined} data-tauri-drag-region>
      <div className="brand" data-tauri-drag-region>
        <div className="brand-mark"><Mark /></div>
        <h1>{t("Conrod")}</h1>
      </div>
      {dev && <DevCluster dev={dev} state={reloadState} />}
      <nav className="crumbs" aria-label={t("You are here")} data-tauri-drag-region>
        {crumbs.map((c, i) => {
          const last = i === crumbs.length - 1;
          return (
            <span className="crumb-item" key={`${i}-${c.label}`} data-tauri-drag-region>
              {i > 0 && <span className="crumb-sep" aria-hidden="true">›</span>}
              {c.onClick && !last
                ? <button type="button" className="crumb" onClick={c.onClick}>{t(c.label)}</button>
                : <span className={`crumb${last ? ' here' : ''}${c.mono ? ' mono' : ''}`} aria-current={last ? 'page' : undefined} data-tauri-drag-region>{t(c.label)}</span>}
            </span>
          );
        })}
      </nav>
      <div className="spacer" data-tauri-drag-region />
      <div className="stats" data-tauri-drag-region>
        <span><b>{plural(jobs.length, 'album')}</b></span><span><b>{photos.toLocaleString()}</b> {t('photos')}</span>
      </div>
      <button
        type="button"
        className="theme-toggle"
        title={theme === 'dark' ? t('Switch to the light theme') : t('Switch to the dark theme')}
        aria-label={theme === 'dark' ? t('Switch to the light theme') : t('Switch to the dark theme')}
        onClick={() => setTheme(applyTheme(theme === 'dark' ? 'light' : 'dark'))}
      >
        <Icon name={theme === 'dark' ? 'sun' : 'moon'} />
      </button>
      <WindowControls />
      {barPercent != null && <i className="topbar-progress" style={{ width: `${barPercent}%` }} />}
    </header>
  );
}
