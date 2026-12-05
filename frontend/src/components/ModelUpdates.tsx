import type { InstallInfo, ModelUpdates as UpdatesSnapshot } from '../lib/types';
import { updatesView } from '../lib/modelUpdates.mjs';
import { t } from '../lib/i18n.mjs';

type Props = {
  snapshot: UpdatesSnapshot | null;
  install: InstallInfo | null;
  /** The daily check setting, as drafted. */
  enabled: boolean;
  onToggle: (on: boolean) => void;
  onCheck: () => void;
  onInstall: (id: string) => void;
  /** The update we just asked for, before its tracker entry lands. */
  pending?: string | null;
  /** The Advanced card: rows and Check now only, no setting. */
  compact?: boolean;
};

/** Newer builds of Conrod's own models: one calm row each, when Conrod last
 *  looked, Check now, and (in the plain card) the once-a-day switch. */
export function ModelUpdates({ snapshot, install, enabled, onToggle, onCheck, onInstall, pending = null, compact = false }: Props) {
  const view = updatesView(snapshot, install);
  const busy = pending !== null || Boolean(install && !install.error);
  return (
    <div className={`mu${compact ? ' compact' : ''}`}>
      {view.rows.map((row) => {
        const installing = row.state === 'installing' || pending === row.id;
        const variant = row.update.kind === 'new_variant';
        return (
          <div className={`rp-row mu-row ${row.state}${variant ? ' variant' : ''}`} key={row.id}>
            <div className="rp-main">
              <div className="rp-title">
                {!variant && <span className="mu-dot" aria-hidden="true" />}
                <span className="rp-name">{row.headline}</span>
              </div>
              <p className="rp-meta">{row.what}</p>
              {installing && row.pct != null && (
                <div className="rp-progress" role="progressbar" aria-valuenow={row.pct} aria-valuemin={0} aria-valuemax={100} aria-label={t('Updating {name}', { name: row.update.name })}>
                  <span style={{ width: `${row.pct}%` }} />
                </div>
              )}
              {row.state === 'failed' && <p className="rp-fail" role="status">{row.error}</p>}
            </div>
            <div className="rp-act">
              {installing ? (
                <button type="button" className="btn small primary" disabled>
                  <span className="mo-spin" aria-hidden="true" />
                  {row.pct == null ? t('Updating…') : t('Updating {pct}%', { pct: row.pct })}
                </button>
              ) : (
                <button type="button" className={`btn small${variant ? '' : ' primary'}`} disabled={busy} onClick={() => onInstall(row.id)}>
                  {row.state === 'failed' ? t('Try again') : variant ? t('Use this build') : t('Update')}
                </button>
              )}
            </div>
          </div>
        );
      })}
      {view.updated && <p className="mu-updated" role="status">{view.updated}</p>}
      <div className="mu-foot">
        <span className="mu-checked">
          {view.checking ? t('Checking for updates…') : view.upToDate && !view.updated ? t('Up to date. {checked}', { checked: view.checked }) : view.checked}
        </span>
        <button type="button" className="link" disabled={view.checking} onClick={onCheck}>{t('Check now')}</button>
      </div>
      {view.error && <p className="rp-fail" role="status">{view.error}</p>}
      {!compact && (
        <>
          <div className="mu-auto">
            <button type="button" className={`switch mini${enabled ? ' on' : ''}`} aria-pressed={enabled} aria-label={t('Check for model updates once a day')} onClick={() => onToggle(!enabled)} />
            <span className="mu-auto-label">{t('Check for model updates once a day')}</span>
          </div>
          <p className="rp-hint">{t('Conrod only asks huggingface.co, where its models come from, for the list of model files. Nothing about you or your photos is sent. Check now works even when this is off.')}</p>
        </>
      )}
    </div>
  );
}
