import { useCallback, useEffect, useState } from 'react';
import { call } from '../lib/api';
import { pluginBundleLine, pluginStatusLine } from '../lib/lightroomPlugin.mjs';
import { SettingsRow } from './SettingsFields';
import type { LightroomPluginAction, LightroomPluginStatus, SettingValue, Toaster } from '../lib/types';
import type { Runner } from '../state/hooks';
import { t } from '../lib/i18n.mjs';

type Props = {
  onChange: (value: SettingValue) => void;
  run: Runner;
  toast: Toaster;
};

/** The optional plug-in card on the Lightroom tab: one row, one button. */
export function LightroomBridge({ onChange, run, toast }: Props) {
  const [status, setStatus] = useState<LightroomPluginStatus | null>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const refresh = useCallback(async () => {
    try {
      const next = await call<LightroomPluginStatus>('lightroom_plugin_status');
      setStatus(next && typeof next === 'object' ? next : null);
      setError(null);
    } catch (e) {
      setStatus(null);
      setError(e instanceof Error ? e.message : String(e));
    }
  }, []);

  useEffect(() => { void refresh(); }, [refresh]);

  const install = () => void run(async () => {
    setBusy(true);
    try {
      const result = await call<LightroomPluginAction>('install_lightroom_plugin');
      onChange(true);
      toast(result?.updated ? t("Plug-in installed in Lightroom Classic.") : t("The plug-in is already up to date."), { tone: 'ok' });
      await refresh();
    } finally {
      setBusy(false);
    }
  });

  const remove = () => {
    if (!window.confirm(t('Remove the Conrod Bridge from Lightroom Classic? Your photos and catalog are not touched.'))) return;
    void run(async () => {
      setBusy(true);
      try {
        await call<LightroomPluginAction>('remove_lightroom_plugin');
        onChange(false);
        toast(t("Plug-in removed from Lightroom Classic."), { tone: 'ok' });
        await refresh();
      } finally {
        setBusy(false);
      }
    });
  };

  const installed = Boolean(status?.installed);
  const line = pluginStatusLine(error ? { error } : status);
  const bundle = pluginBundleLine(status);
  const blocked = busy || (!installed && status?.bundled === false);

  return (
    <section className="settings-section" aria-labelledby="settings-section-lightroom">
      <header className="settings-section-head">
        <h3 id="settings-section-lightroom">{t("Lightroom Plug-in")}</h3>
        <p className="section-hint">
          {t("Optional. Adds live flags and labels inside Lightroom Classic without re-reading metadata. Conrod reads and\n          writes the files fine without it; restart Lightroom after installing so it loads.")}</p>
      </header>
      <SettingsRow
        settingKey="lightroom_bridge"
        label={t("Lightroom Classic plug-in")}
        hint={t(line)}
        control={(
          <button
            type="button"
            className={installed ? 'ghost small' : 'secondary small'}
            disabled={blocked}
            onClick={installed ? remove : install}
          >
            {busy ? t('Working…') : installed ? t('Remove plug-in') : t('Install plug-in')}
          </button>
        )}
      />
      {bundle && <p className="muted small lightroom-plugin-note">{bundle}</p>}
    </section>
  );
}
