import { useState, useEffect } from 'react';
import { call } from '../lib/api';
import { Confirm } from './basics';
import { SettingsRow } from './SettingsFields';
import { useRun } from '../state/hooks';
import { useToast } from '../state/toast';
import { t } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';

type CacheEntry = { files: number; bytes: number };
type CacheInfo = { thumbs: CacheEntry; previews: CacheEntry; crops: CacheEntry; orphaned: CacheEntry; total: CacheEntry };

const mb = (bytes: number) => `${(Number(bytes) / (1024 * 1024)).toFixed(1)} MB`;

/** Diagnostics, cache and the library reset. The Settings page supplies the heading. */
export function Maintenance() {
  const run = useRun();
  const toast = useToast();
  const [cache, setCache] = useState<CacheInfo | null>(null);
  const [health, setHealth] = useState<{ name: string; ready: boolean; detail?: string }[]>([]);
  const [clear, setClear] = useState<string | null>(null);

  useEffect(() => {
    void call<CacheInfo>('cache_info').then(setCache).catch(() => {});
  }, []);

  const cacheHint = cache
    ? t('{files} cached files · {size} MB · {thumbs} thumbnails · {previews} previews · {crops} crops · {orphaned} unused', {
      files: cache.total.files.toLocaleString(),
      size: (cache.total.bytes / (1024 * 1024)).toFixed(1),
      thumbs: cache.thumbs.files.toLocaleString(),
      previews: cache.previews.files.toLocaleString(),
      crops: cache.crops.files.toLocaleString(),
      orphaned: cache.orphaned.files.toLocaleString(),
    })
    : t('See how much space thumbnails, previews and temporary files use.');

  const clearCache = (what: 'orphaned' | 'previews') => {
    void run(async () => {
      const result = await call<{ removed: number; freed: number }>('cache_clear', { [what]: true });
      setCache(await call<CacheInfo>('cache_info'));
      const removed = Number(result?.removed) || 0;
      if (removed > 0) {
        toast(t('Removed {files} files · freed {size}', { files: removed.toLocaleString(), size: mb(result.freed) }), { tone: 'ok' });
      } else {
        toast(t('Nothing to clear.'), { tone: 'ok' });
      }
    });
    setClear(null);
  };

  return (
    <div className="maintenance-group">
      <SettingsRow
        label={t("Setup")}
        hint={t("Check that everything Conrod needs is installed.")}
        control={(
          <div className="maintenance-btn-row">
            <button
              type="button"
              className="ghost small"
              onClick={() => void run(async () => setHealth(await call('health')))}
            >
              {t("Check setup")}</button>
            <button
              type="button"
              className="ghost small"
              onClick={() => void run(async () => { await call('install_models'); setHealth(await call('health')); })}
            >
              {t("Install what is missing")}</button>
          </div>
        )}
      />

      {health.length > 0 && (
        <div className="health-list">
          {health.map((h) => (
            <div className={`health-item ${h.ready ? 'ready' : 'missing'}`} key={h.name}>
              <span className={`health-dot ${h.ready ? 'dot-ready' : 'dot-missing'}`} aria-hidden="true" />
              <span className="health-name">{engineText(h.name)}</span>
              <span className="health-detail muted small">{engineText(h.detail) || (h.ready ? t('Ready') : t('Not downloaded'))}</span>
            </div>
          ))}
        </div>
      )}

      <SettingsRow
        label={t("Cache and storage")}
        hint={cacheHint}
        control={(
          <div className="maintenance-btn-row">
            <button
              type="button"
              className="ghost small"
              onClick={() => void run(async () => setCache(await call<CacheInfo>('cache_info')))}
            >
              {t("Refresh usage")}</button>
            <button type="button" className="ghost small" disabled={Boolean(cache && cache.orphaned.files === 0)} onClick={() => setClear('orphaned')}>
              {t("Clear unused cache")}</button>
            <button type="button" className="ghost small" disabled={Boolean(cache && cache.previews.files === 0)} onClick={() => setClear('previews')}>
              {t("Clear previews")}</button>
          </div>
        )}
      />

      <SettingsRow
        className="settings-danger-row"
        label={<span className="danger-text">{t("Reset library data")}</span>}
        hint={t("Removes scanned albums, detections and ratings. Your original RAW and JPEG files are never modified or deleted.")}
        control={(
          <button type="button" className="danger small" onClick={() => setClear('all')}>
            {t("Reset library…")}</button>
        )}
      />

      {clear && (
        <Confirm
          title={clear === 'all' ? t('Reset the library?') : t('Clear cached files?')}
          action={clear === 'all' ? t('Reset everything') : t('Clear cache')}
          onCancel={() => setClear(null)}
          onConfirm={() => {
            if (clear === 'all') {
              void run(async () => {
                await call('reset_all');
                setCache(await call<CacheInfo>('cache_info'));
              });
              setClear(null);
            } else if (clear === 'orphaned' || clear === 'previews') {
              clearCache(clear);
            }
          }}
        >
          <p>
            {clear === 'all'
              ? t("All albums, keeper stacks and review markers will be removed. Known vehicles, learned focus models and original photo files will remain untouched.")
              : t("Cached previews and temporary files will be purged. High-resolution previews are re-created whenever you inspect photos.")}
          </p>
        </Confirm>
      )}
    </div>
  );
}
