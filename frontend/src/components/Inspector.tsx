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
  facts?: { number: string | null; vehicle: string | null; plate: string | null; team: string | null; colour: string | null } | null;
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
  if (kind === 'motorsport') return list.filter((d) => getCategory(d) === 'vehicle' || getCategory(d) === 'plate');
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
    setGuess('Asking…');
    try {
      const v = await call<Record<string, string | null>>('describe_image', { path });
      setGuess([v.make, v.model, v.colour, v.number && `#${v.number}`].filter(Boolean).join(' · ') || 'Nothing recognised');
    } catch (e) {
      setGuess(`Could not ask: ${e}`);
    }
  };

  if (!frame) {
    return (
      <div className="inspector" aria-label="Selected photograph">
        <p className="muted">{scanning ? 'Results appear here while the scan runs' : 'Select a photo'}</p>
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
  const carCount = shownDetections.length;

  return (
    <div className="inspector" aria-label="Selected photograph">
      <header className="insp-head">
        <h2 className="insp-title selectable" title={frame.path}>{title}</h2>
        {detail && <p className="insp-sub selectable">{detail}</p>}
        <p className="insp-file mono selectable" title={frame.path}>{file}{position ? ` · ${position}` : ''}</p>
        {(shot.camera || shot.settings) && <p className="insp-shot selectable">{[shot.camera, shot.settings].filter(Boolean).join(' · ')}</p>}
        {shot.taken && <p className="insp-shot selectable">{shot.taken}</p>}
        {frame.status !== 'done' && <span className="tag">{frame.status}</span>}
      </header>

      <div className="insp-decide" role="group" aria-label="Decide this photo">
        <button type="button" className={`decide-btn keep${frame.picked ? ' on' : ''}`} aria-pressed={Boolean(frame.picked)} title="Keeper (P)"
          onClick={() => onMark(frame.picked ? { picked: false } : applyDecision(frame, 'keep'))}>
          <Icon name="check" size={14} />Keeper<kbd>P</kbd>
        </button>
        <button type="button" className={`decide-btn reject${excluded ? ' on' : ''}`} aria-pressed={excluded} title={excluded ? 'Undo reject (X)' : 'Reject (X)'}
          onClick={() => onMark({ rejected: !excluded })}>
          <Icon name="x" size={14} />{excluded ? 'Undo reject' : 'Reject'}<kbd>X</kbd>
        </button>
      </div>
      <div className="insp-stars">
        <StarControl value={stars} onChange={(n) => onMark({ stars: n })} />
        <span className="insp-measured">{starSource(frame)}</span>
        <button type="button" className="link-btn" title="Back to the measured rating (U)" onClick={() => onMark({ stars: null, rejected: false })}>Clear<kbd>U</kbd></button>
      </div>
      {why && <p className="inspector-why selectable">{why}</p>}

      <div className="insp-tabs" role="tablist" aria-label="Inspector sections">
        <button type="button" role="tab" aria-selected={tab === 'photo'} className={tab === 'photo' ? 'on' : ''} onClick={() => setTab('photo')}>Photo</button>
        <button type="button" role="tab" aria-selected={tab === 'cars'} className={tab === 'cars' ? 'on' : ''} onClick={() => setTab('cars')}>Cars{carCount > 0 && <span className="insp-tab-count">{carCount}</span>}</button>
        <button type="button" role="tab" aria-selected={tab === 'burst'} className={tab === 'burst' ? 'on' : ''} onClick={() => setTab('burst')}>Burst</button>
      </div>

      <div className="insp-body" role="tabpanel">
        {tab === 'photo' && (
          <>
            {labels.length > 0 && (
              <section className="insp-section" aria-label="Framing">
                <h3>Framing</h3>
                <div className="comp-labels">
                  {labels.map((label) => (
                    <span key={label.id} className={label.tone === 'ok' ? 'tag' : `tag ${label.tone}`} title="Composition: measured framing, balance, background and leading lines. Nothing is culled.">{label.text}</span>
                  ))}
                </div>
              </section>
            )}
            {seen && (seen.sure.length > 0 || seen.maybe.length > 0 || seen.peak) && (
              <section className="insp-section" aria-label="Moments">
                <h3>Moments</h3>
                <div className="moment-tags">
                  {seen.sure.map((m) => <span key={m.tag} className="tag moment sure" title={describe(m)}>{m.label}</span>)}
                  {seen.maybe.map((m) => <span key={m.tag} className="tag moment maybe" title={`${describe(m)}. Not sure enough to change the order.`}>Maybe: {m.label}</span>)}
                  {seen.peak && <span className="tag moment sure" title="Conrod judged this the peak of its burst">Peak of burst</span>}
                  {lifted && <small className="moment-lift muted">{lifted}</small>}
                </div>
              </section>
            )}
            <section className="insp-section" aria-label="Details">
              <h3>Details</h3>
              <dl className="meta selectable">
                <dt>Size</dt>
                <dd>{frame.width ? `${frame.width} × ${frame.height}` : 'None'}</dd>
                <dt>Focus</dt>
                <dd>{frame.rating != null ? frame.rating.toFixed(3) : 'None'}</dd>
                <dt>Burst</dt>
                <dd>{frame.burst_key == null || (allFrames.length > 0 && allFrames.filter((f) => f.burst_key === frame.burst_key).length < 2) ? 'None' : frame.burst_key}</dd>
                {af && (<><dt title="Camera's autofocus area">AF box</dt><dd>{af}</dd></>)}
                {rows.map((row) => (<Fragment key={row.label}><dt>{row.label}</dt><dd title={row.value}>{row.value}</dd></Fragment>))}
              </dl>
              {frame.taste != null && (
                <p className="muted taste-score" title="Learned taste: ranks this frame against its burst. A sort signal, not a keeper.">Taste {frame.taste.toFixed(2)}</p>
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
                <button className="ghost small" disabled={guess === 'Asking…'} onClick={() => void identify(frame.path)}
                  title="Ask about this photo. Nothing is saved.">Identify</button>
                {guess && <span className="mono selectable" style={{ fontSize: 12 }}>{guess}</span>}
              </div>
            )}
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
              emptyMessage={frame.status === 'done' ? 'No subjects found in this photo' : undefined}
            />
          </>
        )}

        {tab === 'burst' && (
          <>
            {stack && stack.frames.length > 0 ? (
              <>
                <p className="insp-burst-head">
                  {stack.frames.length === 1 ? '1 frame' : `${stack.frames.length} frames`}
                  {stack.frames.length > 1 ? ` · ${keepers === 1 ? '1 keeper' : keepers === 0 ? 'No keeper' : `${keepers} keepers`}` : ''}
                  {lowStar && <span className="tag insp-lowstar" title="No frame in this burst is rated 4 stars or more">{lowStar}</span>}
                </p>
                {stack.frames.length > 1 && (
                  <div className="insp-burst-actions">
                    <button type="button" className="ghost small" onClick={() => onStackAction('keep')} title="Keep this photo and cull the rest of the burst (B)">Keep this, cull the rest<kbd>B</kbd></button>
                    <button type="button" className="ghost small danger" onClick={() => onStackAction('cull')} title="Cull the whole burst (Shift+B)">Cull burst<kbd>Shift B</kbd></button>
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
                          {isKeeper && <span className={`insp-keeper${f.picked ? ' picked' : ''}`} title={f.picked ? 'Keeper, picked by you' : 'Keeper, the engine\u2019s best of the burst'}><Icon name="check" size={12} /></span>}
                          <span className="insp-frame-stars">{'\u2605'.repeat(frameStars(f))}</span>
                        </button>
                      </li>
                    );
                  })}
                </ul>
              </>
            ) : (
              <p className="muted">This photo is not in a burst.</p>
            )}
          </>
        )}
      </div>
    </div>
  );
}
