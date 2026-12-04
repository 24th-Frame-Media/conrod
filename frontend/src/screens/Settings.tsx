import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { openPath, openUrl } from '@tauri-apps/plugin-opener';
import { check } from '@tauri-apps/plugin-updater';
import { relaunch } from '@tauri-apps/plugin-process';
import { engine, inTauri } from '../lib/api';
import { plural } from '../lib/format';
import {
  FIELDS, SECTIONS, TABS, albumOverrideCounts, dirtyKeys, dirtyTabs, searchFields, tabById, visibleTabs,
  type SettingsTabId,
} from '../lib/settings.mjs';
import { SettingsRow, SettingsSection, SettingRow } from '../components/SettingsFields';
import { Maintenance } from '../components/Maintenance';
import { DeveloperModels } from '../components/DeveloperModels';
import { LightroomBridge } from '../components/LightroomBridge';
import { WorkflowSettings } from '../components/WorkflowSettings';
import { AiSettingsCard } from './AiSettingsCard';
import { Benchmark } from './Benchmark';
import { Known } from './Known';
import { Icon } from '../components/basics';
import type {
  DevInfo,
  IdentifyVram,
  Job,
  ModelInfo,
  SettingValue,
  Settings as SettingsMap,
  Status,
  Toaster,
} from '../lib/types';
import type { Runner } from '../state/hooks';

type UpdateInfo = { version: string; notes: string | null; date: string | null };
type UpdateCardProps = {
  info: UpdateInfo | null;
  upToDate: boolean;
  error: string | null;
  checking: boolean;
  installing: boolean;
  progress: { done: number; total: number } | null;
  version: string | null;
  onCheck: () => void;
  onInstall: () => void;
  onOpenWhatsNew?: () => void;
};

function UpdateSection({ info, upToDate, error, checking, installing, progress, version, onCheck, onInstall, onOpenWhatsNew }: UpdateCardProps) {
  const badge = checking
    ? <span className="pill-badge checking">Checking…</span>
    : info
      ? <span className="pill-badge update-ready">Update available</span>
      : upToDate
        ? <span className="pill-badge up-to-date">Up to date</span>
        : error
          ? <span className="pill-badge error">Check failed</span>
          : null;

  return (
    <section className="settings-section" aria-labelledby="settings-updates">
      <header className="settings-section-head">
        <h3 id="settings-updates">App updates</h3>
        <p className="section-hint">Signed updates install in place. Your library is untouched.</p>
      </header>
      <SettingsRow
        label={version ? `Conrod v${version}` : 'Conrod'}
        hint="Checks the GitHub release for a signed update and installs it for you."
        control={(
          <div className="settings-control-group">
            {badge}
            <button type="button" className="ghost small" disabled={checking || installing} onClick={onCheck}>
              {checking ? 'Checking…' : 'Check for updates'}
            </button>
          </div>
        )}
      />
      {info && (
        <SettingsRow
          label={`Version ${info.version} is ready`}
          hint={(
            <>
              {info.date ? `${info.date.slice(0, 10)}. ` : ''}
              {info.notes ? (
                <details className="settings-notes">
                  <summary>Release highlights</summary>
                  <div className="settings-notes-text">{info.notes}</div>
                </details>
              ) : 'Signed update, installed in place.'}
            </>
          )}
          control={(
            <button type="button" className="secondary small" disabled={installing} onClick={onInstall}>
              {installing
                ? progress && progress.total > 0
                  ? `Downloading ${Math.round((progress.done / progress.total) * 100)}%…`
                  : 'Installing update…'
                : 'Install update and restart'}
            </button>
          )}
        />
      )}
      {error && (
        <SettingsRow label="Update check" hint={`Could not check for updates: ${error}`} control={null} />
      )}
      <SettingsRow
        label="Release notes"
        hint="What changed in each version."
        control={(
          <div className="settings-control-group">
            <button type="button" className="ghost small" onClick={() => onOpenWhatsNew?.()}>What's new</button>
            <button type="button" className="ghost small" onClick={() => void openUrl('https://github.com/24th-Frame-Media/conrod/releases')}>
              Releases
            </button>
          </div>
        )}
      />
    </section>
  );
}

type AboutLibraryProps = {
  albumCount: number;
  totalPhotos: number;
  knownCount: number | null;
  overrides: { key: string; label: string; count: number }[];
  onOpenWizard?: () => void;
  onOpenKnown: () => void;
};

/** About tab: version and updates, setup, this library and per-album overrides. */
function AboutLibrary({ albumCount, totalPhotos, knownCount, overrides, onOpenWizard, onOpenKnown }: AboutLibraryProps) {
  return (
    <>
      <section className="settings-section" aria-labelledby="settings-about-setup">
        <header className="settings-section-head">
          <h3 id="settings-about-setup">Set up Conrod</h3>
          <p className="section-hint">Tell Conrod what you shoot and it tunes what it looks for, reads and how picky it is.</p>
        </header>
        <SettingsRow
          label="Shoot types and defaults"
          hint="Albums keep their own choices."
          control={(
            <button type="button" className="ghost small" onClick={onOpenWizard} disabled={!onOpenWizard}>
              Set up Conrod again
            </button>
          )}
        />
      </section>

      <section className="settings-section" aria-labelledby="settings-about-library">
        <header className="settings-section-head">
          <h3 id="settings-about-library">This library</h3>
          <p className="section-hint">Albums and photos Conrod has already imported.</p>
        </header>
        <SettingsRow label="Albums" control={<span className="settings-value">{albumCount}</span>} />
        <SettingsRow label="Photos" control={<span className="settings-value">{totalPhotos.toLocaleString()}</span>} />
        <SettingsRow
          label="Known vehicles"
          hint="Names Conrod has read before, so it can fill blanks next time."
          control={(
            <div className="settings-control-group">
              <span className="settings-value">{knownCount === null ? 'None' : knownCount.toLocaleString()}</span>
              <button type="button" className="ghost small" onClick={onOpenKnown}>Open known vehicles</button>
            </div>
          )}
        />
      </section>

      <section className="settings-section" aria-labelledby="settings-about-overrides">
        <header className="settings-section-head">
          <h3 id="settings-about-overrides">Album overrides</h3>
          <p className="section-hint">Albums whose own value differs from these defaults.</p>
        </header>
        {overrides.map((override) => (
          <SettingsRow
            key={override.key}
            label={override.label}
            control={(
              <span className={`settings-value${override.count ? '' : ' is-muted'}`}>
                {override.count ? plural(override.count, 'album') : 'defaults'}
              </span>
            )}
          />
        ))}
      </section>
    </>
  );
}

type Props = {
  status?: Status;
  settings: SettingsMap;
  identifyVram?: IdentifyVram | null;
  onSaved: (s: SettingsMap) => void;
  run: Runner;
  toast: Toaster;
  jobs?: Job[];
  models?: ModelInfo[];
  onModelsChanged?: () => void;
  onOpenWhatsNew?: () => void;
  onOpenWizard?: () => void;
  /** A tab another screen asked for (the Vision off card opens Identification); a new nonce asks again. */
  openTab?: { id: SettingsTabId; nonce: number };
  /** Dev instance info; the amber data-home banner only renders when present. */
  dev?: DevInfo | null;
};

/** Settings shared with the Python library; Save writes the whole block back. */
export function Settings({ settings, identifyVram = null, onSaved, run, toast, jobs = [], models = [], onModelsChanged, status, onOpenWhatsNew, onOpenWizard, openTab, dev }: Props) {
  const [draft, setDraft] = useState<SettingsMap>(settings);
  useEffect(() => setDraft(settings), [settings]);

  const [activeTab, setActiveTab] = useState<SettingsTabId>(openTab?.id ?? 'culling');
  useEffect(() => { if (openTab) setActiveTab(openTab.id); }, [openTab]);
  const [query, setQuery] = useState('');
  const [catalogOpen, setCatalogOpen] = useState(false);
  const [knownCount, setKnownCount] = useState<number | null>(null);

  const pending = useRef<Awaited<ReturnType<typeof check>> | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [upToDate, setUpToDate] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<{ done: number; total: number } | null>(null);
  const [appVersion, setAppVersion] = useState<string | null>(null);

  useEffect(() => {
    if (inTauri) void getVersion().then(setAppVersion);
  }, []);

  const refreshKnown = useCallback(() => {
    void engine.known().then((rows) => setKnownCount(rows.length)).catch(() => {});
  }, []);

  useEffect(() => { refreshKnown(); }, [catalogOpen, refreshKnown]);

  const checkForUpdates = useCallback(async (force = false) => {
    if (!inTauri) return;
    setCheckingUpdate(true);
    setUpdateError(null);
    try {
      const found = await check();
      pending.current = found;
      if (found) {
        setUpdateInfo({ version: found.version, notes: found.body ?? null, date: found.date ?? null });
        setUpToDate(false);
        if (force) toast(`Update available: v${found.version}`, { tone: 'ok' });
      } else {
        setUpdateInfo(null);
        setUpToDate(true);
        if (force) toast(`Conrod is up to date${appVersion ? ` (v${appVersion})` : ''}.`, { tone: 'ok' });
      }
    } catch (e) {
      setUpdateError(String(e));
      setUpToDate(false);
      if (force) toast(String(e), { tone: 'error' });
    } finally {
      setCheckingUpdate(false);
    }
  }, [toast, appVersion]);

  useEffect(() => { void checkForUpdates(false); }, [checkForUpdates]);

  /** Download the signed bundle, let Tauri install it in place, then restart. */
  const handleInstallUpdate = () => void run(async () => {
    const update = pending.current;
    if (!update) return;
    setInstallingUpdate(true);
    setUpdateProgress({ done: 0, total: 0 });
    try {
      await update.downloadAndInstall((event) => {
        if (event.event === 'Started') setUpdateProgress({ done: 0, total: event.data.contentLength ?? 0 });
        else if (event.event === 'Progress') setUpdateProgress((p) => ({ done: (p?.done ?? 0) + event.data.chunkLength, total: p?.total ?? 0 }));
      });
      toast('Update installed. Restarting Conrod…', { tone: 'ok' });
      await relaunch();
    } catch (e) {
      setInstallingUpdate(false);
      setUpdateProgress(null);
      toast(String(e), { tone: 'error' });
    }
  });

  const changed = useMemo(() => dirtyKeys(draft, settings), [draft, settings]);
  const tabsDirty = useMemo(() => dirtyTabs(draft, settings), [draft, settings]);
  const changedCount = changed.length;
  const dirtyTabsNamed = TABS.filter((tab) => tabsDirty[tab.id] > 0).map((tab) => tab.label);

  const searching = query.trim().length > 0;
  const results = useMemo(
    () => (searching ? searchFields(query).filter((match) => draft[match.key] !== undefined) : []),
    [searching, query, draft],
  );
  const resultGroups = SECTIONS
    .map((section) => ({ section, matches: results.filter((match) => match.section === section.id) }))
    .filter((group) => group.matches.length > 0);

  const overrides = useMemo(() => albumOverrideCounts(jobs, settings), [jobs, settings]);
  const totalPhotos = jobs.reduce((sum, job) => sum + job.total, 0);

  const setValue = useCallback((key: string, value: SettingValue) => {
    setDraft((current) => ({ ...current, [key]: value }));
  }, []);

  const save = () => void run(async () => {
    onSaved(await engine.saveSettings(draft));
    toast('Settings saved.', { tone: 'ok' });
    onModelsChanged?.();
  });

  const discard = () => setDraft(settings);

  const pickTab = (id: SettingsTabId) => {
    setQuery('');
    setActiveTab(id);
  };

  const onTabKey = (e: ReactKeyboardEvent<HTMLElement>) => {
    const ids = visibleTabs().map((tab) => tab.id);
    const at = ids.indexOf(activeTab);
    let next = -1;
    if (e.key === 'ArrowRight') next = (at + 1) % ids.length;
    else if (e.key === 'ArrowLeft') next = (at - 1 + ids.length) % ids.length;
    else if (e.key === 'Home') next = 0;
    else if (e.key === 'End') next = ids.length - 1;
    if (next < 0) return;
    e.preventDefault();
    pickTab(ids[next]);
    document.getElementById(`settings-tab-${ids[next]}`)?.focus();
  };

  const saveBar = (
    <footer className="settings-savebar">
      <span className={`save-state${changedCount ? ' is-dirty' : ''}`} role="status" aria-live="polite">
        <span className="save-dot" aria-hidden="true" />
        {changedCount
          ? <><b>{plural(changedCount, 'unsaved change', 'unsaved changes')}</b><span className="muted"> in {dirtyTabsNamed.join(', ')}</span></>
          : 'All changes saved'}
      </span>
      <span className="spacer" />
      <button type="button" className="ghost" disabled={!changedCount} onClick={discard}>Discard</button>
      <button type="button" className="primary" disabled={!changedCount} onClick={save}>Save changes</button>
    </footer>
  );

  if (catalogOpen) {
    return (
      <div className="screen settings-screen">
        <div className="settings-catalog-view">
          <div className="settings-catalog-bar">
            <button type="button" className="ghost small" onClick={() => setCatalogOpen(false)}>← Back to settings</button>
            <span className="muted small">{knownCount === null ? 'Known vehicles' : plural(knownCount, 'known vehicle')}</span>
          </div>
          <div className="settings-catalog-body">
            <Known run={run} toast={toast} />
          </div>
        </div>
        {saveBar}
      </div>
    );
  }

  return (
    <div className="screen settings-screen">
      <div className="settings-page">
        {dev && (
          <div className="dev-banner">
            <span className="dev-flag">DEV</span>
            <span>Development instance: albums, settings and cache live in <code className="mono">{dev.home}</code>. Your production library (<code className="mono">~/.conrod</code>) is untouched.</span>
            <button type="button" className="ghost small" onClick={() => { if (inTauri) void openPath(dev.path).catch(() => undefined); }}>Open data folder</button>
          </div>
        )}
        <header className="settings-head">
          <div className="settings-title">
            <h2>Settings</h2>
            <p className="lede settings-scope-line">Defaults for new imports. Albums keep their own choices.</p>
          </div>
          <div className="settings-find">
            <input
              type="search"
              aria-label="Find a setting"
              placeholder="Find a setting…"
              value={query}
              spellCheck={false}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => { if (e.key === 'Escape') setQuery(''); }}
            />
            {query && (
              <button type="button" className="ghost small settings-find-clear" aria-label="Clear the search" onClick={() => setQuery('')}><Icon name="x" size={12} /></button>
            )}
          </div>
        </header>

        <div className="settings-main">
          <nav className="settings-tabs" role="tablist" aria-label="Settings sections" onKeyDown={onTabKey}>
            {visibleTabs().map((tab) => {
              const dirtyCount = tabsDirty[tab.id];
              const selected = !searching && activeTab === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  role="tab"
                  id={`settings-tab-${tab.id}`}
                  aria-selected={selected}
                  aria-controls={selected ? `settings-panel-${tab.id}` : undefined}
                  tabIndex={activeTab === tab.id ? 0 : -1}
                  className={`settings-tab-btn${selected ? ' active' : ''}`}
                  onClick={() => pickTab(tab.id)}
                >
                  <span>{tab.label}</span>
                  {dirtyCount > 0 && <span className="tab-dirty-dot" aria-hidden="true" title={`${dirtyCount} unsaved change${dirtyCount === 1 ? '' : 's'}`} />}
                  {dirtyCount > 0 && <span className="sr-only">{dirtyCount} unsaved change{dirtyCount === 1 ? '' : 's'}</span>}
                </button>
              );
            })}
          </nav>

          {searching ? (
            <div className="settings-search" role="region" aria-label={`Settings matching ${query.trim()}`}>
              <div className="settings-search-head">
                <h3>{results.length ? `${plural(results.length, 'setting')} matching “${query.trim()}”` : `No settings match “${query.trim()}”`}</h3>
                <button type="button" className="ghost small" onClick={() => setQuery('')}>Clear search</button>
              </div>
              {resultGroups.length === 0 ? (
                <p className="settings-search-empty">Try “burst”, “plate”, “strictness” or “tray”.</p>
              ) : resultGroups.map(({ section, matches }) => (
                <section className="settings-section settings-search-group" key={section.id} aria-labelledby={`settings-search-${section.id}`}>
                  <header className="settings-section-head">
                    <h3 id={`settings-search-${section.id}`}>{section.title}</h3>
                    <p className="section-hint">{tabById(section.tab)?.label}</p>
                  </header>
                  {matches.map((match) => (
                    <SettingRow
                      key={match.key}
                      field={FIELDS[match.key]}
                      value={draft[match.key]}
                      changed={draft[match.key] !== settings[match.key]}
                      onChange={(value) => setValue(match.key, value)}
                    />
                  ))}
                </section>
              ))}
            </div>
          ) : (
            <div
              className="settings-tab-content"
              role="tabpanel"
              id={`settings-panel-${activeTab}`}
              aria-labelledby={`settings-tab-${activeTab}`}
              tabIndex={0}
            >
              {activeTab === 'culling' && SECTIONS.filter((section) => section.tab === 'culling').map((section) => (
                <SettingsSection key={section.id} section={section} draft={draft} saved={settings} onChange={setValue} />
              ))}

              {activeTab === 'identification' && (
                <>
                  {SECTIONS.filter((section) => section.tab === 'identification').map((section) => (
                    section.id === 'ai-models' ? (
                      <AiSettingsCard
                        key={section.id}
                        draft={draft}
                        saved={settings}
                        models={models}
                        identifyVram={identifyVram}
                        onChange={setValue}
                        toast={toast}
                        onModelsChanged={onModelsChanged}
                      />
                    ) : (
                      <SettingsSection key={section.id} section={section} draft={draft} saved={settings} onChange={setValue} />
                    )
                  ))}

                  <details className="settings-section settings-advanced">
                    <summary>
                      <span className="summary-title" role="heading" aria-level={3}>Model benchmark</span>
                      <span className="summary-hint">Pick a sample, mark the truth and score vision models against it.</span>
                    </summary>
                    <div className="settings-advanced-body">
                      <Benchmark run={run} toast={toast} settings={draft} status={status} />
                    </div>
                  </details>
                </>
              )}

              {activeTab === 'workflow' && (
                <WorkflowSettings
                  draft={draft}
                  saved={settings}
                  identifyVram={identifyVram}
                  onChange={setValue}
                />
              )}

              {activeTab === 'metadata' && SECTIONS.filter((section) => section.tab === 'metadata').map((section) => (
                <SettingsSection key={section.id} section={section} draft={draft} saved={settings} onChange={setValue} />
              ))}

              {activeTab === 'lightroom' && SECTIONS.filter((section) => section.tab === 'lightroom').map((section) => (
                section.id === 'lightroom' ? (
                  <LightroomBridge
                    key={section.id}
                    onChange={(value) => setValue('lightroom_bridge', value)}
                    run={run}
                    toast={toast}
                  />
                ) : (
                  <SettingsSection key={section.id} section={section} draft={draft} saved={settings} onChange={setValue} />
                )
              ))}

              {activeTab === 'system' && (
                <>
                  <section className="settings-section settings-system" aria-labelledby="settings-system-head">
                    <header className="settings-section-head">
                      <h3 id="settings-system-head">Maintenance</h3>
                      <p className="section-hint">Check that everything Conrod needs is installed, clear cached previews, or reset the library. These actions never touch your original photographs.</p>
                    </header>
                    <Maintenance />
                  </section>

                  <details className="settings-section settings-advanced">
                    <summary>
                      <span className="summary-title" role="heading" aria-level={3}>Step order</span>
                      <span className="summary-hint">For testing. The order the reading steps run in, and whether they run at once.</span>
                    </summary>
                    <div className="settings-advanced-body">
                      <WorkflowSettings
                        draft={draft}
                        saved={settings}
                        identifyVram={identifyVram}
                        onChange={setValue}
                        embedded
                      />
                    </div>
                  </details>

                  <DeveloperModels draft={draft} saved={settings} onChange={setValue} />
                </>
              )}

              {activeTab === 'about' && (
                <>
                  <UpdateSection
                    info={updateInfo}
                    upToDate={upToDate}
                    error={updateError}
                    checking={checkingUpdate}
                    installing={installingUpdate}
                    progress={updateProgress}
                    version={appVersion}
                    onCheck={() => void checkForUpdates(true)}
                    onInstall={handleInstallUpdate}
                    onOpenWhatsNew={onOpenWhatsNew}
                  />
                  <AboutLibrary
                    albumCount={jobs.length}
                    totalPhotos={totalPhotos}
                    knownCount={knownCount}
                    overrides={overrides}
                    onOpenWizard={onOpenWizard}
                    onOpenKnown={() => setCatalogOpen(true)}
                  />
                </>
              )}
            </div>
          )}
        </div>
      </div>
      {saveBar}
    </div>
  );
}
