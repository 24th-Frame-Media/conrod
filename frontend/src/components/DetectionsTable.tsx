import { useMemo } from 'react';
import { asset } from '../lib/api';
import { parseAttributes } from '../lib/review';
import { entryNote, numberCars, numberKey, readAlternative, sharedNumberNote, vehicleName } from '../lib/entryCheck.mjs';
import { Icon, type IconName } from './basics';
import { KeeperMark } from './Stars';
import {
  ATTRIBUTE_KEYS,
  type AttributeKey,
  type Detection,
  type Frame,
  type KnownVehicle,
} from '../lib/types';
import { t, tn, tx } from '../lib/i18n.mjs';

export type CategoryFilter = 'all' | 'vehicles' | 'animals' | 'people' | 'landmarks';

export const LABELS: Record<string, string> = {
  plate: tx('Plate'),
  race_number: tx('No.'),
  make: tx('Make'),
  model: tx('Model'),
  colour: tx('Colour'),
  team: tx('Team'),
  driver: tx('Driver'),
  country: tx('Country'),
  plate_state: tx('State'),
  body_type: tx('Body'),
};

const EVIDENCE_FIELDS = ['plate', 'race_number', 'make', 'model', 'team', 'driver', 'country'] as const;

/** The COCO animal class names: a bull or a horse is a subject, never a vehicle. */
const ANIMAL_CLASSES = new Set(['bird', 'cat', 'dog', 'horse', 'sheep', 'cow', 'elephant', 'bear', 'zebra', 'giraffe', 'animal']);

export function getCategory(d: Detection): 'vehicle' | 'animal' | 'person' | 'plate' | 'landmark' {
  const cls = (d.cls || '').toLowerCase();
  const reg = (d.region_type || '').toLowerCase();
  if (cls === 'eye' || reg === 'eye') return 'landmark';
  if (cls === 'plate' || reg === 'plate') return 'plate';
  if (cls === 'person' || cls === 'face' || reg === 'person' || reg === 'face') return 'person';
  if (ANIMAL_CLASSES.has(cls)) return 'animal';
  return 'vehicle';
}

function categoryIcon(cat: 'vehicle' | 'animal' | 'person' | 'plate' | 'landmark'): IconName {
  switch (cat) {
    case 'vehicle':
      return 'car';
    case 'animal':
      return 'paw';
    case 'person':
      return 'person';
    case 'plate':
      return 'plate';
    case 'landmark':
      return 'eye';
  }
}

type Props = {
  detections: Detection[];
  selectedId: number | null;
  hoveredId?: number | null;
  categoryFilter: CategoryFilter;
  onSelect: (id: number | null) => void;
  onHover?: (id: number | null) => void;
  onFilterChange: (cat: CategoryFilter) => void;
  onEdit?: (id: number, updates: Record<string, string | string[] | null>) => unknown;
  allDetections?: Detection[];
  allFrames?: Frame[];
  known?: KnownVehicle[];
  frameBurstKey?: number | null;
  emptyMessage?: string;
};

export function DetectionsTable({
  detections,
  selectedId,
  hoveredId,
  categoryFilter,
  onSelect,
  onHover,
  onFilterChange,
  onEdit,
  allDetections,
  allFrames,
  known,
  frameBurstKey,
  emptyMessage,
}: Props) {
  const counts = useMemo(() => {
    let vehicles = 0;
    let animals = 0;
    let people = 0;
    let landmarks = 0;
    let plates = 0;
    for (const d of detections) {
      const cat = getCategory(d);
      if (cat === 'vehicle') vehicles++;
      else if (cat === 'animal') animals++;
      else if (cat === 'person') people++;
      else if (cat === 'plate') plates++;
      else landmarks++;
    }
    return { all: detections.length, vehicles, animals, people, landmarks, plates };
  }, [detections]);

  const filtered = useMemo(() => {
    if (categoryFilter === 'all') return detections;
    if (categoryFilter === 'vehicles') {
      return detections.filter((d) => {
        const cat = getCategory(d);
        return cat === 'vehicle' || cat === 'plate';
      });
    }
    if (categoryFilter === 'animals') {
      return detections.filter((d) => getCategory(d) === 'animal');
    }
    if (categoryFilter === 'people') {
      return detections.filter((d) => getCategory(d) === 'person');
    }
    if (categoryFilter === 'landmarks') {
      return detections.filter((d) => getCategory(d) === 'landmark');
    }
    return detections;
  }, [detections, categoryFilter]);

  // Every car each number was read on in the album, for the "one number, several cars" warning.
  const carsByNumber = useMemo(
    () => numberCars((allDetections ?? detections).filter((d) => getCategory(d) === 'vehicle').map(parseAttributes)),
    [allDetections, detections],
  );

  // Precompute group evidence and seen-before matches for each detection
  const evidenceMap = useMemo(() => {
    const map = new Map<
      number,
      {
        peers: Detection[];
        suggestions: { key: (typeof EVIDENCE_FIELDS)[number]; values: [string, number][] }[];
        seen?: KnownVehicle & { similarity?: number };
      }
    >();

    if (!allDetections || allDetections.length === 0) return map;

    const burst = frameBurstKey;
    const burstImages = new Set(
      allFrames ? allFrames.filter((f) => burst != null && f.burst_key === burst).map((f) => f.id) : []
    );

    for (const d of detections) {
      const identity = parseAttributes(d);
      const sameIdentity = (other: Detection) => {
        const candidate = parseAttributes(other);
        return Boolean(
          (identity.plate && candidate.plate === identity.plate) ||
          (identity.race_number && candidate.race_number === identity.race_number) ||
          (identity.make && identity.model && candidate.make === identity.make && candidate.model === identity.model)
        );
      };

      const peers = allDetections.filter(
        (other) =>
          other.id === d.id ||
          (d.group_key != null
            ? other.group_key === d.group_key
            : burstImages.has(other.image_id) && sameIdentity(other))
      );

      const readings = peers.map(parseAttributes);
      const suggestions = EVIDENCE_FIELDS.map((key) => {
        const valMap = new Map<string, number>();
        readings
          .map((a) => a[key])
          .filter(Boolean)
          .forEach((value) => valMap.set(value!, (valMap.get(value!) ?? 0) + 1));
        return { key, values: [...valMap.entries()].sort((a, b) => b[1] - a[1]) };
      }).filter(
        (item) =>
          item.values.length > 0 &&
          (item.values.length > 1 || item.values[0][0] !== identity[item.key as AttributeKey])
      );

      const seen =
        d.known_match ??
        known?.find(
          (car) =>
            (identity.plate && car.plate.toUpperCase() === identity.plate.toUpperCase()) ||
            (identity.race_number &&
              car.race_number === identity.race_number &&
              (!identity.make || !car.make || car.make.toLowerCase() === identity.make.toLowerCase())) ||
            (identity.make &&
              identity.model &&
              car.make?.toLowerCase() === identity.make.toLowerCase() &&
              car.model?.toLowerCase() === identity.model.toLowerCase() &&
              (!identity.colour || !car.colour || car.colour.toLowerCase() === identity.colour.toLowerCase()))
        );

      map.set(d.id, { peers, suggestions, seen });
    }

    return map;
  }, [detections, allDetections, allFrames, known, frameBurstKey]);

  return (
    <div className="detections-panel">
      {/* Panel Header */}
      <div className="detections-header">
        <div className="detections-title">
          <span className="det-heading">{t("Detections")}</span>
          <span className="det-total-badge">{detections.length}</span>
        </div>

        {/* Category Tabs */}
        <div className="det-tabs" role="tablist" aria-label={t("Detection categories")}>
          <button
            type="button"
            className={`det-tab${categoryFilter === 'all' ? ' active' : ''}`}
            onClick={() => onFilterChange('all')}
            title={t("Show all detections")}
          >
            {t("All")}<span className="det-count">{counts.all}</span>
          </button>
          {counts.vehicles > 0 && (
            <button
              type="button"
              className={`det-tab tab-vehicles${categoryFilter === 'vehicles' ? ' active' : ''}`}
              onClick={() => onFilterChange('vehicles')}
              title={t("Show vehicle detections")}
            >
              {t("Vehicles")}<span className="det-count">{counts.vehicles}</span>
            </button>
          )}
          {counts.animals > 0 && (
            <button
              type="button"
              className={`det-tab tab-animals${categoryFilter === 'animals' ? ' active' : ''}`}
              onClick={() => onFilterChange('animals')}
              title={t("Show animal detections")}
            >
              {t("Animals")}<span className="det-count">{counts.animals}</span>
            </button>
          )}
          {counts.people > 0 && (
            <button
              type="button"
              className={`det-tab tab-people${categoryFilter === 'people' ? ' active' : ''}`}
              onClick={() => onFilterChange('people')}
              title={t("Show person & face detections")}
            >
              {t("People")}<span className="det-count">{counts.people}</span>
            </button>
          )}
          {counts.landmarks > 0 && (
            <button
              type="button"
              className={`det-tab tab-landmarks${categoryFilter === 'landmarks' ? ' active' : ''}`}
              onClick={() => onFilterChange('landmarks')}
              title={t("Show eye landmarks")}
            >
              {t("Eyes")}<span className="det-count">{counts.landmarks}</span>
            </button>
          )}
        </div>
      </div>

      {/* Detections List */}
      <div className="detections-list">
        {filtered.length === 0 ? (
          <div className="empty-detections">
            {emptyMessage || (detections.length === 0 ? t('No detections in this frame') : t('No detections in this category'))}
          </div>
        ) : (
          filtered.map((d, idx) => {
            const cat = getCategory(d);
            const a = parseAttributes(d);
            const modelSuggested = a.model_suggested === true;
            const isSelected = selectedId === d.id;
            const isHovered = hoveredId === d.id;
            const vehicleTitle = vehicleName(a.make, a.model);
            const entry = entryNote(a);
            const shared = a.race_number ? sharedNumberNote(numberKey(a.race_number) ?? a.race_number, carsByNumber.get(numberKey(a.race_number) ?? a.race_number)) : null;
            /** The model's own reading of a field the entry list replaced, shown beside it. */
            const alt = (field: string) => {
              const read = readAlternative(a, field);
              return read ? <span className="det-read-alt" title={t('The model read {read}; the entry list says otherwise.', { read })}>{t('read as {read}', { read })}</span> : null;
            };
            const personName = a.person_name;
            const primaryTitle =
              vehicleTitle ||
              personName ||
              (d.cls === 'face'
                ? t('Face #{n}', { n: idx + 1 })
                : d.cls === 'person'
                ? t('Person #{n}', { n: idx + 1 })
                : d.cls === 'eye'
                ? t('Eye #{n}', { n: idx + 1 })
                : t('{kind} #{n}', { kind: d.cls, n: idx + 1 }));

            const secondaryDetails = [
              a.team,
              a.driver,
              a.body_type,
              a.colour,
              a.country,
              a.race_number ? `#${a.race_number}` : null,
            ]
              .filter(Boolean)
              .join(' · ');

            const sharpnessVal = typeof d.sharpness === 'number' && !isNaN(d.sharpness) ? d.sharpness : 0;
            const scorePct = Math.round(Math.min(1, Math.max(0, sharpnessVal)) * 100);
            const scoreTone = sharpnessVal >= 0.75 ? 'sharp' : sharpnessVal >= 0.5 ? 'fair' : 'soft';
            const widthPx = Math.round(Math.abs(d.x2 - d.x1));
            const heightPx = Math.round(Math.abs(d.y2 - d.y1));

            const evidence = evidenceMap.get(d.id);
            const isVehicle = cat === 'vehicle' || cat === 'plate';
            const isPerson = cat === 'person';
            const isLandmark = cat === 'landmark';

            return (
              <div
                key={d.id}
                className={`det-card det-card-${cat}${isSelected ? ' selected' : ''}${isHovered ? ' hovered' : ''}${d.bystander ? ' background' : ''}`}
                onClick={() => onSelect(isSelected ? null : d.id)}
                onMouseEnter={() => onHover?.(d.id)}
                onMouseLeave={() => onHover?.(null)}
              >
                <div className="det-card-main">
                  {/* Fixed-size Avatar Container */}
                  <div className={`det-avatar cat-${cat}`}>
                    {d.crop_path ? (
                      <img
                        src={asset(d.crop_path)}
                        alt={d.cls}
                        loading="lazy"
                      />
                    ) : (
                      <span className="det-avatar-icon" title={cat}>
                        <Icon name={categoryIcon(cat)} size={20} />
                      </span>
                    )}
                  </div>

                  {/* Subject Info */}
                  <div className="det-info">
                    <div className="det-title-row">
                      <span className={`det-pill pill-${cat}`}>{d.cls}</span>
                      {a.plate && <span className="det-chip-plate selectable">{a.plate}</span>}
                      {entry && <span className={`det-badge ${entry.kind === 'not_listed' ? 'badge-unlisted' : 'badge-entry'}`} title={entry.title}>{entry.label}</span>}
                      {a.number_source === 'ocr' && <span className="det-badge badge-ocr" title={t("Only OCR read this number; the vision model has not confirmed it.")}>{t("OCR")}</span>}
                      {d.burst_pick ? <span className="det-badge badge-keeper"><KeeperMark inline />{t("Best")}</span> : null}
                      {d.panning ? <span className="det-badge badge-panned">{t("panned")}</span> : null}
                      {d.bystander ? <span className="det-badge badge-background" title={t("Another subject in the frame; the camera did not focus on it, so it is never rated, picked or read.")}>{t("Background subject: not checked")}</span> : null}
                      {d.cull_reason ? <span className="det-badge badge-culled">{d.cull_reason}</span> : null}
                    </div>

                    <div className="det-sub">
                      <span className="det-title selectable">{primaryTitle}</span>
                      {secondaryDetails ? (
                        <span className="det-sub-muted selectable" title={secondaryDetails}>· {secondaryDetails}</span>
                      ) : (
                        <span className="det-sub-muted selectable">· {widthPx}×{heightPx}px</span>
                      )}
                    </div>
                  </div>

                  {/* Metrics */}
                  <div className="det-metrics">
                    <span className={`det-focus-num ${scoreTone}`}>
                      {sharpnessVal.toFixed(3)}
                    </span>
                    <div className="det-meter-bg" title={t('Focus score: {score}', { score: sharpnessVal.toFixed(3) })}>
                      <div className={`det-meter-fill ${scoreTone}`} style={{ width: `${scorePct}%` }} />
                    </div>
                  </div>
                </div>

                {/* Expandable Drawer for Selected Detection */}
                {isSelected && (
                  <div className="det-drawer" onClick={(e) => e.stopPropagation()}>
                    {shared && <p className="det-shared-number" role="note">{shared}</p>}
                    {/* Seen before banner for vehicle */}
                    {evidence?.seen && (
                      <div className="det-seen-box">
                        <div className="det-seen-text">
                          <span className="det-seen-badge">
                            {t("Seen before")}{evidence.seen.similarity ? <>{' '}{t('· {percent}% match', { percent: Math.round(evidence.seen.similarity * 100) })}</> : ''}
                          </span>
                          <span className="det-seen-name selectable">
                            {evidence.seen.plate} {[evidence.seen.make, evidence.seen.model].filter(Boolean).join(' ')}
                          </span>
                        </div>
                        {onEdit && (
                          <button
                            type="button"
                            className="det-apply-btn"
                            onClick={() =>
                              onEdit(d.id, {
                                plate: evidence.seen!.plate,
                                make: evidence.seen!.make ?? null,
                                model: evidence.seen!.model ?? null,
                                colour: evidence.seen!.colour ?? null,
                                team: evidence.seen!.team ?? null,
                                race_number: evidence.seen!.race_number ?? null,
                                driver: evidence.seen!.driver ?? null,
                                country: evidence.seen!.country ?? null,
                              })
                            }
                          >
                            {t("Fill known")}</button>
                        )}
                      </div>
                    )}

                    {/* Group evidence suggestions */}
                    {evidence && evidence.suggestions.length > 0 && (
                      <div className="det-evidence-box">
                        <div className="det-evidence-head">
                          <span>{t("Group suggestions")}</span>
                          <span className="det-count">{tn('1 sighting', '{n} sightings', evidence.peers.length, { n: evidence.peers.length })}</span>
                          {d.group_agreement != null && (
                            <span className="det-count">{Math.round(d.group_agreement * 100)}{t("% agreement")}</span>
                          )}
                        </div>
                        <div className="det-evidence-rows">
                          {evidence.suggestions.map(({ key, values }) => (
                            <div className="det-evidence-row" key={key}>
                              <span className="det-evidence-lbl">{t(LABELS[key])}</span>
                              <div className="det-evidence-chips">
                                {values.map(([val, cnt], i) => (
                                  <button
                                    type="button"
                                    key={val}
                                    className={`det-choice-chip${i === 0 ? ' likely' : ''}`}
                                    title={tn('Seen in 1 photo', 'Seen in {n} photos', cnt, { n: cnt })}
                                    onClick={() => onEdit?.(d.id, { [key]: val })}
                                  >
                                    {val} <small>{cnt}</small>
                                  </button>
                                ))}
                              </div>
                            </div>
                          ))}
                        </div>
                      </div>
                    )}

                    {/* Known person match banner */}
                    {isPerson && d.known_person_match && !a.person_name && (
                      <div className="det-seen-box">
                        <div className="det-seen-text">
                          <span className="det-seen-badge">{t("Seen before?")}</span>
                          <span className="det-seen-name selectable">
                            {d.known_person_match.name}
                            {d.known_person_match.country ? ` · ${d.known_person_match.country}` : ''}
                            {d.known_person_match.similarity
                              ? <>{' '}{t('· {percent}% match', { percent: Math.round(d.known_person_match.similarity * 100) })}</>
                              : ''}
                          </span>
                        </div>
                        {onEdit && (
                          <button
                            type="button"
                            className="det-apply-btn"
                            onClick={() =>
                              onEdit(d.id, {
                                person_name: d.known_person_match!.name,
                                country: d.known_person_match!.country ?? null,
                              })
                            }
                          >
                            {t("Use name")}</button>
                        )}
                      </div>
                    )}

                    {onEdit ? (
                      /* Editable Fields Form */
                      <div className="det-edit-section">
                        {isVehicle && (
                          <>
                            <label className="det-edit-field">
                              <span className="det-edit-lbl">{t("Sponsors")}</span>
                              <input
                                type="text"
                                className="det-edit-input"
                                key={`${d.id}-sponsors-${(a.sponsors ?? []).join(',')}`}
                                defaultValue={(a.sponsors ?? []).join(', ')}
                                placeholder={t("Comma-separated names")}
                                spellCheck={false}
                                onKeyDown={(e) => {
                                  if (e.key === 'Enter') e.currentTarget.blur();
                                }}
                                onBlur={(e) => {
                                  const sponsors = e.target.value.split(',').map((s) => s.trim()).filter(Boolean);
                                  if (JSON.stringify(sponsors) !== JSON.stringify(a.sponsors ?? [])) {
                                    onEdit(d.id, { sponsors });
                                  }
                                }}
                              />
                            </label>

                            <div className="det-edit-grid">
                              {ATTRIBUTE_KEYS.map((key) => {
                                const val = a[key] ?? '';
                                return (
                                  <label className="det-edit-field" key={`${d.id}-${key}-${val}`}>
                                    <span className="det-edit-lbl">
                                      {t(LABELS[key])}
                                      {key === 'model' && modelSuggested && (
                                        <span
                                          className="tag suggested"
                                          title={t("Judged from the subject's shape only. Check before relying on it")}
                                        >
                                          {t("suggested")}</span>
                                      )}
                                    </span>
                                    <input
                                      type="text"
                                      className={key === 'model' && modelSuggested ? 'det-edit-input det-model-suggested' : 'det-edit-input'}
                                      defaultValue={val}
                                      placeholder="-"
                                      autoComplete="off"
                                      spellCheck={false}
                                      onKeyDown={(e) => {
                                        if (e.key === 'Enter') e.currentTarget.blur();
                                      }}
                                      onBlur={(e) => {
                                        const newVal = e.target.value.trim();
                                        if (newVal !== val) {
                                          onEdit(d.id, { [key]: newVal || null });
                                        }
                                      }}
                                    />
                                  </label>
                                );
                              })}
                            </div>
                          </>
                        )}

                        {isPerson && (
                          <div className="det-edit-grid">
                            <label className="det-edit-field">
                              <span className="det-edit-lbl">{t("Name")}</span>
                              <input
                                type="text"
                                className="det-edit-input"
                                defaultValue={a.person_name ?? ''}
                                placeholder="-"
                                autoComplete="off"
                                spellCheck={false}
                                onKeyDown={(e) => {
                                  if (e.key === 'Enter') e.currentTarget.blur();
                                }}
                                onBlur={(e) => {
                                  const newVal = e.target.value.trim();
                                  if (newVal !== (a.person_name ?? '')) {
                                    onEdit(d.id, { person_name: newVal || null });
                                  }
                                }}
                              />
                            </label>
                            <label className="det-edit-field">
                              <span className="det-edit-lbl">{t("Country")}</span>
                              <input
                                type="text"
                                className="det-edit-input"
                                defaultValue={a.country ?? ''}
                                placeholder="-"
                                autoComplete="off"
                                spellCheck={false}
                                onKeyDown={(e) => {
                                  if (e.key === 'Enter') e.currentTarget.blur();
                                }}
                                onBlur={(e) => {
                                  const newVal = e.target.value.trim();
                                  if (newVal !== (a.country ?? '')) {
                                    onEdit(d.id, { country: newVal || null });
                                  }
                                }}
                              />
                            </label>
                          </div>
                        )}

                        {isLandmark && (
                          <div className="det-meta-grid selectable">
                            <div className="det-meta-item">
                              <dt>{t("Type")}</dt>
                              <dd>{d.cls}</dd>
                            </div>
                            <div className="det-meta-item">
                              <dt>{t("Dimensions")}</dt>
                              <dd>{widthPx} × {heightPx} px</dd>
                            </div>
                            <div className="det-meta-item">
                              <dt>{t("Sharpness")}</dt>
                              <dd>{sharpnessVal.toFixed(3)}</dd>
                            </div>
                          </div>
                        )}
                      </div>
                    ) : (
                      /* Read-Only Metadata Grid */
                      <div className="det-meta-grid selectable">
                        {a.make && (
                          <div className="det-meta-item">
                            <dt>{t("Make")}</dt>
                            <dd>{a.make}{alt('make')}</dd>
                          </div>
                        )}
                        {a.model && (
                          <div className="det-meta-item">
                            <dt>{t("Model")}</dt>
                            <dd className={modelSuggested ? 'det-model-suggested' : undefined}>
                              {a.model}
                              {alt('model')}
                              {modelSuggested && (
                                <span
                                  className="tag suggested"
                                  title={t("Judged from the subject's shape only. Check before relying on it")}
                                >
                                  {t("suggested")}</span>
                              )}
                            </dd>
                          </div>
                        )}
                        {a.team && (
                          <div className="det-meta-item">
                            <dt>{t("Team")}</dt>
                            <dd>{a.team}{alt('team')}</dd>
                          </div>
                        )}
                        {a.driver && (
                          <div className="det-meta-item">
                            <dt>{t("Driver")}</dt>
                            <dd>{a.driver}{alt('driver')}</dd>
                          </div>
                        )}
                        {a.person_name && (
                          <div className="det-meta-item">
                            <dt>{t("Person")}</dt>
                            <dd>{a.person_name}</dd>
                          </div>
                        )}
                        {a.country && (
                          <div className="det-meta-item">
                            <dt>{t("Country")}</dt>
                            <dd>{a.country}</dd>
                          </div>
                        )}
                        <div className="det-meta-item">
                          <dt>{t("Dimensions")}</dt>
                          <dd>{widthPx} × {heightPx} px</dd>
                        </div>
                        <div className="det-meta-item">
                          <dt>{t("Sharpness")}</dt>
                          <dd>{sharpnessVal.toFixed(3)}</dd>
                        </div>
                        {a.sponsors && a.sponsors.length > 0 && (
                          <div className="det-sponsors" style={{ gridColumn: '1 / -1' }}>
                            <span>{t("Sponsors:")}</span>
                            {a.sponsors.map((s) => (
                              <span key={s} className="det-sponsor-tag">{s}</span>
                            ))}
                          </div>
                        )}
                      </div>
                    )}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>
    </div>
  );
}
