import { autoRow, otherSizeToRemove, sizeRow, sizeStateWord, SIZES } from '../lib/modelSize.mjs';
import type { InstallInfo, ModelSizeModel } from '../lib/types';
import { t } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';

type Props = {
  /** The engine's model id (`spotter`, `decider`), for the radio group name. */
  modelId: string;
  /** The engine's facts for this model (`models_status.sizes.<model>`). */
  model: ModelSizeModel | null | undefined;
  /** The `model_size` setting in the draft. */
  choice: string;
  freeBytes: number | null | undefined;
  install: InstallInfo | null | undefined;
  queue: readonly string[];
  /** The model's own switch (the Decider can be downloaded and switched off). */
  modelOn?: boolean;
  /** Pick a size (or Automatic): a settings change, saved with the page. */
  onChoose: (size: string) => void;
  onDownload: (size: string) => void;
  onRemove: (size: string) => void;
};

/** Best quality, Smaller and faster, or Automatic, for one built-in model: what
 *  each needs, which is on this PC, and one Download or Use button per size. */
export function ModelSizeChoice({ modelId, model, choice, freeBytes, install, queue, modelOn = true, onChoose, onDownload, onRemove }: Props) {
  if (!model) return null;
  const auto = autoRow(model, { choice, freeBytes });
  const rows = SIZES.map((size) => sizeRow(model, model.options.find((o) => o.size === size), {
    choice, install, queue, recommended: model.recommended, active: modelOn,
  }));
  const remove = otherSizeToRemove(model, { install, queue });
  const name = `model-size-${modelId}`;
  return (
    <div className="msz" role="radiogroup" aria-label={t('Model size')}>
      <div className={`msz-row${auto.selected ? ' on' : ''}`}>
        <input type="radio" id={`${name}-auto`} name={name} checked={auto.selected} onChange={() => onChoose('auto')} />
        <label htmlFor={`${name}-auto`} className="msz-main">
          <span className="msz-label">{auto.label}</span>
          <span className="msz-meta">{auto.detail}</span>
        </label>
      </div>
      {rows.map((row) => {
        // An installed size with the model switched off is not "On this PC": say what it is.
        const word = row.state === 'installed' && !modelOn ? t('Downloaded, switched off') : sizeStateWord(row);
        const meta = [row.state === 'installed' && !modelOn ? '' : row.download, word,
          row.recommended ? t('Recommended for your card') : ''].filter(Boolean).join(' · ');
        return (
          <div className={`msz-row ${row.state}${row.selected ? ' on' : ''}`} key={row.size}>
            <input type="radio" id={`${name}-${row.size}`} name={name} checked={row.selected} onChange={() => onChoose(row.size)} />
            <label htmlFor={`${name}-${row.size}`} className="msz-main">
              <span className="msz-label">{row.label}</span>
              <span className="msz-meta">{meta}</span>
              {row.state === 'downloading' && row.pct != null && (
                <span className="msz-progress" role="progressbar" aria-valuenow={row.pct} aria-valuemin={0} aria-valuemax={100} aria-label={t('Downloading {name}', { name: row.label })}>
                  <span style={{ width: `${row.pct}%` }} />
                </span>
              )}
              {row.error && <span className="msz-fail" role="status">{engineText(row.error)}</span>}
            </label>
            <span className="msz-act">
              {(row.actions.download || row.actions.retry) && (
                <button type="button" className="btn small primary" disabled={row.actions.disabled} onClick={() => onDownload(row.size)}>
                  {row.actions.retry ? t('Try again') : t('Download')}
                </button>
              )}
              {row.actions.use && (
                <button type="button" className="btn small" onClick={() => onChoose(row.size)}>{t('Use')}</button>
              )}
            </span>
          </div>
        );
      })}
      {remove && (
        <p className="msz-remove">
          <button type="button" className="link danger" disabled={remove.disabled} onClick={() => onRemove(remove.size)}>{remove.label}</button>
          <span className="msz-meta">{remove.hint}</span>
        </p>
      )}
    </div>
  );
}
