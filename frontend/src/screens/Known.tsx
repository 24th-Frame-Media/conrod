import { useCallback, useEffect, useMemo, useRef, useState, type FormEvent } from 'react';
import { Confirm, Empty, FilePick, Icon } from '../components/basics';
import { call, engine } from '../lib/api';
import type { KnownVehicle, Toaster } from '../lib/types';
import type { Runner } from '../state/hooks';
import { t, tn } from '../lib/i18n.mjs';

const FIELDS = ['make', 'model', 'colour', 'team', 'race_number', 'driver', 'country'] as const;
/** Column names in the house Title case, not the lowercase field ids. */
const FIELD_LABELS: Record<(typeof FIELDS)[number], string> = {
  make: t('Make'), model: t('Model'), colour: t('Colour'), team: t('Team'),
  race_number: t('Race number'), driver: t('Driver'), country: t('Country'),
};
const ALL_FIELDS = ['plate', ...FIELDS] as const;

/** A text cell that saves when it loses focus; Enter commits, Escape puts the old value back. */
function Cell({
  value,
  onSave,
  className,
}: {
  value: string;
  onSave: (v: string) => void;
  className?: string;
}) {
  const [text, setText] = useState(value);
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => setText(value), [value]);

  return (
    <input
      ref={ref}
      className={className}
      value={text}
      spellCheck={false}
      aria-label={t("value")}
      onChange={(e) => setText(e.target.value)}
      onKeyDown={(e) => {
        if (e.key === 'Enter') ref.current?.blur();
        if (e.key === 'Escape') {
          setText(value);
          ref.current?.blur();
        }
      }}
      onBlur={() => {
        if (text !== value) onSave(text);
      }}
    />
  );
}

/** Interactive modal to resolve conflicting or duplicate vehicle records. */
function MergeDialog({
  carA,
  carB,
  onCancel,
  onMerge,
}: {
  carA: KnownVehicle;
  carB: KnownVehicle;
  onCancel: () => void;
  onMerge: (merged: KnownVehicle) => Promise<void>;
}) {
  // Initialize merged with best values from both cars
  const [merged, setMerged] = useState<KnownVehicle>(() => {
    const init: KnownVehicle = { plate: carA.plate || carB.plate };
    for (const key of FIELDS) {
      init[key] = carA[key] || carB[key] || '';
    }
    return init;
  });

  const pickField = (key: keyof KnownVehicle, val: string) => {
    setMerged((prev) => ({ ...prev, [key]: val }));
  };

  const [submitting, setSubmitting] = useState(false);

  const handleConfirm = async (e: FormEvent) => {
    e.preventDefault();
    setSubmitting(true);
    try {
      await onMerge(merged);
    } finally {
      setSubmitting(false);
    }
  };

  return (
    <dialog open className="small-dialog merge-modal" onClick={(e) => e.stopPropagation()}>
      <div className="dialog-head">
        <div>
          <h3>{t("Merge vehicles")}</h3>
          <p className="dialog-sub">
            {t("Merging")}<b>{carA.plate}</b> {t("and")} <b>{carB.plate}</b>{t(". Pick which values to keep or edit them directly.")}</p>
        </div>
        <button type="button" className="close-x" onClick={onCancel} aria-label={t("Close")}><Icon name="x" /></button>
      </div>

      <form onSubmit={handleConfirm} className="merge-form">
        <div className="merge-fields-list">
          {ALL_FIELDS.map((key) => {
            const valA = (carA[key] ?? '').trim();
            const valB = (carB[key] ?? '').trim();
            const current = (merged[key] ?? '').trim();

            return (
              <div className="merge-field-row" key={key}>
                <span className="merge-field-label">{key === 'plate' ? t('Plate') : FIELD_LABELS[key]}</span>
                <div className="merge-choices">
                  <button
                    type="button"
                    className={`merge-choice-btn${current === valA && valA ? ' active' : ''}`}
                    disabled={!valA}
                    onClick={() => pickField(key, valA)}
                    title={valA ? t('Keep {plate}’s value', { plate: carA.plate }) : t('No value')}
                  >
                    <span className="choice-source">A</span>
                    <span className="choice-text">{valA || t('None')}</span>
                  </button>

                  <button
                    type="button"
                    className={`merge-choice-btn${current === valB && valB && valB !== valA ? ' active' : ''}`}
                    disabled={!valB}
                    onClick={() => pickField(key, valB)}
                    title={valB ? t('Keep {plate}’s value', { plate: carB.plate }) : t('No value')}
                  >
                    <span className="choice-source">B</span>
                    <span className="choice-text">{valB || t('None')}</span>
                  </button>
                </div>

                <input
                  type="text"
                  className="merge-input"
                  value={merged[key] ?? ''}
                  placeholder={t('Merged {field}', { field: key === 'plate' ? t('Plate') : FIELD_LABELS[key] })}
                  onChange={(e) => pickField(key, e.target.value)}
                />
              </div>
            );
          })}
        </div>

        <div className="actions-row merge-actions">
          <button type="button" className="ghost" onClick={onCancel} disabled={submitting}>
            {t("Cancel")}</button>
          <button type="submit" className="primary" disabled={submitting || !merged.plate.trim()}>
            {submitting ? t("Merging…") : t('Merge into {plate}', { plate: merged.plate.trim().toUpperCase() })}
          </button>
        </div>
      </form>
    </dialog>
  );
}

/** What each plate turned out to be, kept across every album. It only ever fills blanks. */
export function Known({ run, toast, onCount }: { run: Runner; toast: Toaster; onCount?: (n: number) => void }) {
  const [rows, setRows] = useState<KnownVehicle[]>([]);
  const [search, setSearch] = useState('');
  const [draft, setDraft] = useState<KnownVehicle>({ plate: '' });
  const [addOpen, setAddOpen] = useState(false);
  const [confirmRemoveAll, setConfirmRemoveAll] = useState(false);

  // Merge state
  const [selectedPlates, setSelectedPlates] = useState<Set<string>>(new Set());
  const [mergingFrom, setMergingFrom] = useState<KnownVehicle | null>(null);
  const [mergePair, setMergePair] = useState<{ a: KnownVehicle; b: KnownVehicle } | null>(null);

  /** Every change replaces the rows through here, so the page and its parent header agree on the count. */
  const setAll = useCallback((next: KnownVehicle[]) => { setRows(next); onCount?.(next.length); }, [onCount]);
  const load = useCallback(() => run(async () => setAll(await engine.known())), [run, setAll]);
  useEffect(() => {
    void load();
  }, [load]);

  const save = (v: KnownVehicle) =>
    run(async () => {
      await engine.saveKnown(v);
      setAll(await engine.known());
    });

  const remove = (plate: string) =>
    run(async () => {
      await engine.deleteKnown(plate);
      setAll(await engine.known());
      toast(t('{plate} removed', { plate }));
    });

  const add = async (e: FormEvent) => {
    e.preventDefault();
    const cleanPlate = draft.plate.trim().toUpperCase();
    if (!cleanPlate) return;

    const existing = rows.find((r) => r.plate.toUpperCase() === cleanPlate);
    if (existing) {
      setMergePair({ a: existing, b: { ...draft, plate: cleanPlate } });
      setDraft({ plate: '' });
      return;
    }

    await save({ ...draft, plate: cleanPlate });
    toast(t('{plate} saved', { plate: cleanPlate }), { tone: 'ok' });
    setDraft({ plate: '' });
    setAddOpen(false);
  };

  const handleEditPlate = async (vehicle: KnownVehicle, newPlateRaw: string) => {
    const newPlate = newPlateRaw.trim().toUpperCase();
    if (!newPlate || newPlate === vehicle.plate.toUpperCase()) return;

    const conflict = rows.find(
      (r) => r.plate.toUpperCase() === newPlate && r.plate.toUpperCase() !== vehicle.plate.toUpperCase()
    );

    if (conflict) {
      setMergePair({ a: vehicle, b: conflict });
      return;
    }

    await save({ ...vehicle, plate: newPlate, old_plate: vehicle.plate });
    toast(t('Updated plate to {plate}', { plate: newPlate }), { tone: 'ok' });
  };

  const toggleSelect = (plate: string) => {
    setSelectedPlates((prev) => {
      const next = new Set(prev);
      if (next.has(plate)) next.delete(plate);
      else next.add(plate);
      return next;
    });
  };

  const handleMergeSelected = () => {
    const plates = [...selectedPlates];
    if (plates.length !== 2) return;
    const a = rows.find((r) => r.plate === plates[0]);
    const b = rows.find((r) => r.plate === plates[1]);
    if (a && b) {
      setMergePair({ a, b });
      setSelectedPlates(new Set());
    }
  };

  const executeMerge = async (merged: KnownVehicle) => {
    if (!mergePair) return;
    const { a, b } = mergePair;
    const targetPlate = merged.plate.trim().toUpperCase();

    await run(async () => {
      // 1. Save merged record
      await engine.saveKnown({ ...merged, plate: targetPlate });

      // 2. Clean up old plates if different from the target merged plate
      if (a.plate.toUpperCase() !== targetPlate) {
        await engine.deleteKnown(a.plate);
      }
      if (b.plate.toUpperCase() !== targetPlate) {
        await engine.deleteKnown(b.plate);
      }

      setAll(await engine.known());
      toast(t('Merged {first} and {second} into {target}', { first: a.plate, second: b.plate, target: targetPlate }), { tone: 'ok' });
      setMergePair(null);
      setMergingFrom(null);
    });
  };

  const needle = search.trim().toLowerCase();
  const shown = useMemo(
    () => rows.filter((r) => !needle || Object.values(r).join(' ').toLowerCase().includes(needle)),
    [rows, needle]
  );

  return (
    <div className="known-section">
      <div className="pane wide known-page">
        <div className="known-page-head">
          <div>
            <h2>{t("Known vehicles")}</h2>
            <p className="lede">
              {t("Confirmed vehicle details reused across albums. A fresh reading always takes priority.")}</p>
          </div>
          <div className="actions-row known-actions">
            <FilePick
              label={t('Import CSV')}
              accept=".csv,text/csv"
              onFile={(file) =>
                void run(async () => {
                  const result = await call<{ written: number }>('import_known', { csv: await file.text() });
                  await load();
                  toast(tn('Imported 1 vehicle', 'Imported {n} vehicles', result.written, { n: result.written }));
                })
              }
            />
            <button
              type="button"
              onClick={() =>
                void run(async () => {
                  const csv = await call<string>('export_known');
                  const url = URL.createObjectURL(new Blob([csv], { type: 'text/csv' }));
                  const a = document.createElement('a');
                  a.href = url;
                  a.download = 'known-vehicles.csv';
                  a.click();
                  setTimeout(() => URL.revokeObjectURL(url), 1000);
                })
              }
            >
              {t("Export")}</button>
            <button
              type="button"
              onClick={() =>
                void run(async () => {
                  const result = await call<{ written: number }>('seed_known');
                  await load();
                  toast(tn('Built registry from 1 subject', 'Built registry from {n} subjects', result.written, { n: result.written }));
                })
              }
            >
              {t("Rebuild from albums")}</button>
            <button
              type="button"
              className="ghost danger"
              disabled={!rows.length}
              onClick={() => setConfirmRemoveAll(true)}
            >
              {t("Remove all")}</button>
          </div>
        </div>

        {/* Merge Helper Banner if picking 2nd car */}
        {mergingFrom && (
          <div className="known-merge-banner">
            <span>
              {t("Merging from")}<b>{mergingFrom.plate}</b>{t(". Click")} <b>{t("\"Merge with this\"")}</b> {t("on another vehicle to combine.")}</span>
            <button type="button" className="ghost small" onClick={() => setMergingFrom(null)}>
              {t("Cancel")}</button>
          </div>
        )}

        <div className="actions-row known-tools">
          <input
            type="search"
            aria-label={t("Search vehicles")}
            placeholder={t("plate, make, model or team")}
            spellCheck={false}
            value={search}
            onChange={(e) => setSearch(e.target.value)}
          />
          <span className="muted">
            <b>{shown.length.toLocaleString()}</b> {t("of")} {rows.length.toLocaleString()} {rows.length === 1 ? t('vehicle') : t('vehicles')}</span>

          {selectedPlates.size === 2 && (
            <button type="button" className="primary small" onClick={handleMergeSelected}>
              {t("Merge 2 selected vehicles…")}</button>
          )}

          {selectedPlates.size > 0 && selectedPlates.size !== 2 && (
            <button type="button" className="ghost small" onClick={() => setSelectedPlates(new Set())}>
              {t("Clear selection (")}{selectedPlates.size})
            </button>
          )}

          <button
            type="button"
            className="known-add"
            aria-expanded={addOpen}
            onClick={() => setAddOpen((open) => !open)}
          >
            {t("+ Add vehicle")}</button>
        </div>

        {addOpen && (
          <form className="known-zone" onSubmit={add}>
            <label className="known-field">
              <span>{t("Plate")}</span>
              <input
                required
                placeholder={t("Plate")}
                value={draft.plate}
                onChange={(e) => setDraft({ ...draft, plate: e.target.value })}
              />
            </label>
            {FIELDS.map((k) => (
              <label className="known-field" key={k}>
                <span>{FIELD_LABELS[k]}</span>
                <input
                  placeholder={FIELD_LABELS[k]}
                  value={draft[k] ?? ''}
                  onChange={(e) => setDraft({ ...draft, [k]: e.target.value })}
                />
              </label>
            ))}
            <div className="known-zone-actions">
              <button type="button" className="ghost small" onClick={() => { setAddOpen(false); setDraft({ plate: '' }); }}>
                {t("Cancel")}</button>
              <button type="submit" className="primary small" disabled={!draft.plate.trim()}>
                {t("Add")}</button>
            </div>
          </form>
        )}

        {rows.length ? (
          <div className="known-table-wrap">
            <div className="known-table" role="table">
              <div className="known-row known-head" role="row">
                <span className="known-col-select" />
                <span>{t("Plate")}</span>
                {FIELDS.map((k) => (
                  <span key={k}>{FIELD_LABELS[k]}</span>
                ))}
                <span className="known-col-actions">{t("Actions")}</span>
              </div>
              {shown.map((v) => {
                const isSelected = selectedPlates.has(v.plate);
                const isMergingSource = mergingFrom?.plate === v.plate;

                return (
                  <div
                    className={`known-row${isSelected ? ' selected' : ''}${isMergingSource ? ' merging-source' : ''}`}
                    role="row"
                    key={v.plate}
                  >
                    <input
                      type="checkbox"
                      className="known-select-chk"
                      aria-label={t('Select {plate}', { plate: v.plate })}
                      checked={isSelected}
                      onChange={() => toggleSelect(v.plate)}
                    />
                    <Cell
                      className="known-plate-input"
                      value={v.plate}
                      onSave={(text) => void handleEditPlate(v, text)}
                    />
                    {FIELDS.map((k) => (
                      <Cell
                        key={k}
                        value={v[k] ?? ''}
                        onSave={(text) => void save({ ...v, [k]: text })}
                      />
                    ))}
                    <div className="known-row-actions">
                      {mergingFrom ? (
                        mergingFrom.plate !== v.plate ? (
                          <button
                            type="button"
                            className="primary small"
                            onClick={() => {
                              setMergePair({ a: mergingFrom, b: v });
                            }}
                          >
                            {t("Merge with this")}</button>
                        ) : (
                          <span className="merging-tag">{t("Source")}</span>
                        )
                      ) : (
                        <button
                          type="button"
                          className="ghost small"
                          title={t("Merge with another vehicle")}
                          onClick={() => setMergingFrom(v)}
                        >
                          {t("Merge")}</button>
                      )}
                      <button
                        type="button"
                        className="ghost small danger"
                        onClick={() => void remove(v.plate)}
                        aria-label={t("Remove")}
                      >
                        <Icon name="x" size={14} />
                      </button>
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        ) : (
          <Empty icon="folder" title={t("No known vehicles yet")}>
            <p>{t("Add a plate above and it will be remembered on every shoot.")}</p>
          </Empty>
        )}
      </div>

      {/* Merge Modal Dialog */}
      {mergePair && (
        <MergeDialog
          carA={mergePair.a}
          carB={mergePair.b}
          onCancel={() => {
            setMergePair(null);
            setMergingFrom(null);
          }}
          onMerge={executeMerge}
        />
      )}

      {/* Remove All Confirm */}
      {confirmRemoveAll && (
        <Confirm
          title={t("Remove all known vehicles?")}
          action={t('Remove {count} vehicles', { count: rows.length.toLocaleString() })}
          onCancel={() => setConfirmRemoveAll(false)}
          onConfirm={() => {
            setConfirmRemoveAll(false);
            void run(async () => {
              const result = await engine.deleteAllKnown();
              setAll([]);
              toast(tn('{n} known vehicle removed', '{n} known vehicles removed', result.removed, { n: result.removed.toLocaleString() }));
            });
          }}
        >
          <p>
            {t("This clears the reusable vehicle registry. Albums, photographs, culling results and manually written metadata\n            are not changed.")}</p>
          <p>
            <b>{t("This cannot be undone.")}</b> {t("You can rebuild the registry from your albums later.")}</p>
        </Confirm>
      )}
    </div>
  );
}
