import { useCallback, useEffect, useMemo, useRef, useState } from 'react';
import { call, engine, mocked } from '../lib/api';
import { builtinVisionEnabled, localModelNeeds, needsLine, setBuiltinVision, vramConsequence, vramWords } from '../lib/aiCard.mjs';
import {
  PEOPLE_ANSWERS, PEOPLE_PRESETS, READ_KEYS, READ_LABELS, WIZARD_GROUPS, WIZARD_STEPS, answersFromProfile, buildProfile, choiceTitle, listWords,
  orderSelected, prefilledReads, profileOf, readerApplies, summaryLines, type PeopleAnswer, wizardLanguageOptions, wizardScreenTitle,
  wizardStepName,
} from '../lib/wizard.mjs';
import { sizeChoice, sizeDownloadBytes, sizeDownloadIds, sizeOption, sizeToInstall, wizardSizeChoice, wizardSizeOptions } from '../lib/modelSize.mjs';
import type { DeciderStatus, ModelInfo, ModelSizes, Settings } from '../lib/types';
import { Icon, Portal } from './basics';
import { StrictnessSlider } from './StrictnessSlider';
import { getLocaleChoice, setLocale, t } from '../lib/i18n.mjs';
import { useLocale } from '../state/useLocale';

type Props = {
  visible: boolean;
  settings: Settings;
  /** The settings the engine saved, so the rest of the app sees the new profile and default shoot type. */
  onSaved: (settings: Settings) => void;
  onClose: () => void;
  /** Closes the wizard (after saving) and opens Settings, for the vision services. */
  onOpenSettings: () => void;
  toast: (message: string, options?: { tone?: 'ok' | 'error' }) => void;
};

const gb = (bytes: number) => (bytes / 2 ** 30).toFixed(1) + ' GB';
/** Dev mock only: `&wizstep=3` opens the wizard on that screen for screenshots. */
const devStep = () => (import.meta.env.DEV && mocked ? Math.min(WIZARD_STEPS.length - 1, Math.max(0, Number(new URLSearchParams(location.search).get('wizstep')) || 0)) : 0);

/**
 * First-run setup: five short screens that tune Conrod to the photographer. Every answer is optional (Enter or Next
 * keeps what Conrod does today; Skip setup keeps all of it) and nothing is saved until the last screen. The answers are
 * the photographer's own defaults per shoot type (`user_profile`): a new album copies them, the album can still
 * change any switch, and Conrod's own policy fills in the rest.
 */
export function SetupWizard({ visible, settings, onSaved, onClose, onOpenSettings, toast }: Props) {
  const initial = useMemo(() => answersFromProfile(profileOf(settings)), [settings, visible]); // eslint-disable-line react-hooks/exhaustive-deps -- seed each time it opens
  const [step, setStep] = useState(0);
  const [selected, setSelected] = useState<string[]>(initial.selected);
  const [defaultId, setDefaultId] = useState<string | null>(initial.defaultId);
  const [people, setPeople] = useState<Record<string, PeopleAnswer>>(initial.people);
  const [reads, setReads] = useState<Record<string, boolean>>(initial.reads);
  const [blur, setBlur] = useState<string | null>(initial.blur);
  const [momentsRank, setMomentsRank] = useState(initial.momentsRank);
  const [status, setStatus] = useState<DeciderStatus | null>(null);
  const [useDecider, setUseDecider] = useState<boolean | null>(null);
  // The engine's own row for the built-in vision pair, so the download fetches
  // exactly what the server would load and the size is real.
  const [visionRow, setVisionRow] = useState<ModelInfo | null>(null);
  const [useVision, setUseVision] = useState<boolean | null>(null);
  const [deciderRow, setDeciderRow] = useState<ModelInfo | null>(null);
  // Best quality or Smaller and faster: the engine's facts and the answer.
  const [sizes, setSizes] = useState<ModelSizes | null>(null);
  const [size, setSizeWord] = useState<string>(() => sizeChoice(settings));
  const [saving, setSaving] = useState(false);
  const sheet = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!visible) return;
    setStep(devStep());
    setSelected(initial.selected); setDefaultId(initial.defaultId); setPeople(initial.people); setReads(initial.reads);
    setBlur(initial.blur); setMomentsRank(initial.momentsRank); setUseDecider(null); setStatus(null);
    setVisionRow(null); setUseVision(null); setDeciderRow(null); setSizes(null); setSizeWord(sizeChoice(settings));
  }, [visible]); // eslint-disable-line react-hooks/exhaustive-deps -- reseed on open only
  useEffect(() => {
    if (!visible || step !== 3 || status) return;
    void engine.deciderStatus().then(setStatus).catch(() => undefined);
    void engine.modelsStatus()
      .then((m) => {
        setVisionRow(m.rows.find((r) => r.id === 'builtin-vision') ?? null);
        setDeciderRow(m.rows.find((r) => r.id === 'decider') ?? null);
        setSizes(m.sizes ?? null);
      })
      .catch(() => undefined);
  }, [visible, step, status]);

  const ordered = useMemo(() => orderSelected(selected, defaultId), [selected, defaultId]);
  const asked = ordered.filter((id) => PEOPLE_PRESETS.includes(id));
  const answerFor = (id: string): PeopleAnswer => people[id] ?? 'around';
  const prefill = useMemo(() => prefilledReads(ordered, people), [ordered, people]);
  const checked = (key: string) => (typeof reads[key] === 'boolean' ? reads[key] : prefill[key]);
  // Merge into the stored profile so a re-run keeps newer-build shoot types, their presets and unknown keys.
  const profile = useMemo(
    () => buildProfile({ selected: ordered, people, reads, blur, momentsRank }, profileOf(settings)),
    [ordered, people, reads, blur, momentsRank, settings],
  );
  const lines = useMemo(() => summaryLines(profile), [profile]);

  const installed = status != null && status.installed && !status.needs_install && status.state !== 'no_gpu' && status.state !== 'no_vram';
  const wantDecider = useDecider ?? (installed ? status.enabled : false);
  // One size per model: the engine's own download and video-memory figures, with
  // the same wording for both (see needsLine). Below the video-memory figure the
  // model cannot be held. The wizard preselects the size this card holds, so the
  // recommendation and the selected radio are always the same one.
  const freeBytes = status?.gpu ? status.gpu.free : sizes?.freeBytes ?? null;
  const chosenSize = wizardSizeChoice(size, sizes ? [sizes.spotter, sizes.decider] : [], freeBytes);
  const visionSize = sizeOption(sizes?.spotter, sizeToInstall(chosenSize, sizes?.spotter, freeBytes) ?? 'small');
  const deciderSize = sizeOption(sizes?.decider, sizeToInstall(chosenSize, sizes?.decider, freeBytes) ?? 'small');
  const sizeChoices = sizes ? wizardSizeOptions([sizes.spotter, sizes.decider], freeBytes, chosenSize) : [];
  const visionNeeds = localModelNeeds('conrod-spotter-2b', visionSize && visionRow?.downloaded !== true
    ? { total_bytes: sizeDownloadBytes(visionSize), vramBytes: visionSize.vramBytes }
    : { vramBytes: visionRow?.vramBytes });
  const deciderNeeds = localModelNeeds('conrod-decider-local', deciderSize
    ? { total_bytes: sizeDownloadBytes(deciderSize), vramBytes: deciderSize.vramBytes }
    : { ...deciderRow, vramBytes: typeof status?.needs === 'number' ? status.needs : deciderRow?.vramBytes });
  const VISION_VRAM = visionNeeds.vram;
  const visionInstalled = visionRow?.downloaded === true;
  const visionAvailable = visionRow?.available !== false;
  const visionFits = status?.gpu != null && status.gpu.free >= VISION_VRAM;
  const builtinOn = builtinVisionEnabled(settings);
  const wantVision = useVision ?? (visionInstalled ? builtinOn : visionAvailable && visionFits);
  const deciderAvailable = deciderRow?.available !== false;
  const deciderFits = status?.gpu != null && status.gpu.free >= deciderNeeds.vram;
  const installDecider = status != null && !installed && wantDecider && deciderFits && deciderAvailable;
  useLocale();

  // Focus the first control of each screen, so the keyboard picks up where the eyes are.
  useEffect(() => {
    if (!visible) return;
    const first = sheet.current?.querySelector<HTMLElement>('[data-wizard-focus], input, select');
    first?.focus();
  }, [visible, step]);

  const save = useCallback(async (skip: boolean, then?: () => void) => {
    setSaving(true);
    try {
      const old = profileOf(settings);
      // Skipping keeps whatever profile there was and only marks the wizard as done.
      const next = skip ? { ...old, done: true } : profile;
      const patch: Record<string, unknown> = { user_profile: next };
      if (!skip && next.default_preset) patch.scan_profile = next.default_preset;
      const installVision = !skip && !visionInstalled && wantVision && visionAvailable;
      if (!skip && visionRow != null && wantVision !== builtinOn && (visionInstalled || installVision)) {
        patch.vlm_services = setBuiltinVision(settings, wantVision);
      }
      if (!skip && status != null && installed && wantDecider !== status.enabled) patch.use_decider = wantDecider;
      else if (!skip && installDecider) patch.use_decider = true;
      if (!skip && sizes != null && chosenSize !== sizeChoice(settings)) patch.model_size = chosenSize;
      const saved = await call<Settings>('save_settings', patch);
      onSaved(saved);
      if (installVision) {
        try {
          // Exactly the chosen size's files when the engine said which.
          const ids = sizeDownloadIds('spotter', visionSize);
          await engine.installModels(ids.length ? ids : [...(visionRow?.assets ?? [])]);
          toast(t("Downloading the photo helper. It carries on in the background."), { tone: 'ok' });
        } catch (e) {
          toast(String(e), { tone: 'error' });
        }
      }
      if (!skip && installDecider) {
        try {
          await engine.installDecider();
          toast(t("Downloading the moment judge. It carries on in the background."), { tone: 'ok' });
        } catch (e) {
          toast(String(e), { tone: 'error' });
        }
      }
      if (!skip) toast(t("Conrod is set up. Change any of it from Settings."), { tone: 'ok' });
      onClose();
      then?.();
    } catch (e) {
      toast(String(e), { tone: 'error' });
    } finally {
      setSaving(false);
    }
  }, [settings, profile, visionRow, visionInstalled, wantVision, visionAvailable, builtinOn, wantDecider, installDecider, installed, status, sizes, chosenSize, visionSize, onSaved, onClose, toast]);

  const last = step === WIZARD_STEPS.length - 1;
  const next = () => { if (last) void save(false); else setStep((s) => s + 1); };
  const back = () => setStep((s) => Math.max(0, s - 1));
  const skip = () => void save(true);

  // Enter goes on, Escape skips the whole setup. A focused button or list keeps its own Enter.
  useEffect(() => {
    if (!visible) return;
    const onKey = (e: KeyboardEvent) => {
      if (saving) return;
      if (e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); skip(); return; }
      if (e.key !== 'Enter' || e.shiftKey || e.ctrlKey || e.metaKey || e.altKey) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === 'BUTTON' || tag === 'SELECT' || tag === 'A' || tag === 'TEXTAREA') return;
      e.preventDefault();
      next();
    };
    window.addEventListener('keydown', onKey, true);
    return () => window.removeEventListener('keydown', onKey, true);
  });

  if (!visible) return null;
  const toggleShoot = (id: string) => setSelected((cur) => (cur.includes(id) ? cur.filter((x) => x !== id) : [...cur, id]));
  const defaultShown = ordered[0] ?? null;

  return (
    <Portal>
      <div className="import-overlay wizard-overlay">
        <div className="import-dialog wizard-sheet" role="dialog" aria-modal="true" aria-labelledby="wizard-title" ref={sheet}>
          <button type="button" className="close-x" aria-label={t("Skip setup")} title={t("Skip setup (Esc)")} onClick={skip} disabled={saving}><Icon name="x" /></button>
          <div className="wizard-head">
            <p className="wizard-step muted" aria-live="polite">{t('Step {step} of {total}', { step: step + 1, total: WIZARD_STEPS.length })}</p>
            {step === 0 && (
              <div className="wizard-lang">
                <label htmlFor="wizard-lang">{t('Language')}</label>
                <select id="wizard-lang" value={getLocaleChoice()} onChange={(e) => setLocale(e.target.value as Parameters<typeof setLocale>[0])}>
                  {wizardLanguageOptions().map((locale) => <option key={locale.code} value={locale.code}>{locale.name}</option>)}
                </select>
              </div>
            )}
          </div>
          <ol className="wizard-dots" aria-hidden="true">
            {WIZARD_STEPS.map((name, i) => <li key={name} className={i === step ? 'on' : i < step ? 'done' : ''} />)}
          </ol>

          {step === 0 && (
            <section aria-label={wizardStepName(0)}>
              <h2 id="wizard-title">{wizardScreenTitle(0)}</h2>
              <p className="lede">{t("Pick everything you shoot. Conrod uses it to decide what to look for and what to read. Skip it and nothing changes.")}</p>
              {WIZARD_GROUPS.map((group) => (
                <fieldset className="wizard-group" key={group.id}>
                  <legend>{t(group.category)}</legend>
                  <div className="wizard-chips">
                    {group.choices.map((choice) => (
                      <label key={choice.id} className={`wizard-chip${selected.includes(choice.id) ? ' on' : ''}`} title={t(choice.hint ?? group.hint)}>
                        <input type="checkbox" checked={selected.includes(choice.id)} onChange={() => toggleShoot(choice.id)} />
                        <span>{t(choice.title)}</span>
                      </label>
                    ))}
                  </div>
                </fieldset>
              ))}
              {ordered.length > 1 && (
                <div className="wizard-default">
                  <label htmlFor="wizard-default">{t("New imports start as")}</label>
                  <select id="wizard-default" value={defaultShown ?? ''} onChange={(e) => setDefaultId(e.target.value)}>
                    {ordered.map((id) => <option key={id} value={id}>{t(choiceTitle(id))}</option>)}
                  </select>
                </div>
              )}
              {ordered.length === 1 && <p className="muted wizard-note">{t('New imports will start as {type}.', { type: t(choiceTitle(ordered[0])) })}</p>}
            </section>
          )}

          {step === 1 && (
            <section aria-label={wizardStepName(1)}>
              <h2 id="wizard-title">{wizardScreenTitle(1)}</h2>
              <p className="lede">{t("Both are optional. Anything you leave alone keeps Conrod's usual choice for that shoot.")}</p>
              {asked.map((id) => (
                <fieldset className="wizard-ask" key={id}>
                  <legend>{t('At {type}', { type: t(choiceTitle(id)).toLowerCase() })}{t(", who is in your pictures?")}</legend>
                  {PEOPLE_ANSWERS.map((option) => (
                    <label key={option.id} className="wizard-radio">
                      <input type="radio" name={`people-${id}`} checked={answerFor(id) === option.id} onChange={() => setPeople((cur) => ({ ...cur, [id]: option.id }))} />
                      <span><b>{t(option.title)}</b><small>{t(option.hint)}</small></span>
                    </label>
                  ))}
                </fieldset>
              ))}
              <fieldset className="wizard-ask">
                <legend>{t("What should Conrod read?")}</legend>
                <p className="muted wizard-note">{t("Ticked ones come from what you shoot. Each works only where it can: numbers on subjects that wear them, names from faces.")}</p>
                <div className="wizard-reads">
                  {READ_KEYS.map((key) => {
                    const where = readerApplies(ordered, key, people);
                    const dead = ordered.length > 0 && where.length === 0;
                    return (
                      <label key={key} className={`wizard-read${checked(key) && !dead ? ' on' : ''}`}>
                        <input type="checkbox" checked={checked(key) && !dead} disabled={dead} onChange={(e) => setReads((cur) => ({ ...cur, [key]: e.target.checked }))} />
                        <span>
                          <b>{t(READ_LABELS[key])}</b>
                          {ordered.length > 0 && <small>{dead ? t("Nothing you shoot can use this") : t('For {types}', { types: listWords(where.map((id) => t(choiceTitle(id)).toLowerCase())) })}</small>}
                        </span>
                      </label>
                    );
                  })}
                </div>
              </fieldset>
            </section>
          )}

          {step === 2 && (
            <section aria-label={wizardStepName(2)}>
              <h2 id="wizard-title">{wizardScreenTitle(2)}</h2>
              <p className="lede">{t("How soft a photo can be before Conrod marks it as blurred.")}</p>
              <fieldset className="wizard-ask">
                <legend>{t("Blur check")}</legend>
                <label className="wizard-radio">
                  <input type="radio" name="blur" checked={blur === null} onChange={() => setBlur(null)} />
                  <span><b>{t("Match each shoot type")}</b><small>{t("Strict for portraits and property, forgiving for concerts and rally. The usual choice.")}</small></span>
                </label>
                <label className="wizard-radio">
                  <input type="radio" name="blur" checked={blur !== null} onChange={() => setBlur(blur ?? 'moderate')} />
                  <span><b>{t("Always the same level")}</b><small>{t("One level for every new album. You can still change it per album.")}</small></span>
                </label>
                {blur !== null && <StrictnessSlider value={blur} onChange={setBlur} />}
              </fieldset>
              <fieldset className="wizard-ask">
                <legend>{t("Moments")}</legend>
                <label className="wizard-radio">
                  <input type="checkbox" checked={momentsRank} onChange={(e) => setMomentsRank(e.target.checked)} />
                  <span>
                    <b>{t("Let moments help choose keepers")}</b>
                    <small>
                      {t("Conrod spots a first kiss, tyre smoke or a jump at its peak, and uses it to choose between frames that are equally sharp.\n                      It can be wrong, so a moment it is not sure about is only labelled Maybe. It never rescues a blurred frame and never pushes a sharp one down.")}</small>
                  </span>
                </label>
              </fieldset>
            </section>
          )}

          {step === 3 && (
            <section aria-label={wizardStepName(3)}>
              <h2 id="wizard-title">{wizardScreenTitle(3)}</h2>
              <p className="lede">{t("Conrod can read photos on this computer. It needs a graphics card with enough memory.")}</p>
              <div className="wizard-hardware" role="group" aria-label={t("Graphics card")}>
                {!status && <p className="muted">{t("Checking your graphics card")}</p>}
                {status && (
                  <>
                    <p><b>{status.gpu ? status.gpu.name : t("No graphics card found")}</b>
                      {status.gpu && <span className="muted"> {t('{used} video memory, {free} free', { used: gb(status.gpu.total), free: gb(status.gpu.free) })}</span>}</p>
                    {sizeChoices.length > 0 && (
                      <fieldset className="wizard-ask wizard-size">
                        <legend>{t("Model size")}</legend>
                        <p className="muted wizard-note">{t("Smaller and faster needs less video memory and reads about as well. Change it any time in Settings.")}</p>
                        {sizeChoices.map((option) => (
                          <label key={option.size} className={`wizard-radio${option.ready ? '' : ' off'}`}>
                            <input type="radio" name="model-size" checked={option.selected} disabled={!option.ready} onChange={() => setSizeWord(option.size)} />
                            <span>
                              <b>{option.label}</b>
                              {option.detail && <small className={option.recommended ? 'wizard-tag' : undefined}>{option.detail}</small>}
                            </span>
                          </label>
                        ))}
                      </fieldset>
                    )}
                    {!visionFits && (
                      <>
                        <p className="muted">
                          {t('The built-in vision model cannot run here ({reason}). Conrod still works with a vision service you set up in Settings.', { reason: status.gpu ? t('it needs about {size} of video memory and this has less', { size: vramWords(VISION_VRAM) }) : t('no graphics card it can use') })}</p>
                        <p className="muted wizard-vram-note">{vramConsequence({ visionFits: false })}</p>
                      </>
                    )}
                    {visionFits && visionAvailable && (
                      <label className="wizard-radio">
                        <input type="checkbox" checked={wantVision} onChange={(e) => setUseVision(e.target.checked)} />
                        <span>
                          <b>{visionInstalled ? t("Use the built-in reader") : t("Download the built-in reader")}</b>
                          <small>
                            {visionInstalled
                              ? t("Already on this computer, with the Conrod Spotter. It reads the subject: make, model, plate, race number, colour and caption.")
                              : t("Reads the subject: make, model, plate, race number, colour and caption. One download that carries on after setup.")}
                          </small>
                          <small className="wizard-needs">{needsLine('conrod-spotter-2b', visionSize
                            ? { total_bytes: sizeDownloadBytes(visionSize), vramBytes: visionSize.vramBytes }
                            : { total_bytes: visionNeeds.download, vramBytes: visionNeeds.vram }, { installed: visionInstalled })}</small>
                        </span>
                      </label>
                    )}
                    {visionRow?.available === false && (
                      <p className="muted">{t("The photo helper for this computer is not out yet.")}</p>
                    )}
                    {!installed && !deciderFits && (
                      <p className="muted">
                        {t('The built-in moment judge cannot run here ({reason}).', { reason: status.gpu ? t('it needs about {size} of video memory and this has less', { size: vramWords(deciderNeeds.vram) }) : t('no graphics card it can use') })}
                      </p>
                    )}
                    {(installed || (deciderFits && deciderAvailable)) && (
                      <label className="wizard-radio">
                        <input type="checkbox" checked={wantDecider} onChange={(e) => setUseDecider(e.target.checked)} />
                        <span>
                          <b>{installed ? t("Use the moment judge") : t("Download the moment judge")}</b>
                          <small>
                            {installed
                              ? t("Already on this computer. It judges which frames are the moment, and the shoot type.")
                              : t("Judges which frames are the moment, and the shoot type. One download that carries on after setup.")}
                          </small>
                          <small className="wizard-needs">{needsLine('conrod-decider-local', deciderSize
                            ? { total_bytes: sizeDownloadBytes(deciderSize), vramBytes: deciderSize.vramBytes }
                            : { total_bytes: deciderNeeds.download, vramBytes: deciderNeeds.vram }, { installed })}</small>
                        </span>
                      </label>
                    )}
                  </>
                )}
              </div>
              <p className="muted wizard-note">
                {t("Other vision models and services are set up in Settings.")}{' '}
                <button type="button" className="wizard-link" onClick={() => void save(false, onOpenSettings)} disabled={saving}>{t("Finish and open Settings")}</button>
              </p>
            </section>
          )}

          {step === 4 && (
            <section aria-label={wizardStepName(4)}>
              <h2 id="wizard-title">{wizardScreenTitle(4)}</h2>
              {lines.length === 0 ? (
                <p className="lede">{t("Conrod keeps its usual choices for new albums. You can set it up again from Settings any time.")}</p>
              ) : (
                <>
                  <p className="lede">{t("Here is what Conrod will do. New albums start from this; each album can still change any of it.")}</p>
                  <ul className="wizard-summary">
                    {lines.map((line, i) => (
                      <li key={line.preset}>
                        <b>{t(line.title)}</b>{i === 0 && <> <span className="wizard-tag">{t("new imports")}</span></>}
                        <p>
                          {t('Looks for {list}.', { list: listWords(line.looks) || t('nothing in particular') })}
                          {line.reads.length > 0 ? ` ${t('Reads {list}.', { list: listWords(line.reads) })}` : t(' Reads no text.')}
                          {line.moments ? ` ${t(line.moments[0].toUpperCase() + line.moments.slice(1))}.` : ''}
                          {` ${t('Blur check: {level}.', { level: t(line.blur) })}`}
                        </p>
                      </li>
                    ))}
                  </ul>
                </>
              )}
              {visionRow && !visionInstalled && wantVision && (
                <p className="muted wizard-note">{t("The photo helper starts downloading when you finish.")}</p>
              )}
              {installDecider && (
                <p className="muted wizard-note">{t("The moment judge starts downloading when you finish.")}</p>
              )}
            </section>
          )}

          <div className="wizard-actions">
            <span className="wizard-spacer" />
            {step > 0 && <button type="button" className="ghost" onClick={back} disabled={saving}>{t("Back")}</button>}
            <button type="button" className={step === 0 && selected.length === 0 && !last ? 'ghost' : 'primary'} data-wizard-focus={step === 4 ? '' : undefined} onClick={next} disabled={saving}>
              {last ? (saving ? t("Saving…") : lines.length ? t("Save and finish") : t("Finish")) : step === 0 && selected.length === 0 ? t("Skip this step") : t("Next")}
            </button>
          </div>
        </div>
      </div>
    </Portal>
  );
}
