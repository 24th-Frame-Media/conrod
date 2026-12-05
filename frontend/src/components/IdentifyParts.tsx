import { asset } from '../lib/api';
import {
  actionLabel, confidencePercent, confidenceTone, displayPath, fileName, prettyReply, sourceLabel,
} from '../lib/identifyFlow.mjs';
import { visionLaneWords, type VisionAction, type VisionOffReason } from '../lib/vision.mjs';
import { SUBJECT_WORDS } from '../lib/subjects.mjs';
import type { IdentifyItem } from '../lib/types';
import { t } from '../lib/i18n.mjs';
import { engineText } from '../lib/engineText.mjs';
import { entryConfidence, vehicleName } from '../lib/entryCheck.mjs';

/** The album's resolved subject words (subjects.mjs), or the neutral default. */
type Subject = import('../lib/subjects.mjs').SubjectWords;

/** Why a subject got no make, colour or team when vision is off, with the way to change that. */
function VisionWhy({ reason, onAction }: { reason: VisionOffReason; onAction?: (id: VisionAction['id']) => void }) {
  const { why, action } = visionLaneWords(reason);
  return (
    <>
      {t(why)}
      {action && onAction && (
        <button type="button" className="ghost small id-vision-action" onClick={() => onAction(action.id)}>{t(action.label)}</button>
      )}
    </>
  );
}

/** The photo the subject was read from, by file name; a crop's own file name says nothing. */
const caption = (item: IdentifyItem) => item.path?.split(/[\\/]/).pop() || fileName(item);

export const hash = (number: string | null | undefined) => (number ? (number.startsWith('#') ? number : `#${number}`) : t('No number'));

/** A field chip under the model's reply, only when the engine read something. */
export function Chips({ item }: { item: IdentifyItem }) {
  const fields: [string, string | null | undefined][] = [
    ['no', item.number], ['make', item.make], ['model', item.model],
    ['team', item.team], ['colour', item.colour], ['plate', item.plate],
  ];
  const shown = fields.filter(([, value]) => Boolean(value && String(value).trim()));
  if (!shown.length) return null;
  return (
    <div className="id-chips">
      {shown.map(([key, value]) => <span className="id-chip" key={key}><b>{key}</b> {value}</span>)}
    </div>
  );
}

function FieldCell({ label, value, pending = false, muted = false }: {
  label: string; value?: string | null; pending?: boolean; muted?: boolean;
}) {
  const text = value && String(value).trim();
  return (
    <div className="id-field-cell">
      <span className="id-field-label mono">{t(label)}</span>
      {text ? (
        <span className={`id-field-val${muted ? ' muted' : ''}`} title={text}>{text}</span>
      ) : pending ? (
        <span className="id-field-pending mono">{t("reading…")}</span>
      ) : (
        <span className="id-field-val empty mono">{t("None")}</span>
      )}
    </div>
  );
}

/**
 * One identify worker's HUD card: its photo, live stage, number/confidence, and the structured
 * fields populated from the engine's reading. Clicking the card opens the full detail view
 * (including raw prompt, model JSON reply, and trace).
 */
export function IdentifyLane({ worker, item, live, name = 'Worker', ocrOnly = false, layout = 'card', visionOff, onVisionAction, onOpen, subject }: {
  worker: number; item: IdentifyItem | null; prompt?: string; live: boolean; name?: string; ocrOnly?: boolean; layout?: 'card' | 'tile'; onOpen: () => void;
  subject?: Subject;
  /** Why the vision model is not asked, when it is not: the card says so instead of the not-read line. */
  visionOff?: VisionOffReason | null;
  onVisionAction?: (id: VisionAction['id']) => void;
}) {
  const w = subject ?? SUBJECT_WORDS.subjects;
  const image = item ? asset(displayPath(item)) : '';
  const makeModel = vehicleName(item?.make, item?.model);
  const visionPending = Boolean(item && live && !ocrOnly && !visionOff);
  const title = makeModel
    || (item
      ? (ocrOnly ? (live ? t(w.fields.ocrLive) : t('OCR complete'))
        : visionOff ? t(visionLaneWords(visionOff).title)
          : live ? t('Reading…') : t(w.fields.notRead))
      : t('Waiting for a {subject}', { subject: t(w.one) }));
  const source = sourceLabel(item?.number_source);
  // Confidence is about the number: a subject with no number read is not a 0% reading.
  // The entry list outranks the model's own percentage: "entry list" or "not sure".
  const entryWords = item?.number ? entryConfidence(item) : null;
  const conf = item?.number && !entryWords ? confidencePercent(item.number_conf) : null;
  const tone = item?.entry === 'not_listed' ? 'warn' : confidenceTone(item?.number_conf);
  const label = `${name} ${String(worker + 1).padStart(2, '0')}`;
  const offAction = visionOff ? visionLaneWords(visionOff).action : null;

  const viewfinder = (
    <div className="id-view id-view-lane">
      {image && <span className="id-view-fill" style={{ backgroundImage: `url("${image}")` }} aria-hidden="true" />}
      {image
        ? <img src={image} alt="" draggable={false} loading="eager" />
        : <span className="id-view-empty">{live ? t("Opening the RAW…") : t('This worker has no {subject} yet.', { subject: t(w.one) })}</span>}
      <span className="id-corner tl" aria-hidden="true" /><span className="id-corner tr" aria-hidden="true" />
      <span className="id-corner bl" aria-hidden="true" /><span className="id-corner br" aria-hidden="true" />
      {live && <span className="id-scanline" aria-hidden="true" />}
    </div>
  );
  // The photo's file name lives under the picture, not on it.
  const file = item ? <span className="ing-file mono muted" title={item.path || displayPath(item)}>{caption(item)}</span> : null;

  const fields = (
    <div className="id-fields-wrap">
      <div className="id-fields-grid">
        <FieldCell
          label={w.fields.makeModel}
          value={makeModel || (ocrOnly ? t('Waiting for vision') : visionOff ? t('Vision off') : null)}
          pending={visionPending && !makeModel}
          muted={!makeModel && (ocrOnly || Boolean(visionOff))}
        />
        <FieldCell label={w.fields.plate} value={item?.plate} pending={Boolean(item && live && ocrOnly && !item.plate)} />
        <FieldCell
          label={w.fields.colour}
          value={item?.colour || (ocrOnly ? t('Waiting for vision') : null)}
          pending={visionPending && !item?.colour}
          muted={!item?.colour && ocrOnly}
        />
        <FieldCell label={w.fields.team} value={item?.team} pending={visionPending && !item?.team} />
      </div>
      {item?.action?.length ? (
        <div className="id-action-row">
          <span className="id-field-label mono">{t("Action")}</span>
          <div className="id-action-tags">{item.action.map((tag) => <span className="tag" key={tag}>{t(actionLabel(tag))}</span>)}</div>
        </div>
      ) : null}
      {item?.failures?.length ? <span className="id-failures">{item.failures.map(engineText).join(' · ')}</span> : null}
      {offAction && onVisionAction && (
        <button type="button" className="ghost small id-vision-action" onClick={(e) => { e.stopPropagation(); onVisionAction(offAction.id); }}>{t(offAction.label)}</button>
      )}
    </div>
  );

  return (
    <section
      className={`id-lane${layout === 'tile' ? ' tile' : ''}${live ? ' live' : item ? ' done' : ' idle'}${item ? ' clickable' : ''}`}
      aria-label={t('{role} {n}', { role: name === 'Worker' ? t('Worker') : name === 'OCR' ? t('OCR worker') : t('Vision worker'), n: worker + 1 })}
      onClick={() => { if (item) onOpen(); }}
    >
      <header className="id-lane-head">
        <span className="id-lane-name mono">{label}</span>
        <span className={`id-lane-stage ${item?.stage ?? 'idle'}`}>{item ? item.stage : t('idle')}</span>
        {source && <span className="id-src-chip mono">{source}</span>}
        {layout === 'tile' && (entryWords
          ? <span className={`id-lane-conf id-lane-head-right ${tone}`}>{entryWords}</span>
          : conf != null
          ? <span className={`id-lane-conf id-lane-head-right mono ${tone}`}>{conf}%</span>
          : <span className="id-lane-conf id-lane-head-right muted">{t("None")}</span>)}
        {live && <i className={`id-lane-dot${layout === 'tile' ? ' compact' : ''}`} aria-hidden="true" />}
      </header>

      {layout === 'tile' ? (
        <div className="id-lane-split">
          <div className="id-lane-split-left">
            {viewfinder}
            {file}
            <div className="id-lane-result compact" key={item?.detection_id ?? 'empty'}>
              <span className="id-lane-number mono">{hash(item?.number)}</span>
              <span className="id-lane-title-inline muted" title={title}>{title}</span>
            </div>
          </div>
          <div className="id-lane-split-right">{fields}</div>
        </div>
      ) : (
        <>
          {viewfinder}
          {file}
          <div className="id-lane-result" key={item?.detection_id ?? 'empty'}>
            <span className="id-lane-number mono">{hash(item?.number)}</span>
            <div className="id-lane-facts">
              <b>{title}</b>
              <span className="muted">{[item?.colour, item?.plate].filter(Boolean).join(' · ') || source || t('None')}</span>
            </div>
            {entryWords
              ? <span className={`id-lane-conf ${tone}`}>{entryWords}</span>
              : conf != null
              ? <span className={`id-lane-conf mono ${tone}`}>{conf}%</span>
              : <span className="id-lane-conf muted">{t("None")}</span>}
          </div>
          {fields}
        </>
      )}
    </section>
  );
}

/** The full page for one subject: the picture with its number, the question, the reply and the trace. */
export function IdentifyDetail({ detail, prompt, live, visionOff, onVisionAction, subject }: {
  detail: IdentifyItem | null; prompt?: string; live: boolean; subject?: Subject;
  visionOff?: VisionOffReason | null; onVisionAction?: (id: VisionAction['id']) => void;
}) {
  const w = subject ?? SUBJECT_WORDS.subjects;
  const number = hash(detail?.number);
  const title = vehicleName(detail?.make, detail?.model) || (detail ? (visionOff ? t(visionLaneWords(visionOff).title) : t(w.fields.notRead)) : t('No {subject} read yet', { subject: t(w.one) }));
  const source = sourceLabel(detail?.number_source);
  const entryWords = detail?.number ? entryConfidence(detail) : null;
  const conf = detail?.number && !entryWords ? confidencePercent(detail.number_conf) : null;
  const tone = detail?.entry === 'not_listed' ? 'warn' : confidenceTone(detail?.number_conf);
  const image = detail ? asset(displayPath(detail)) : '';
  return (
    <div className="id-main">
      <section className="id-left" aria-label={t('{subject} being read', { subject: t(w.title) })}>
        <div className="id-view">
          {image && <span className="id-view-fill" style={{ backgroundImage: `url("${image}")` }} aria-hidden="true" />}
          {image
            ? <img src={image} alt="" draggable={false} loading="eager" />
            : <span className="id-view-empty">{t('No picture for this {subject} yet.', { subject: t(w.one) })}</span>}
          <span className="id-corner tl" aria-hidden="true" /><span className="id-corner tr" aria-hidden="true" />
          <span className="id-corner bl" aria-hidden="true" /><span className="id-corner br" aria-hidden="true" />
          {live && <span className="id-scanline" aria-hidden="true" />}
          {detail && <span className="id-file" title={detail.path || displayPath(detail)}>{caption(detail)}</span>}
        </div>

        <div className="id-result" key={detail?.detection_id ?? 'empty'}>
          <div className="id-number">
            <span>{number}</span>
            {source && <span className={`id-src${source === 'VLM' ? ' vlm' : ''}`}>{source}</span>}
          </div>
          <div className="id-facts">
            <b>{title}</b>
            {detail?.team && <span>{detail.team}</span>}
            <span className="muted">{[detail?.colour, detail?.plate].filter(Boolean).join(' · ') || t('No colour or plate read')}</span>
            {detail?.failures?.length ? <span className="id-failures">{detail.failures.map(engineText).join(' · ')}</span> : null}
          </div>
          <div className="id-conf">
            <span className="id-conf-label">{t("Confidence")}</span>
            {conf != null ? (
              <>
                <span className="id-conf-bar"><i className={tone} style={{ width: `${conf}%` }} /></span>
                <span className={`id-conf-pct mono ${tone}`}>{conf}%</span>
              </>
            ) : entryWords ? <span className={`id-conf-pct ${tone}`}>{entryWords}</span> : <span className="muted">{t("None")}</span>}
          </div>
        </div>
      </section>

      <aside className="id-right" aria-label={t("What the model was asked and said")}>
        <section className="id-panel id-ask">
          <h4>{t("Asking")}</h4>
          {prompt
            ? <pre className="mono">{prompt}</pre>
            : <p className="muted id-panel-empty">{detail ? (visionOff ? <VisionWhy reason={visionOff} onAction={onVisionAction} /> : t('No prompt for this {subject}.', { subject: t(w.one) })) : t("Waiting…")}</p>}
        </section>
        <section className="id-panel id-reply">
          <h4>{t("Model says")}</h4>
          {detail?.reply
            ? <pre className="mono">{prettyReply(detail.reply)}</pre>
            : <p className="muted id-panel-empty">{detail ? t("OCR and entry list only") : t("Waiting…")}</p>}
          {detail?.action?.length ? (
            <div className="id-action-tags">{detail.action.map((tag) => <span className="tag" key={tag}>{t(actionLabel(tag))}</span>)}</div>
          ) : null}
          {detail && <Chips item={detail} />}
        </section>
        <section className="id-panel id-trace">
          <h4>{t("Trace")}</h4>
          {detail?.trace?.length ? (
            <ol className="id-trace-lines">
              {detail.trace.map((line, i) => (
                <li className="id-trace-line" key={`${i}:${line}`}>
                  <span className="id-trace-n">{String(i + 1).padStart(2, '0')}</span>
                  <span>{line}</span>
                </li>
              ))}
            </ol>
          ) : <p className="muted id-panel-empty">{t("No trace yet")}</p>}
        </section>
      </aside>
    </div>
  );
}
