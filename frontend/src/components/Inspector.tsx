import { Fragment, useEffect, useState } from 'react';
import { asset, call } from '../lib/api';
import { compositionLabels } from '../lib/composition.mjs';
import { afLabel } from '../lib/viewer.mjs';
import { filename, frameStars, frameExcluded } from '../lib/review';
import { carDetail, carTitle, positionLine, shotLines, starSource } from '../lib/inspector.mjs';
import { applyDecision, lowStarBadge } from '../lib/decisions.mjs';
import { shotRows } from '../lib/shot.mjs';
import type { Stack } from '../lib/stacks.mjs';
import type { Detection, Frame, KnownVehicle, MarkValues } from '../lib/types';
import { describe, liftNote, momentsOf, type VocabularyEntry } from '../lib/moments.mjs';
import { Icon } from './basics';
import { StarControl } from './Stars';
import { LoadableImage } from './Media';
import { DetectionsTable, getCategory, type CategoryFilter } from './DetectionsTable';
import { SUBJECT_WORDS } from '../lib/subjects.mjs';
import { t, tn } from '../lib/i18n.mjs';

export type ReviewKind = 'portrait' | 'motorsport' | 'motorsport+people' | 'mixed';
type Tab = 'photo' | 'cars' | 'burst';

/** What the detections list shares with the photo: which box is picked, which one the pointer is over, and the category tab. */
export type DetectionState = {
  selectedId: number | null; hoveredId: number | null; categoryFilter: CategoryFilter;
  onSelect: (id: number | null) => void; onHover: (id: number | null) => void; onFilterChange: (f: CategoryFilter) => void;
};

type Props = {
  frame: Frame | null;
  detections: Detection[];
  scanning: boolean;
  allDetections?: Detection[];
  allFrames?: Frame[];
  known?: KnownVehicle[];
  kind?: ReviewKind;
  /** The shoot's moments: what the judge may name, how sure it must be, and whether it lifts ranking. */
  moments?: { vocabulary: readonly VocabularyEntry[]; threshold: number; rankOn: boolean; detectOn: boolean };
  /** The album's plain-words verdict for this frame: the main car and why it was kept or set aside. */
  why?: string | null;
  /** What was read for the head: the car's number, make and model, team, colour and plate. */
  facts?: { number: string | null; vehicle: string | null; plate: string | null; team: string | null; colour: string | null; classifier?: { label: string; confidence: number | null } | null } | null;
  /** The burst this frame is in, where that burst sits in the album, and the album's keepers. */
  stack: Stack<Frame> | null;
  burstAt?: { burst: number; bursts: number };
  keeperIds: ReadonlySet<number>;
  culled: (frame: Frame) => boolean;
  detection: DetectionState;
  onMark: (values: MarkValues) => void;
  onStackAction: (mode: 'keep' | 'cull') => void;
  onSelectFrame: (id: number) => void;
  onEdit: (id: number, updates: Record<string, string | string[] | null>) => unknown;
};

/** Portrait albums only ever care about people/face/eye rows; car-only albums only ever care about the vehicle. */
function filterByKind(list: Detection[], kind: ReviewKind): Detection[] {
  if (kind === 'portrait') return list.filter((d) => getCategory(d) === 'person' || getCategory(d) === 'landmark');
  // The boxes overlay draws people too, even on a shoot where people reading is off; the Cars tab
  // counts what is drawn rather than claiming there is nothing there.
  if (kind === 'motorsport') return list.filter((d) => getCategory(d) === 'vehicle' || getCategory(d) === 'plate' || getCategory(d) === 'person');
  return list;
}

/**
 * The one inspector, for the grid, the loupe and compare: a head (car, file, camera, date), the keeper and reject
 * buttons with the stars and the reason, then three tabs: Photo (framing and details), Cars (what was read) and
 * Burst (stack actions and the frames of this burst).
 */
export function Inspector({
  frame, detections, scanning, allDetections = [], allFrames = [], known = [], kind = 'mixed', moments, why, facts,
  stack, burstAt, keeperIds, culled, detection, onMark, onStackAction, onSelectFrame, onEdit,
}: Props) {
  const [tab, setTab] = useState<Tab>('photo');
  const shownDetections = filterByKind(detections, kind);
  const shownAllDetections = filterByKind(allDetections, kind);
  const [guess, setGuess] = useState<string | null>(null);
  useEffect(() => setGuess(null), [frame?.path]);
  // Asks the Settings model about this one frame; shown only, never stored.
  const identify = async (path: string) => {
    setGuess(t('Asking…'));
    try {
      const v = await call<Record<string, string | null>>('describe_image', { path });
      setGuess([v.make, v.model, v.colour, v.number && `#${v.number}`].filter(Boolean).join(' · ') || t('Nothing recognised'));
    } catch (e) {
      setGuess(t('Could not ask: {error}', { error: String(e) }));
    }
  };

  if (!frame) {
    return (
      <div className="inspector" aria-label={t("Selected photograph")}>
        <p className="muted">{scanning ? t("Results appear here while the scan runs") : t("Select a photo")}</p>
      </div>
    );
  }

  const file = filename(frame.path);
  const stars = frameStars(frame);
  const excluded = frameExcluded(frame, detections);
  const labels = compositionLabels(frame);
  const af = afLabel(frame);
  const seen = moments?.detectOn ? momentsOf(frame.moments, moments.vocabulary, moments.threshold) : null;
  const lifted = moments ? liftNote(frame.moments, moments.vocabulary, moments.threshold, moments.rankOn) : '';
  const shot = shotLines(frame);
  const index = stack ? stack.frames.findIndex((f) => f.id === frame.id) : -1;
  const position = positionLine({ index, size: stack?.frames.length ?? 0, burst: burstAt?.burst ?? 0, bursts: burstAt?.bursts ?? 0 });
  const title = facts ? carTitle(facts, file) : file;
  const detail = facts ? carDetail(facts) : '';
  const rows = shotRows(frame).filter((r) => !['Camera', 'Lens', 'Focal length', 'Aperture', 'Shutter', 'ISO', 'Taken'].includes(r.label));
  const bestStars = stack ? Math.max(0, ...stack.frames.map((f) => (culled(f) ? 0 : frameStars(f)))) : 0;
  const lowStar = stack && stack.frames.length > 1 ? lowStarBadge(bestStars) : null;
  const keepers = stack ? stack.frames.filter((f) => keeperIds.has(f.id)).length : 0;
  const detectionCount = shownDetections.length;
  // Person boxes are drawn even when people reading is off; say why they are in the list.
  const peopleBoxesOnly = kind === 'motorsport' && shownDetections.some((d) => getCategory(d) === 'person');

  return (
    <div className="inspector" aria-label={t("Selected photograph")}>
      <header className="insp-head">
        <h2 className="insp-title selectable" title={frame.path}>{t(title)}</h2>
        {detail && <p className="insp-sub selectable">{t(detail)}</p>}
        <p className="insp-file mono selectable" title={frame.path}>{file}{position ? ` · ${position}` : ''}</p>
        {(shot.camera || shot.settings) && <p className="insp-shot selectable">{[shot.camera, shot.settings].filter(Boolean).join(' · ')}</p>}
        {shot.taken && <p className="insp-shot selectable">{t(shot.taken)}</p>}
        {frame.status !== 'done' && <span className="tag">{frame.status}</span>}
      </header>

      <div className="insp-decide" role="group" aria-label={t("Decide this photo")}>
        <button type="button" className={`decide-btn keep${frame.picked ? ' on' : ''}`} aria-pressed={Boolean(frame.picked)} title={t("Keeper (P)")}
          onClick={() => onMark(frame.picked ? { picked: false } : applyDecision(frame, 'keep'))}>
          <Icon name="check" size={14} />{t("Keeper")}<kbd>P</kbd>
        </button>
        <button type="button" className={`decide-btn reject${excluded ? ' on' : ''}`} aria-pressed={excluded} title={excluded ? t('Undo reject (X)') : t('Reject (X)')}
          onClick={() => onMark({ rejected: !excluded })}>
          <Icon name="x" size={14} />{excluded ? t("Undo reject") : t("Reject")}<kbd>X</kbd>
        </button>
      </div>
      <div className="insp-stars">
        <StarControl value={stars} onChange={(n) => onMark({ stars: n })} />
        <span className="insp-measured">{t(starSource(frame))}</span>
        <button type="button" className="link-btn" title={t("Back to the measured rating (U)")} onClick={() => onMark({ stars: null, rejected: false })}>{t("Clear")}<kbd>U</kbd></button>
      </div>
      {why && <p className="inspector-why selectable">{t(why)}</p>}

      <div className="insp-tabs" role="tablist" aria-label={t("Inspector sections")}>
        <button type="button" role="tab" aria-selected={tab === 'photo'} className={tab === 'photo' ? 'on' : ''} onClick={() => setTab('photo')}>{t("Photo")}</button>
        <button type="button" role="tab" aria-selected={tab === 'cars'} className={tab === 'cars' ? 'on' : ''} onClick={() => setTab('cars')}>{t("Subjects")}{detectionCount > 0 && <span className="insp-tab-count">{detectionCount}</span>}</button>
        <button type="button" role="tab" aria-selected={tab === 'burst'} className={tab === 'burst' ? 'on' : ''} onClick={() => setTab('burst')}>{t("Burst")}</button>
      </div>

      <div className="insp-body" role="tabpanel">
        {tab === 'photo' && (
          <>
            {labels.length > 0 && (
              <section className="insp-section" aria-label={t("Framing")}>
                <h3>{t("Framing")}</h3>
                <div className="comp-labels">
                  {labels.map((label) => (
                    <span key={label.id} className={label.tone === 'ok' ? 'tag' : `tag ${label.tone}`} title={t("Composition: measured framing, balance, background and leading lines. Nothing is culled.")}>{t(label.text)}</span>
                  ))}
                </div>
              </section>
            )}
            {seen && (
              <section className="insp-section" aria-label={t("Moments")}>
                <h3>{t("Moments")}</h3>
                {seen.none && <p className="muted">{t("Moments were judged; none were found in this frame.")}</p>}
                {!seen.judged && <p className="muted">{t("Moments have not been judged for this frame.")}</p>}
                <div className="moment-tags">
                  {seen.sure.map((m) => <span key={m.tag} className="tag moment sure" title={t(describe(m))}>{t(m.label)}</span>)}
                  {seen.maybe.map((m) => <span key={m.tag} className="tag moment maybe" title={t('{moment}. Not sure enough to change the order.', { moment: t(describe(m)) })}>{t('Maybe: {moment}', { moment: t(m.label) })}</span>)}
                  {seen.peak && <span className="tag moment sure" title={t("Conrod judged this the peak of its burst")}>{t("Peak of burst")}</span>}
                  {lifted && <small className="moment-lift muted">{t(lifted)}</small>}
                </div>
              </section>
            )}
            <section className="insp-section" aria-label={t("Details")}>
              <h3>{t("Details")}</h3>
              <dl className="meta selectable">
                <dt>{t("Size")}</dt>
                <dd>{frame.width ? `${frame.width} × ${frame.height}` : t("None")}</dd>
                <dt>{t("Focus")}</dt>
                <dd>{frame.rating != null ? frame.rating.toFixed(3) : t("None")}</dd>
                <dt>{t("Burst")}</dt>
                <dd>{frame.burst_key == null || (allFrames.length > 0 && allFrames.filter((f) => f.burst_key === frame.burst_key).length < 2) ? t("None") : frame.burst_key}</dd>
                {af && (<><dt title={t("Camera's autofocus area")}>{t("AF box")}</dt><dd>{t(af)}</dd></>)}
                {rows.map((row) => (<Fragment key={row.label}><dt>{t(row.label)}</dt><dd title={row.value}>{row.value}</dd></Fragment>))}
              </dl>
              {facts?.classifier && (
                <p className="muted insp-classifier" title={t("Read by the local make and model classifier. It fills a blank model and never overwrites a plate or badge reading.")}>
                  {t("Classifier")}: {facts.classifier.label}
                  {facts.classifier.confidence != null ? ` · ${Math.round(facts.classifier.confidence * 100)}%` : ''}
                </p>
              )}
              {frame.taste != null && (
                <p className="muted taste-score" title={t("Learned taste: ranks this frame against its burst. A sort signal, not a keeper.")}>{t('Taste {score}', { score: frame.taste.toFixed(2) })}</p>
              )}
              <p className="insp-path mono muted selectable" title={frame.path}>{frame.path}</p>
              {frame.error && <p className="error-text selectable">{frame.error}</p>}
            </section>
          </>
        )}

        {tab === 'cars' && (
          <>
            {kind !== 'portrait' && (
              <div className="insp-ident">
                <button className="ghost small" disabled={guess === t('Asking…')} onClick={() => void identify(frame.path)}
                  title={t("Ask about this photo. Nothing is saved.")}>{t("Identify")}</button>
                {guess && <span className="mono selectable" style={{ fontSize: 12 }}>{guess}</span>}
              </div>
            )}
            {peopleBoxesOnly && <p className="insp-people-note muted">{t('People boxes are shown but people reading is off for this album')}</p>}
            <DetectionsTable
              detections={shownDetections}
              selectedId={detection.selectedId}
              hoveredId={detection.hoveredId}
              categoryFilter={detection.categoryFilter}
              onSelect={detection.onSelect}
              onHover={detection.onHover}
              onFilterChange={detection.onFilterChange}
              onEdit={onEdit}
              allDetections={shownAllDetections}
              allFrames={allFrames}
              known={known}
              frameBurstKey={frame.burst_key}
              emptyMessage={frame.status === 'done'
                ? kind === 'motorsport' || detection.categoryFilter === 'vehicles'
                  ? t('No {subjects} found in this photo', { subjects: SUBJECT_WORDS.vehicles.many })
                  : t('No subjects found in this photo')
                : undefined}
            />
          </>
        )}

        {tab === 'burst' && (
          <>
            {stack && stack.frames.length > 0 ? (
              <>
                <p className="insp-burst-head">
                  {tn('1 frame', '{n} frames', stack.frames.length, { n: stack.frames.length })}
                  {stack.frames.length > 1 ? ` · ${keepers === 0 ? t('No keeper') : tn('1 keeper', '{n} keepers', keepers, { n: keepers })}` : ''}
                  {lowStar && <span className="tag insp-lowstar" title={t("No frame in this burst is rated 4 stars or more")}>{lowStar}</span>}
                </p>
                {stack.frames.length > 1 && (
                  <div className="insp-burst-actions">
                    <button type="button" className="ghost small" onClick={() => onStackAction('keep')} title={t("Keep this photo and cull the rest of the burst (B)")}>{t("Keep this, cull the rest")}<kbd>B</kbd></button>
                    <button type="button" className="ghost small danger" onClick={() => onStackAction('cull')} title={t("Cull the whole burst (Shift+B)")}>{t("Cull burst")}<kbd>Shift B</kbd></button>
                  </div>
                )}
                <ul className="insp-frames">
                  {stack.frames.map((f) => {
                    const isKeeper = keeperIds.has(f.id);
                    return (
                      <li key={f.id}>
                        <button type="button" className={`insp-frame${f.id === frame.id ? ' on' : ''}${culled(f) ? ' culled' : ''}`} onClick={() => onSelectFrame(f.id)} title={f.path}>
                          <span className="insp-thumb"><LoadableImage src={asset(f.thumb_path)} alt={filename(f.path)} /></span>
                          <span className="insp-frame-name mono selectable">{filename(f.path)}</span>
                          {isKeeper && <span className={`insp-keeper${f.picked ? ' picked' : ''}`} title={f.picked ? t('Keeper, picked by you') : t('Keeper, the engine’s best of the burst')}><Icon name="check" size={12} /></span>}
                          <span className="insp-frame-stars">{'\u2605'.repeat(frameStars(f))}</span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </>
            ) : (
              <p className="muted">{t("This photo is not in a burst.")}</p>
            )}
          </>
        )}
      </div>
    </div>
  );
}
