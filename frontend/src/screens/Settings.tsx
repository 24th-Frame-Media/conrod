import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import type { KeyboardEvent as ReactKeyboardEvent } from 'react';
import { getVersion } from '@tauri-apps/api/app';
import { openPath, openUrl } from '@tauri-apps/plugin-opener';
import { check } from '@tauri-apps/plugin-updater';
import { relaunch } from '@tauri-apps/plugin-process';
import { engine, inTauri } from '../lib/api';
import { plural } from '../lib/format';
import { updatesView } from '../lib/updates.mjs';

import {
  FIELDS, NAV, SECTIONS, albumOverrideCounts, dirtyKeys, dirtyNav, navOfSection, resolveNav, sameValue, searchFields,
  type SettingsField, type SettingsNavId,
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
  InstallKind,
  Job,
  ModelInfo,
  SettingValue,
  Settings as SettingsMap,
  Status,
  Toaster,
} from '../lib/types';
import type { Runner } from '../state/hooks';
import { AUTO, LOCALES, fmtNumber, getLocaleChoice, setLocale, t, tn } from '../lib/i18n.mjs';
import { useLocale } from '../state/useLocale';

type UpdateInfo = { version: string; notes: string | null; date: string | null };
type UpdateCardProps = {
  info: UpdateInfo | null;
  upToDate: boolean;
  error: string | null;
  checking: boolean;
  installing: boolean;
  progress: { done: number; total: number } | null;
  version: string | null;
  installKind: InstallKind;
  onCheck: () => void;
  onInstall: () => void;
  onOpenWhatsNew?: () => void;
};

function UpdateSection({ info, upToDate, error, checking, installing, progress, version, installKind, onCheck, onInstall, onOpenWhatsNew }: UpdateCardProps) {
  const flatpak = updatesView(installKind) === 'flatpak';
  const badge = checking
    ? <span className="pill-badge checking">{t("Checking…")}</span>
    : info
      ? <span className="pill-badge update-ready">{t("Update available")}</span>
      : upToDate
        ? <span className="pill-badge up-to-date">{t("Up to date")}</span>
        : error
          ? <span className="pill-badge error">{t("Could not check")}</span>
          : null;

  return (
    <section className="settings-section" aria-labelledby="settings-updates">
      <header className="settings-section-head">
        <h3 id="settings-updates">{t("App updates")}</h3>
        <p className="section-hint selectable">
          {flatpak
            ? t('Conrod is updated by Flatpak. Open your software center, or run flatpak update in a terminal.')
            : t("Signed updates install in place. Your library is untouched.")}
        </p>
      </header>
      <SettingsRow
        label={version ? t('Conrod v{version}', { version }) : 'Conrod'}
        hint={flatpak ? undefined : t("Checks the GitHub release for a signed update and installs it for you.")}
        control={flatpak ? (
          <code className="mono selectable">{t('flatpak update')}</code>
        ) : (
          <div className="settings-control-group">
            {badge}
            <button type="button" className="ghost small" disabled={checking || installing} onClick={onCheck}>
              {checking ? t('Checking…') : t('Check for updates')}
            </button>
          </div>
        )}
      />
      {!flatpak && info && (
        <SettingsRow
          label={t('Version {version} is ready', { version: info.version })}
          hint={(
            <>
              {info.date ? `${info.date.slice(0, 10)}. ` : ''}
              {info.notes ? (
                <details className="settings-notes">
                  <summary>{t("Release highlights")}</summary>
                  <div className="settings-notes-text selectable">{info.notes}</div>
                </details>
              ) : t('Signed update, installed in place.')}
            </>
          )}
          control={(
            <button type="button" className="secondary small" disabled={installing} onClick={onInstall}>
              {installing
                ? progress && progress.total > 0
                  ? t('Downloading {percent}%…', { percent: Math.round((progress.done / progress.total) * 100) })
                  : t('Installing update…')
                : t('Install update and restart')}
            </button>
          )}
        />
      )}
      {!flatpak && error && (
        <SettingsRow label={t('Update check')} hint={t('Could not check for updates: {error}', { error })} control={null} />
      )}
      <SettingsRow
        label={t("Release notes")}
        hint={t("What changed in each version.")}
        control={(
          <div className="settings-control-group">
            <button type="button" className="ghost small" onClick={() => onOpenWhatsNew?.()}>{t("What's new")}</button>
            <button type="button" className="ghost small" onClick={() => void openUrl('https://github.com/24th-Frame-Media/conrod/releases')}>
              {t("Releases")}</button>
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
  useLocale();
  return (
    <>
      <section className="settings-section" aria-labelledby="settings-about-language">
        <header className="settings-section-head">
          <h3 id="settings-about-language">{t('Language')}</h3>
          <p className="section-hint selectable">{t('Conrod\u2019s own words. The change applies at once; your photos are not touched.')}</p>
        </header>
        <SettingsRow
          label={t('Language')}
          hint={t('Automatic follows the language this computer is set to.')}
          control={(
            <select
              className="settings-value"
              aria-label={t('Language')}
              value={getLocaleChoice()}
              onChange={(e) => { setLocale(e.target.value as Parameters<typeof setLocale>[0]); }}
            >
              <option value={AUTO}>{t('Automatic')}</option>
              {LOCALES.map((locale) => <option key={locale.code} value={locale.code}>{locale.name}</option>)}
            </select>
          )}
        />
      </section>
      <section className="settings-section" aria-labelledby="settings-about-setup">
        <header className="settings-section-head">
          <h3 id="settings-about-setup">{t("Set up Conrod")}</h3>
          <p className="section-hint selectable">{t("Tell Conrod what you shoot and it tunes what it looks for, reads and how picky it is.")}</p>
        </header>
        <SettingsRow
          label={t("Shoot types and defaults")}
          hint={t("Albums keep their own choices.")}
          control={(
            <button type="button" className="ghost small" onClick={onOpenWizard} disabled={!onOpenWizard}>
              {t("Set up Conrod again")}</button>
          )}
        />
      </section>

      <section className="settings-section" aria-labelledby="settings-about-library">
        <header className="settings-section-head">
          <h3 id="settings-about-library">{t("This library")}</h3>
          <p className="section-hint selectable">{t("Albums and photos Conrod has already imported.")}</p>
        </header>
        <SettingsRow label={t('Albums')} control={<span className="settings-value">{fmtNumber(albumCount)}</span>} />
        <SettingsRow label={t('Photos')} control={<span className="settings-value">{fmtNumber(totalPhotos)}</span>} />
        <SettingsRow
          label={t("Known vehicles")}
          hint={t("Names Conrod has read before, so it can fill blanks next time.")}
          control={(
            <div className="settings-control-group">
              <span className="settings-value">{knownCount === null ? t('None') : fmtNumber(knownCount)}</span>
              <button type="button" className="ghost small" onClick={onOpenKnown}>{t("Open known vehicles")}</button>
            </div>
          )}
        />
      </section>

      <section className="settings-section" aria-labelledby="settings-about-overrides">
        <header className="settings-section-head">
          <h3 id="settings-about-overrides">{t("Album overrides")}</h3>
          <p className="section-hint selectable">{t("Albums whose own value differs from these defaults.")}</p>
        </header>
        {overrides.map((override) => (
          <SettingsRow
            key={override.key}
            label={t(override.label)}
            control={(
              <span className={`settings-value${override.count ? '' : ' is-muted'}`}>
                {override.count ? tn('{n} album', '{n} albums', override.count, { n: override.count }) : t('defaults')}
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
  openTab?: { id: string; nonce: number };
  /** Dev instance info; the amber data-home banner only renders when present. */
  dev?: DevInfo | null;
  /** How this copy was installed; a Flatpak updates through Flatpak itself. */
  installKind?: InstallKind;
  /** This desktop has a tray icon; false makes Close to tray unavailable. */
  trayAvailable?: boolean;
};

/** Settings shared with the Python library; Save writes the whole block back. */
export function Settings({ settings, identifyVram = null, onSaved, run, toast, jobs = [], models = [], onModelsChanged, status, onOpenWhatsNew, onOpenWizard, openTab, dev, installKind = 'standard', trayAvailable = true }: Props) {
  const [draft, setDraft] = useState<SettingsMap>(settings);
  useEffect(() => setDraft(settings), [settings]);

  // A section id, or an old tab id (`identification`, `system`...): both open the right section.
  const [activeNav, setActiveNav] = useState<SettingsNavId>(() => resolveNav(openTab?.id ?? 'culling').id);
  useEffect(() => { if (openTab) setActiveNav(resolveNav(openTab.id).id); }, [openTab]);
  const [query, setQuery] = useState('');
  const [catalogOpen, setCatalogOpen] = useState(false);
  const [knownCount, setKnownCount] = useState<number | null>(null);

  const pending = useRef<Awaited<ReturnType<typeof check>> | null>(null);
  // One automatic check per visit: `checkForUpdates` changes identity when the
  // version lands, and must not fire the GitHub check a second time.
  const autoCheckedUpdate = useRef(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [upToDate, setUpToDate] = useState(false);
  const [updateError, setUpdateError] = useState<string | null>(null);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<{ done: number; total: number } | null>(null);
  const [appVersion, setAppVersion] = useState<string | null>(null);
  const flatpak = updatesView(installKind) === 'flatpak';

  useEffect(() => {
    if (inTauri) void getVersion().then(setAppVersion);
  }, []);

  const refreshKnown = useCallback(() => {
    void engine.known().then((rows) => setKnownCount(rows.length)).catch(() => {});
  }, []);

  useEffect(() => { refreshKnown(); }, [catalogOpen, refreshKnown]);

  const checkForUpdates = useCallback(async (force = false) => {
    if (!inTauri || flatpak) return;
    setCheckingUpdate(true);
    setUpdateError(null);
    try {
      const found = await check();
      pending.current = found;
      if (found) {
        setUpdateInfo({ version: found.version, notes: found.body ?? null, date: found.date ?? null });
        setUpToDate(false);
        if (force) toast(t('Update available: v{version}', { version: found.version }), { tone: 'ok' });
      } else {
        setUpdateInfo(null);
        setUpToDate(true);
        if (force) toast(appVersion ? t('Conrod is up to date (v{version}).', { version: appVersion }) : t('Conrod is up to date.'), { tone: 'ok' });
      }
    } catch (e) {
      setUpdateError(String(e));
      setUpToDate(false);
      if (force) toast(String(e), { tone: 'error' });
    } finally {
      setCheckingUpdate(false);
    }
  }, [toast, appVersion, flatpak]);

  useEffect(() => {
    if (flatpak || autoCheckedUpdate.current) return;
    autoCheckedUpdate.current = true;
    void checkForUpdates(false);
  }, [checkForUpdates, flatpak]);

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
      toast(t("Update installed. Restarting Conrod…"), { tone: 'ok' });
      await relaunch();
    } catch (e) {
      setInstallingUpdate(false);
      setUpdateProgress(null);
      toast(String(e), { tone: 'error' });
    }
  });

  const changed = useMemo(() => dirtyKeys(draft, settings), [draft, settings]);
  const navDirty = useMemo(() => dirtyNav(draft, settings), [draft, settings]);
  const changedCount = changed.length;
  const dirtyTabsNamed = NAV.filter((n) => navDirty[n.id] > 0).map((n) => n.label);
  const nav = resolveNav(activeNav);
  const sectionsOf = (id: SettingsNavId) => SECTIONS.filter((section) => navOfSection(section) === id);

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

  // A stored value stays as it is; the row only says the machine cannot use it.
  const rowProps = useCallback((field: SettingsField) => (
    field.key === 'close_to_tray' && !trayAvailable
      ? {
          disabled: true,
          hintOverride: t('This desktop has no tray icon, so Conrod quits when you close the window.'),
        }
      : undefined
  ), [trayAvailable]);

  const save = () => void run(async () => {
    onSaved(await engine.saveSettings(draft));
    toast(t("Settings saved."), { tone: 'ok' });
    onModelsChanged?.();
  });

  const discard = () => setDraft(settings);

  const pickTab = (id: SettingsNavId) => {
    setQuery('');
    setActiveNav(id);
  };

  const onTabKey = (e: ReactKeyboardEvent<HTMLElement>) => {
    const ids = NAV.map((n) => n.id);
    const at = ids.indexOf(activeNav);
    let next = -1;
    if (e.key === 'ArrowDown') next = (at + 1) % ids.length;
    else if (e.key === 'ArrowUp') next = (at - 1 + ids.length) % ids.length;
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
          ? <><b>{tn('{n} unsaved change', '{n} unsaved changes', changedCount, { n: changedCount })}</b>{dirtyTabsNamed.length > 0 && <span className="muted"> {t("in")} {dirtyTabsNamed.map((n) => t(n)).join(', ')}</span>}</>
          : t("All changes saved")}
      </span>
      <span className="spacer" />
      <button type="button" className="ghost" disabled={!changedCount} onClick={discard}>{t("Discard")}</button>
      <button type="button" className="primary" disabled={!changedCount} onClick={save}>{t("Save changes")}</button>
    </footer>
  );

  if (catalogOpen) {
    return (
      <div className="screen settings-screen">
        <div className="settings-catalog-view">
          <div className="settings-catalog-bar">
            <button type="button" className="ghost small" onClick={() => setCatalogOpen(false)}>{'← '}{t('Back to settings')}</button>
            <span className="muted small">{knownCount === null ? t("Known vehicles") : tn('{n} known vehicle', '{n} known vehicles', knownCount, { n: knownCount })}</span>
          </div>
          <div className="settings-catalog-body">
            <Known run={run} toast={toast} onCount={setKnownCount} />
          </div>
        </div>
        {saveBar}
      </div>
    );
  }

  return (
    <div className="screen settings-screen">
      {dev && (
        <div className="dev-banner">
          <span className="dev-flag">DEV</span>
          <span className="selectable">Development instance: albums, settings and cache live in <code className="mono">{dev.home}</code>{t(". Your production library (")}<code className="mono">~/.conrod</code>{t(") is untouched.")}</span>
          <button type="button" className="ghost small" onClick={() => { if (inTauri) void openPath(dev.path).catch(() => undefined); }}>{t("Open data folder")}</button>
        </div>
      )}
      <div className="settings-body">
        <aside className="settings-nav">
          <div className="settings-find">
            <input
              type="search"
              aria-label={t("Find a setting")}
              placeholder={t("Find a setting…")}
              value={query}
              spellCheck={false}
              onChange={(e) => setQuery(e.target.value)}
              onKeyDown={(e) => { if (e.key === 'Escape') setQuery(''); }}
            />
            {query && (
              <button type="button" className="ghost small settings-find-clear" aria-label={t("Clear the search")} onClick={() => setQuery('')}><Icon name="x" size={12} /></button>
            )}
          </div>
          <nav className="settings-tabs" role="tablist" aria-orientation="vertical" aria-label={t("Settings sections")} onKeyDown={onTabKey}>
            {NAV.map((entry) => {
              const dirtyCount = navDirty[entry.id];
              const selected = !searching && activeNav === entry.id;
              return (
                <button
                  key={entry.id}
                  type="button"
                  role="tab"
                  id={`settings-tab-${entry.id}`}
                  aria-selected={selected}
                  aria-controls={selected ? `settings-panel-${entry.id}` : undefined}
                  tabIndex={activeNav === entry.id ? 0 : -1}
                  className={`settings-tab-btn${selected ? ' active' : ''}`}
                  title={t(entry.hint)}
                  onClick={() => pickTab(entry.id)}
                >
                  <span>{t(entry.label)}</span>
                  {dirtyCount > 0 && <span className="tab-dirty-dot" aria-hidden="true" title={tn('{n} unsaved change', '{n} unsaved changes', dirtyCount, { n: dirtyCount })} />}
                  {dirtyCount > 0 && <span className="sr-only">{tn('{n} unsaved change', '{n} unsaved changes', dirtyCount, { n: dirtyCount })}</span>}
                </button>
              );
            })}
          </nav>
        </aside>

        <div className="settings-scroll">
          <div className="settings-page">
            <header className="settings-head">
              <div className="settings-title">
                <h2>{searching ? t("Settings") : t(nav.label)}</h2>
                {nav.id !== 'about' && nav.id !== 'maintenance' && <p className="lede settings-scope-line">{t("Defaults for new imports. Albums keep their own choices.")}</p>}
              </div>
            </header>

            {searching ? (
              <div className="settings-search" role="region" aria-label={t('Settings matching {query}', { query: query.trim() })}>
                <div className="settings-search-head">
                  <h3>{results.length ? t('{settings} matching “{query}”', { settings: plural(results.length, 'setting'), query: query.trim() }) : t('No settings match “{query}”', { query: query.trim() })}</h3>
                  <button type="button" className="ghost small" onClick={() => setQuery('')}>{t("Clear search")}</button>
                </div>
                {resultGroups.length === 0 ? (
                  <p className="settings-search-empty">{t("Try “burst”, “plate”, “strictness” or “tray”.")}</p>
                ) : resultGroups.map(({ section, matches }) => (
                  <section className="settings-section settings-search-group" key={section.id} aria-labelledby={`settings-search-${section.id}`}>
                    <header className="settings-section-head">
                      <h3 id={`settings-search-${section.id}`}>{t(section.title)}</h3>
                      <p className="section-hint">{t(resolveNav(navOfSection(section)).label)}</p>
                    </header>
                    {matches.map((match) => (
                      <SettingRow
                        key={match.key}
                        field={FIELDS[match.key]}
                        value={draft[match.key]}
                        changed={!sameValue(draft[match.key], settings[match.key])}
                        {...(rowProps(FIELDS[match.key]) ?? {})}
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
                id={`settings-panel-${activeNav}`}
                aria-labelledby={`settings-tab-${activeNav}`}
                tabIndex={0}
              >
                {(activeNav === 'culling' || activeNav === 'new-imports' || activeNav === 'files') && sectionsOf(activeNav).map((section) => (
                  <SettingsSection key={section.id} section={section} draft={draft} saved={settings} onChange={setValue} rowProps={rowProps} />
                ))}

                {activeNav === 'photo-reading' && (
                  <>
                    {sectionsOf('photo-reading').map((section) => (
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
                        <SettingsSection key={section.id} section={section} draft={draft} saved={settings} onChange={setValue} rowProps={rowProps} />
                      )
                    ))}

                    <details className="settings-section settings-advanced">
                      <summary>
                        <span className="summary-title" role="heading" aria-level={3}>{t("Model benchmark")}</span>
                        <span className="summary-hint">{t("Pick a sample, mark what is right, and score vision models against it.")}</span>
                      </summary>
                      <div className="settings-advanced-body">
                        <Benchmark run={run} toast={toast} settings={draft} status={status} />
                      </div>
                    </details>
                  </>
                )}

                {activeNav === 'lightroom' && sectionsOf('lightroom').map((section) => (
                  section.id === 'lightroom' ? (
                    <LightroomBridge
                      key={section.id}
                      onChange={(value) => setValue('lightroom_bridge', value)}
                      run={run}
                      toast={toast}
                    />
                  ) : (
                    <SettingsSection key={section.id} section={section} draft={draft} saved={settings} onChange={setValue} rowProps={rowProps} />
                  )
                ))}

                {activeNav === 'maintenance' && (
                  <section className="settings-section settings-system" aria-labelledby="settings-system-head">
                    <header className="settings-section-head">
                      <h3 id="settings-system-head">{t("Maintenance")}</h3>
                      <p className="section-hint">{t("Check that everything Conrod needs is downloaded, clear saved previews, or reset the library. None of these touch your photos.")}</p>
                    </header>
                    <Maintenance />
                  </section>
                )}

                {activeNav === 'about' && (
                  <>
                    <UpdateSection
                      info={updateInfo}
                      upToDate={upToDate}
                      error={updateError}
                      checking={checkingUpdate}
                      installing={installingUpdate}
                      progress={updateProgress}
                      version={appVersion}
                      installKind={installKind}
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

                {activeNav === 'advanced' && (
                  <>
                    <WorkflowSettings
                      draft={draft}
                      saved={settings}
                      identifyVram={identifyVram}
                      onChange={setValue}
                    />
                    <DeveloperModels draft={draft} saved={settings} onChange={setValue} />
                  </>
                )}
              </div>
            )}
          </div>
        </div>
      </div>
      {saveBar}
    </div>
  );
}
