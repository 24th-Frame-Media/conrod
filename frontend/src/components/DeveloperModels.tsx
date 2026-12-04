import { useEffect, useMemo, useState } from 'react';
import { engine } from '../lib/api';
import { FIELDS } from '../lib/settings.mjs';
import { SettingRow } from './SettingsFields';
import type { ModelOverrides, SettingValue, Settings as SettingsMap } from '../lib/types';

const SHOW_KEY = 'conrod-show-developer-options';

const VLM_KEYS = [
  'vlm_override_model',
  'vlm_override_mmproj',
  'vlm_override_prompt',
  'vlm_override_name',
];
const DECIDER_KEYS = ['decider_override_model', 'decider_override_mmproj', 'decider_override_name'];

type Props = {
  draft: SettingsMap;
  saved: SettingsMap;
  onChange: (key: string, value: SettingValue) => void;
};

/** Developer model overrides, hidden behind a deliberate toggle. Nothing here
 *  is needed by an ordinary photographer; a wrong path falls back with a warning. */
export function DeveloperModels({ draft, saved, onChange }: Props) {
  const [shown, setShown] = useState(() => {
    try { return localStorage.getItem(SHOW_KEY) === '1'; } catch { return false; }
  });
  const [status, setStatus] = useState<ModelOverrides | null>(null);
  const [error, setError] = useState<string | null>(null);

  const signature = useMemo(
    () => [...VLM_KEYS, ...DECIDER_KEYS].map((key) => String(saved[key] ?? '')).join('|'),
    [saved],
  );

  useEffect(() => {
    if (!shown) return;
    let cancelled = false;
    setError(null);
    engine.modelOverrides()
      .then((next) => { if (!cancelled) setStatus(next); })
      .catch((e) => { if (!cancelled) setError(String(e)); });
    return () => { cancelled = true; };
  }, [shown, signature]);

  const toggle = (next: boolean) => {
    setShown(next);
    try { localStorage.setItem(SHOW_KEY, next ? '1' : '0'); } catch { /* private mode */ }
  };

  const reset = (keys: string[]) => {
    for (const key of keys) onChange(key, '');
  };

  return (
    <section className="settings-section settings-developer" aria-labelledby="settings-developer-head">
      <header className="settings-section-head">
        <h3 id="settings-developer-head">Developer</h3>
        <p className="section-hint">Override the models Conrod ships with. Only for testing a new GGUF or prompt.</p>
      </header>
      <label className="setting">
        <span className="setting-copy">
          <span className="label">Show developer options</span>
          <span className="hint">Changes the built-in model and prompt. Can break output parsing; leave off unless you mean it.</span>
        </span>
        <span className="setting-control">
          <input
            type="checkbox"
            role="switch"
            checked={shown}
            aria-label="Show developer options"
            onChange={(e) => toggle(e.target.checked)}
          />
        </span>
      </label>
      {shown && (
        <>
          <section className="settings-section settings-developer-slot" aria-labelledby="developer-vlm">
            <header className="settings-section-head">
              <h4 id="developer-vlm">Spotter (vision)</h4>
              <p className="section-hint selectable">
                {error ? `Could not read the override status: ${error}` : status
                  ? `${status.vlm.overridden ? 'Overridden' : 'Default'}: ${status.vlm.name || status.vlm.model}`
                  : 'Checking the effective model…'}
              </p>
            </header>
            {status?.vlm.warnings.map((warning) => (
              <p className="setting-warning selectable" key={warning} role="alert">{warning}</p>
            ))}
            {VLM_KEYS.map((key) => (
              <SettingRow
                key={key}
                field={FIELDS[key]}
                value={draft[key]}
                changed={draft[key] !== saved[key]}
                onChange={(value) => onChange(key, value)}
              />
            ))}
            <button type="button" className="ghost small" onClick={() => reset(VLM_KEYS)}>Reset to default</button>
          </section>

          <section className="settings-section settings-developer-slot" aria-labelledby="developer-decider">
            <header className="settings-section-head">
              <h4 id="developer-decider">Decision model</h4>
              <p className="section-hint selectable">
                {status
                  ? `${status.decider.overridden ? 'Overridden' : 'Default (Conrod Decider)'}${status.decider.model ? `: ${status.decider.name || status.decider.model}` : ''}`
                  : 'Checking the effective model…'}
              </p>
            </header>
            {status?.decider.warnings.map((warning) => (
              <p className="setting-warning selectable" key={warning} role="alert">{warning}</p>
            ))}
            {DECIDER_KEYS.map((key) => (
              <SettingRow
                key={key}
                field={FIELDS[key]}
                value={draft[key]}
                changed={draft[key] !== saved[key]}
                onChange={(value) => onChange(key, value)}
              />
            ))}
            <button type="button" className="ghost small" onClick={() => reset(DECIDER_KEYS)}>Reset to default</button>
          </section>

          <p className="section-hint selectable">Overriding a model can break output parsing. An empty field uses the default; a path that cannot be read is ignored with a warning and falls back.</p>
        </>
      )}
    </section>
  );
}
