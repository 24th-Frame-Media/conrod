import type { KeyboardEvent, ReactNode } from 'react';
import type { SettingsField, SettingsFieldOption, SettingsSection } from '../lib/settings.mjs';
import { fieldsOf, moveIdentifyStage, normalizeIdentifyOrder, sameValue } from '../lib/settings.mjs';
import type { SettingValue } from '../lib/types';
import { ShootTypeSelect } from './ShootTypeSelect';
import { Icon } from './basics';
import { t, tn, tx } from '../lib/i18n.mjs';

type SegmentedProps = {
  options: readonly SettingsFieldOption[];
  value: string;
  onChange: (next: string) => void;
  labelId?: string;
  label?: string;
  describedBy?: string;
  swatches?: boolean;
};

/** Arrow-key aware radio group, used for strictness and the provider strategy. */
export function Segmented({ options, value, onChange, labelId, label, describedBy, swatches }: SegmentedProps) {
  const index = options.findIndex((option) => option.id === value);
  const known = index >= 0;

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>) => {
    const step = e.key === 'ArrowRight' || e.key === 'ArrowDown' ? 1 : e.key === 'ArrowLeft' || e.key === 'ArrowUp' ? -1 : 0;
    if (!step || options.length === 0) return;
    e.preventDefault();
    const next = (Math.max(index, 0) + step + options.length) % options.length;
    onChange(options[next].id);
    e.currentTarget.querySelectorAll<HTMLButtonElement>('[role="radio"]')[next]?.focus();
  };

  return (
    <div
      className="segmented"
      role="radiogroup"
      aria-labelledby={labelId}
      aria-label={labelId ? undefined : label}
      aria-describedby={describedBy}
      onKeyDown={onKeyDown}
    >
      {options.map((option, i) => {
        const active = option.id === value;
        return (
          <button
            key={option.id}
            type="button"
            role="radio"
            aria-checked={active}
            tabIndex={active || (!known && i === 0) ? 0 : -1}
            className={`segmented-btn${active ? ' active' : ''}`}
            onClick={() => onChange(option.id)}
          >
            {swatches && option.id !== 'None' && <span className={`label-dot label-${option.id.toLowerCase()}`} aria-hidden="true" />}
            {t(option.name)}
          </button>
        );
      })}
    </div>
  );
}

type SettingsRowProps = {
  label: ReactNode;
  hint?: ReactNode;
  control: ReactNode;
  changed?: boolean;
  settingKey?: string;
  labelId?: string;
  hintId?: string;
  htmlFor?: string;
  className?: string;
};

/** The shared settings row: wording and help on the left, one control on the right. */
export function SettingsRow({ label, hint, control, changed = false, settingKey, labelId, hintId, htmlFor, className }: SettingsRowProps) {
  return (
    <div className={`setting${changed ? ' is-dirty' : ''}${className ? ` ${className}` : ''}`} data-setting={settingKey}>
      <div className="setting-copy">
        {htmlFor
          ? <label className="label" id={labelId} htmlFor={htmlFor}>{label}</label>
          : <span className="label" id={labelId}>{label}</span>}
        {hint && <p className="hint" id={hintId}>{hint}</p>}
      </div>
      <div className="setting-control">{control}</div>
    </div>
  );
}

type SettingRowProps = {
  field: SettingsField;
  value: SettingValue;
  changed: boolean;
  onChange: (value: SettingValue) => void;
  /** The control cannot be used on this machine; a toggle shows unchecked. */
  disabled?: boolean;
  /** Replaces `field.hint` when the control is unavailable. */
  hintOverride?: string;
};

/** One labelled control. Everything gets an id, a label and a hint association. */
export function SettingRow({ field, value, changed, onChange, disabled = false, hintOverride }: SettingRowProps) {
  const id = `setting-${field.key}`;
  const labelId = `${id}-label`;
  const hint = hintOverride ?? (field.hint ? t(field.hint) : undefined);
  const hintId = hint ? `${id}-hint` : undefined;
  const segmented = field.kind === 'segmented';

  const copy = (
    <>
      {t(field.label)}
      {disabled && <span className="setting-unavailable">{t("Unavailable")}</span>}
      {field.album && (
        <span className="setting-scope" title={t("Each album can override this")}>{t("per album")}</span>
      )}
      {changed && <span className="sr-only">{t(", unsaved change")}</span>}
    </>
  );

  let control: ReactNode;
  if (field.kind === 'toggle') {
    control = (
      <input
        id={id}
        type="checkbox"
        role="switch"
        checked={!disabled && Boolean(value)}
        disabled={disabled}
        aria-describedby={hintId}
        onChange={(e) => onChange(e.target.checked)}
      />
    );
  } else if (field.kind === 'number') {
    control = (
      <span className={`setting-input${field.unit ? ' has-unit' : ''}`}>
        <input
          id={id}
          type="number"
          step="any"
          value={typeof value === 'number' ? value : ''}
          aria-describedby={hintId}
          onChange={(e) => onChange(e.target.value === '' ? 0 : Number(e.target.value))}
        />
        {field.unit && <span className="setting-unit" aria-hidden="true">{field.unit}</span>}
      </span>
    );
  } else if (field.kind === 'segmented') {
    control = (
      <Segmented
        options={field.options ?? []}
        value={String(value ?? '')}
        onChange={onChange}
        labelId={labelId}
        describedBy={hintId}
        swatches={field.key === 'pick_label'}
      />
    );
  } else if (field.kind === 'profile') {
    control = (
      <ShootTypeSelect
        id={id}
        label={field.label}
        value={String(value ?? '')}
        onChange={onChange}
      />
    );
  } else if (field.kind === 'workflow') {
    const order = normalizeIdentifyOrder(Array.isArray(value) ? value : null);
    const names: Record<string, string> = { ocr: tx('OCR'), decision: tx('Decider'), vision: tx('Vision') };
    control = (
      <div className="wf-inline-order" role="group" aria-labelledby={labelId}>
        {order.map((stage, i) => (
          <button
            key={stage}
            type="button"
            className="ghost small mono"
            title={i > 0 ? t('Move {stage} earlier', { stage: t(names[stage]) }) : t('{stage} runs first', { stage: t(names[stage]) })}
            disabled={i === 0}
            onClick={() => onChange(moveIdentifyStage(order, stage, -1))}
          >
            {i + 1}. {names[stage] ?? stage}{i > 0 && <> <Icon name="arrowUp" size={12} /></>}
          </button>
        ))}
      </div>
    );
  } else {
    control = (
      <input
        id={id}
        type="text"
        value={String(value ?? '')}
        spellCheck={false}
        aria-describedby={hintId}
        onChange={(e) => onChange(e.target.value)}
      />
    );
  }

  return (
    <SettingsRow
      settingKey={field.key}
      changed={changed}
      className={disabled ? 'is-disabled' : undefined}
      label={copy}
      labelId={labelId}
      hintId={hintId}
      htmlFor={segmented ? undefined : id}
      hint={hint}
      control={control}
    />
  );
}

type SettingsSectionProps = {
  section: SettingsSection;
  draft: Record<string, SettingValue>;
  saved: Record<string, SettingValue>;
  onChange: (key: string, value: SettingValue) => void;
  /** Per-field overrides: an unavailable control, and the hint that says why. */
  rowProps?: (field: SettingsField) => { disabled?: boolean; hintOverride?: string } | undefined;
  children?: ReactNode;
};

/** A card of related settings; advanced cards are a fold. */
export function SettingsSection({ section, draft, saved, onChange, rowProps, children }: SettingsSectionProps) {
  const fields = fieldsOf(section.id).filter((field) => draft[field.key] !== undefined);
  if (fields.length === 0 && !children) return null;

  const headingId = `settings-section-${section.id}`;
  const hintId = section.hint ? `${headingId}-hint` : undefined;
  const changed = fields.filter((field) => !sameValue(draft[field.key], saved[field.key])).length;
  const rows = fields.map((field) => {
    const extra = rowProps?.(field);
    return (
      <SettingRow
        key={field.key}
        field={field}
        value={draft[field.key]}
        changed={!sameValue(draft[field.key], saved[field.key])}
        disabled={extra?.disabled}
        hintOverride={extra?.hintOverride}
        onChange={(value) => onChange(field.key, value)}
      />
    );
  });

  if (section.advanced) {
    return (
      <details className="settings-section settings-advanced" aria-labelledby={headingId} aria-describedby={hintId}>
        <summary>
          <span className="summary-title" role="heading" aria-level={3} id={headingId}>{t(section.title)}</span>
          {section.hint && <span className="summary-hint" id={hintId}>{t(section.hint)}</span>}
          {changed > 0 && <span className="tab-dirty-dot" aria-label={tn('1 unsaved change', '{n} unsaved changes', changed, { n: changed })} />}
        </summary>
        <div className="settings-advanced-body">
          {rows}
          {children}
        </div>
      </details>
    );
  }

  return (
    <section className="settings-section" aria-labelledby={headingId} aria-describedby={hintId}>
      <header className="settings-section-head">
        <h3 id={headingId}>{t(section.title)}</h3>
        {section.hint && <p className="section-hint" id={hintId}>{t(section.hint)}</p>}
      </header>
      {rows}
      {children}
    </section>
  );
}
