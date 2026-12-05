import { useEffect, useState } from 'react';
import { useRun } from '../state/hooks';
import { FilePick, Icon } from '../components/basics';
import { Sheet } from '../components/Sheet';
import { ShootTypeSelect } from '../components/ShootTypeSelect';
import { PresetPolicy } from '../components/PresetPolicy';
import { isOn, type Overrides, type PolicySummary } from '../lib/presetPolicy.mjs';
import { profileOf } from '../lib/wizard.mjs';
import { StrictnessSlider } from '../components/StrictnessSlider';
import { GroupingFields, groupingOf, type GroupingValues } from '../components/GroupingFields';
import { call, chooseFolder } from '../lib/api';
import { filename } from '../lib/review';
import { WORKFLOW_OPTIONS, workflowHint, workflowModeOf } from '../lib/workflow.mjs';
import { IDENTIFY_SCOPE_OPTIONS, identifyScopeOf } from '../lib/identify.mjs';
import { importActionLabel, importBlockedReason, policySentence, writePromise, writesOnImport } from '../lib/importSheet.mjs';
import { profileParent, type ScanArgs, type Scope, type Settings, type Status } from '../lib/types';
import { t } from '../lib/i18n.mjs';

export type ScanDraft = { root: string; label: string };
/** What the sheet remembers for next time (and what the new album copies): shoot type, strictness, burst gap, stacking. */
export type ImportDefaults = {
  scan_profile: string; blur_strictness?: string; burst_gap: number;
  grouping_stacks: boolean; grouping_sensitivity: string; grouping_pause: number;
  grouping_keep_pans: boolean; grouping_focus_anchor: boolean; grouping_merge?: boolean;
  /** `both` | `cull` | `identify`; travels with the scan and becomes the album's own setting. */
  workflow_mode: string;
  /** `keepers` | `everything`; travels with the scan (as `identifyScope`) and becomes the album's setting. */
  identify_scope: Scope;
  /** The sheet's one XMP write tick: ratings, a pick label and the pick keyword during the scan. */
  write_xmp: boolean;
};
type Props = {
  draft: ScanDraft; setDraft: (d: ScanDraft) => void; profile: string; setProfile: (p: string) => void;
  settings: Settings; status: Status; busy: boolean;
  /** Photos the chosen folder holds, once something has read it; null until then. */
  photoCount?: number | null;
  onStart: (args: ScanArgs, defaults: ImportDefaults) => void;
  visible: boolean; onClose: () => void;
};

const DEFAULT_GAP = 1.5;

/** Import sheet: folder, album name, shoot type and its collapsed checklist, then a footer that never scrolls away. */
export function ImportDialog({ draft, setDraft, profile, setProfile, settings, status, busy, photoCount = null, onStart, visible, onClose }: Props) {
  const run = useRun();
  const [recursive, setRecursive] = useState(true);
  const [strictness, setStrictness] = useState('moderate');
  const [strictnessTouched, setStrictnessTouched] = useState(false);
  const [burstGap, setBurstGap] = useState(String(DEFAULT_GAP));
  const [grouping, setGrouping] = useState<GroupingValues>(groupingOf(settings));
  const [workflow, setWorkflow] = useState(() => workflowModeOf(settings.workflow_mode));
  const [identifyScope, setIdentifyScope] = useState<Scope>(() => identifyScopeOf(settings.identify_scope));
  const [writeXmp, setWriteXmp] = useState(() => writesOnImport(settings));
  const [overrides, setOverrides] = useState<Overrides>({});
  const [policy, setPolicy] = useState<PolicySummary | null>(null);
  const [policyOpen, setPolicyOpen] = useState(false);
  const [entries, setEntries] = useState('');
  useEffect(() => {
    if (!visible) return;
    // The photographer's own level from setup, when they chose one; otherwise the usual default. The engine applies it to the album either way.
    const mine = profileOf(settings).blur;
    setStrictness(mine ?? (typeof settings.blur_strictness === 'string' ? settings.blur_strictness : 'moderate'));
    setStrictnessTouched(false);
    setBurstGap(String(Number(settings.burst_gap) > 0 ? settings.burst_gap : DEFAULT_GAP));
    setGrouping(groupingOf(settings));
    setWorkflow(workflowModeOf(settings.workflow_mode));
    setIdentifyScope(identifyScopeOf(settings.identify_scope));
    setWriteXmp(writesOnImport(settings));
    setOverrides({});
    setPolicyOpen(false);
    setEntries('');
  }, [visible]); // eslint-disable-line react-hooks/exhaustive-deps -- seed from the saved defaults each time the sheet opens

  const readsNumbers = policy ? isOn(policy, 'numbers') : false;
  const carShoot = policy ? isOn(policy, 'vehicles') : true;
  const changeProfile = (next: string) => { setProfile(next); setOverrides({}); };
  const scanning = status.activeJob !== null;
  const gap = Number(burstGap);
  const gapOk = Number.isFinite(gap) && gap > 0 && gap <= 60;

  const setRoot = (root: string) => {
    // The label follows the folder name until the user types their own.
    const following = !draft.label || draft.label === filename(draft.root);
    setDraft({ root, label: following ? (root ? filename(root) : '') : draft.label });
  };
  const browse = async () => { const path = await chooseFolder(); if (path) setRoot(path); };
  const start = () => {
    onStart(
      { root: draft.root.trim(), label: draft.label.trim() || filename(draft.root), profile, recursive, stage: 'all', overrides },
      { scan_profile: profile, blur_strictness: strictnessTouched ? strictness : undefined, burst_gap: gapOk ? gap : DEFAULT_GAP, ...grouping, workflow_mode: workflow, identify_scope: identifyScope, write_xmp: writeXmp },
    );
    onClose();
  };
  if (!visible) return null;
  const blocked = importBlockedReason({ root: draft.root, busy, gapOk });
  return (
    <Sheet label={t('Import photos')} className="import-sheet" onClose={onClose}>
        <button className="close-x" aria-label={t("Close")} onClick={onClose}><Icon name="x" /></button>
        <div className="import-sheet-body">
          <h2>{t("Import photos")}</h2>
          <p className="lede">{t("Choose a folder and what you shot. Conrod reads, sorts and picks keepers in one go.")}</p>
          <p className="muted import-write-promise">{writePromise({
            autoApply: writeXmp, rating: writeXmp, label: writeXmp, picks: writeXmp,
            colour: typeof settings.pick_label === 'string' ? settings.pick_label : 'Blue',
          })}</p>
          <label className="import-check import-write-check">
            <input type="checkbox" checked={writeXmp} onChange={(e) => setWriteXmp(e.target.checked)} />
            <span><b>{t('Write ratings and picks to XMP as it scans')}</b></span>
          </label>

          <div className="import-field">
            <label htmlFor="import-folder">{t("Folder")}</label>
            <div className="field-row">
              <input id="import-folder" value={draft.root} spellCheck={false} placeholder={t("Choose a folder")} onChange={(e) => setRoot(e.target.value)} />
              <button className="ghost" onClick={browse}>{t("Browse…")}</button>
            </div>
            <small className="muted">{t("Or drop a folder anywhere on the window.")}</small>
          </div>
          <div className="import-field">
            <label htmlFor="import-label">{t("Album name")}</label>
            <input id="import-label" value={draft.label} placeholder={t("Taken from the folder name")} onChange={(e) => setDraft({ ...draft, label: e.target.value })} />
          </div>
          <div className="import-field">
            <label htmlFor="import-shoot">{t("Shoot type")}</label>
            <ShootTypeSelect id="import-shoot" value={profile} onChange={changeProfile} />
            <div className="import-what">
              <p className="import-what-line">
                <span>{policySentence(policy) ? t(policySentence(policy)) : t('Checking what this shoot type does…')}</span>
                <button type="button" className="import-what-toggle" aria-expanded={policyOpen} aria-controls="import-what-body" onClick={() => setPolicyOpen((open) => !open)}>{policyOpen ? t("Hide") : t("Change")}</button>
              </p>
              <div id="import-what-body" className="import-what-body" hidden={!policyOpen}>
                <PresetPolicy preset={profile} overrides={overrides} onChange={setOverrides} onSummary={setPolicy} />
              </div>
            </div>
          </div>
          <div className="import-field">
            <label htmlFor="import-workflow">{t("Workflow")}</label>
            <select id="import-workflow" value={workflow} onChange={(e) => setWorkflow(workflowModeOf(e.target.value))}>
              {WORKFLOW_OPTIONS.map((option) => <option key={option.id} value={option.id}>{t(option.label)}</option>)}
            </select>
            <small className="muted">{t(workflowHint(workflow, { vehicles: carShoot }))}</small>
          </div>
          <div className="import-field">
            <label htmlFor="import-identify-scope">{t("Read")}</label>
            <select id="import-identify-scope" value={identifyScope} onChange={(e) => setIdentifyScope(identifyScopeOf(e.target.value))}>
              {IDENTIFY_SCOPE_OPTIONS.map((option) => <option key={option.id} value={option.id}>{t(option.label)}</option>)}
            </select>
            <small className="muted">{t((IDENTIFY_SCOPE_OPTIONS.find((option) => option.id === identifyScope) ?? IDENTIFY_SCOPE_OPTIONS[0]).hint)}</small>
          </div>
          <div className="import-field">
            <label>{t("Strictness")}</label>
            <StrictnessSlider value={strictness} onChange={(v) => { setStrictness(v); setStrictnessTouched(true); }} />
          </div>

          <details className="import-advanced">
            <summary>{t("Advanced")}</summary>
            <div className="import-advanced-body">
              <label className="import-check"><input type="checkbox" checked={recursive} onChange={(e) => setRecursive(e.target.checked)} /><span><b>{t("Include subfolders")}</b></span></label>
              <div className="import-gap">
                <label htmlFor="import-gap"><b>{t("Burst gap")}</b><small>{t("Photos closer together than this share a burst. You can change it later; bursts regroup at once.")}</small></label>
                <span className="import-gap-input"><input id="import-gap" type="number" min={0.1} max={60} step={0.1} value={burstGap} aria-invalid={!gapOk} onChange={(e) => setBurstGap(e.target.value)} /><span className="muted">s</span></span>
              </div>
              <GroupingFields value={grouping} onChange={(patch) => setGrouping((current) => ({ ...current, ...patch }))} idPrefix="import" />
              {readsNumbers && (
                <div className="field-row import-entries"><FilePick label={t('Entry list (CSV or JSON)…')} accept=".csv,text/csv,.json,application/json" onFile={(file) => void run(async () => { const result = await call<{ count: number }>('import_entries', { csv: await file.text() }); setEntries(t('{count} entries loaded', { count: result.count })); })} /><span className="muted">{entries}</span></div>
              )}
            </div>
          </details>
        </div>
        <div className="import-foot">
          {blocked && <p className="import-foot-reason selectable">{t(blocked)}</p>}
          {scanning && <span className="muted import-foot-note">{t("This album joins the queue")}{(status.queue ?? []).length ? t(' ({count} already waiting)', { count: (status.queue ?? []).length }) : ''} {t('and starts when this import finishes.')}</span>}
          <button className="ghost" onClick={onClose}>{t("Cancel")}</button>
          <button className="primary" disabled={blocked !== null} onClick={start}>{t(importActionLabel({ count: photoCount, scanning }))}</button>
        </div>
      </Sheet>
  );
}
