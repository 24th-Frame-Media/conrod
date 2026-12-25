//! The Shoot settings sheet (`--page shoot-settings`, `--sheet shoot-settings`),
//! split lane L44a.
//!
//! What the Import sheet asked for this album, to be changed afterwards: its
//! shoot type and what that type does (the policy card), the workflow, what
//! identification reads and the blur strictness, then the finer points of
//! reading and of the bursts. Saving writes what changed and nothing else: one
//! `update_job_settings`, a `set_feature` for each changed detector or reader,
//! a `regroup` and a `rescore` where the change needs one, stopping at the first
//! failure and saying exactly what did and did not save.
//!
//! Every sentence and every decision comes from the conrod-view modules:
//! `wizard` for the shoot-type list (the presets the backend still offers),
//! `preset_policy` for the summary, the row rules and the notes, `import_sheet`
//! for the sentence about them, `vision` and `subjects` for the album's own
//! words, `identify` for the scope hints, `moments` for the confidence,
//! `settings` for the blur stops, `grouping_fields` for the stacking choices,
//! and `shoot_save` for the save's order and its failure sentence. This module
//! keeps the draft the sheet edits and turns it into the engine's commands.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;
use std::sync::Arc;

use serde_json::{json, Map, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use conrod_view::album::album_setting;
use conrod_view::grouping_fields::{
    grouping_of, grouping_patch, sensitivity_id, sensitivity_index, GroupingValues,
};
use conrod_view::i18n::t;
use conrod_view::identify::{identify_scope_of, IDENTIFY_SCOPE_OPTIONS};
use conrod_view::import_sheet::{newly_looked_for, policy_sentence};
use conrod_view::moments::threshold_of;
use conrod_view::preset_policy::{
    apply_overrides, default_summary, is_on, lanes_of, next_overrides, note_list, overrides_of,
    seed_overrides, Summary,
};
use conrod_view::settings::{
    chosen_strictness, strictness_hint, strictness_id, strictness_index, strictness_of,
    strictness_stops,
};
use conrod_view::shoot_save::{
    feature_label, run_save_steps, save_failure_message, SaveOutcome, SaveStep,
};
use conrod_view::subjects::{subject_words, SubjectWords};
use conrod_view::types::{Job, Settings};
use conrod_view::vision::{album_vision_choice, album_vision_hint, next_album_vision};
use conrod_view::wizard::{profile_defaults, shoot_type_options};
use conrod_view::workflow::{
    workflow_hint, workflow_includes_identify, workflow_mode_of, WORKFLOW_OPTIONS,
};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::screens::policy_card;
use crate::{App, Shell, ShootSettingsState};

/// The shoot type an album that has never chosen one is taken to be.
const DEFAULT_PROFILE: &str = "motorsport";
/// The burst gap of an album that has none of its own and no default either.
const DEFAULT_GAP: f64 = 1.5;
/// The command that measures the album's photos again.
const RESCORE: &str = "rescore";
/// The one that groups them into bursts again.
const REGROUP: &str = "regroup";
/// The settings whose change has the engine group the photos again by itself.
const GROUPS_ITSELF: [&str; 2] = ["burst_gap", "scan_profile"];

/// The settings the sheet opened with: what "changed" is measured against.
struct Initial {
    profile: String,
    /// The strictness the album's stars were measured with.
    strictness: &'static str,
    /// The album's own settings, as a save would write them.
    settings: Map<String, Value>,
    overrides: Map<String, Value>,
    /// What the album has been looked at for.
    summary: Summary,
    /// The album's copy of the photographer's defaults for this type.
    user_defaults: Map<String, Value>,
    identify_decision: Option<bool>,
}

/// The draft the sheet edits.
struct Draft {
    job_id: i64,
    album: String,
    initial: Initial,
    profile: String,
    overrides: Map<String, Value>,
    /// The album's own vision choice; `None` while it follows Settings.
    vision: Option<bool>,
    ocr: bool,
    read_action: bool,
    group_vehicles: bool,
    workflow: &'static str,
    scope: &'static str,
    moments: f64,
    /// The album's own strictness, or `None` while it follows the shoot type.
    blur: Option<&'static str>,
    /// The break between two photos, in seconds, that ends a burst.
    gap: f64,
    grouping: GroupingValues,
    /// What the policy card says, with the draft's switches applied.
    summary: Summary,
    /// The global Settings, for the vision hint an album follows.
    globals: Value,
    saving: bool,
    error: String,
}

impl Draft {
    /// The photographer's defaults the policy asks about: the album's own copy
    /// for the shoot type it has, and what Settings says for another one, which
    /// is what the engine gives the album with it.
    fn user(&self) -> Value {
        Value::Object(if self.profile == self.initial.profile {
            self.initial.user_defaults.clone()
        } else {
            profile_defaults(self.globals.get("user_profile"), &self.profile)
        })
    }

    /// The summary with the draft's switches applied, the way the engine
    /// resolves them.
    fn recompute(&mut self) {
        let base = default_summary(Some(&self.profile));
        self.summary = apply_overrides(
            &base,
            Some(&Value::Object(self.overrides.clone())),
            Some(&self.user()),
        );
    }

    /// Whether Settings has the vision model on; an album follows it until it
    /// chooses for itself.
    fn settings_vision(&self) -> bool {
        self.globals
            .get("use_vlm")
            .and_then(Value::as_bool)
            .unwrap_or(true)
    }

    /// The global Settings as the typed map `vision` asks about.
    fn globals_map(&self) -> Settings {
        serde_json::from_value(self.globals.clone()).unwrap_or_default()
    }

    /// The strictness the shoot type itself asks for.
    fn preset_blur(&self) -> &'static str {
        strictness_of(Some(self.summary.blur.as_str()))
    }

    /// The strictness a scan of this album uses.
    fn strictness(&self) -> &'static str {
        self.blur.unwrap_or(self.preset_blur())
    }

    /// Everything of the draft that is one of the album's own settings.
    fn settings(&self) -> Map<String, Value> {
        let mut out = grouping_patch(&self.grouping);
        for (key, value) in [
            ("scan_profile", json!(self.profile)),
            // Null follows the Settings switch again.
            ("use_vlm", json!(self.vision)),
            ("read_action", json!(self.read_action)),
            ("group_vehicles", json!(self.group_vehicles)),
            ("workflow_mode", json!(self.workflow)),
            ("identify_scope", json!(self.scope)),
            ("moments_threshold", json!(self.moments)),
            ("burst_gap", json!(self.gap)),
            ("identify_ocr", json!(self.ocr)),
            ("identify_decision", json!(identify_decision(self))),
        ] {
            out.insert(key.to_string(), value);
        }
        // Writing it makes it the album's own choice.
        if let Some(blur) = self.blur {
            out.insert("blur_strictness".to_string(), json!(blur));
        }
        out
    }

    /// The resolved lanes, for the shoot's own words (vehicles, people, …).
    fn subject_words(&self) -> &'static SubjectWords {
        let lanes = lanes_of(
            &self.summary,
            Some(&Value::Object(self.overrides.clone())),
            Some(&self.user()),
        );
        subject_words(Some(&lanes))
    }

    /// Whether anything is read in this album at all.
    fn identifies(&self) -> bool {
        workflow_includes_identify(Some(self.workflow))
    }

    /// What a save has to do, and nothing for a form that was only looked at:
    /// the settings that changed, then each changed detector or reader, the
    /// regroup, and a re-rate when the strictness is another one.
    fn plan(&self) -> Vec<PlanStep> {
        let before = &self.initial;
        // A setting sent is a setting changed: the engine groups again for some
        // and calls the album's readings out of date for others.
        let mut patch = self.settings();
        patch.retain(|key, value| before.settings.get(key) != Some(value));
        let regroup = patch.keys().any(|key| key.starts_with("grouping_"))
            && !GROUPS_ITSELF.iter().any(|key| patch.contains_key(*key));
        let mut steps = Vec::new();
        if !patch.is_empty() {
            steps.push(PlanStep {
                label: t("Shoot settings", None, None),
                action: "update_job_settings",
                args: json!({ "jobId": self.job_id, "patch": Value::Object(patch) }),
            });
        }

        // Each changed detector or reader goes through `set_feature`: it
        // re-rates subjects for a shoot that had none.
        let mut keys: BTreeSet<String> = self.overrides.keys().cloned().collect();
        keys.extend(before.overrides.keys().cloned());
        for key in keys {
            let wanted = self.overrides.get(&key).and_then(Value::as_bool);
            if wanted == before.overrides.get(&key).and_then(Value::as_bool) {
                continue;
            }
            steps.push(PlanStep {
                label: feature_label(Some(&key)),
                action: "set_feature",
                args: json!({
                    "jobId": self.job_id,
                    "feature": key,
                    "value": wanted.map(Value::Bool).unwrap_or(Value::Null),
                }),
            });
        }

        // A grouping choice only shows once the album is regrouped.
        if regroup {
            steps.push(PlanStep {
                label: t("Regroup bursts", None, None),
                action: REGROUP,
                args: json!({ "jobId": self.job_id }),
            });
        }
        // Stars are stored at the strictness they were measured with: a new one
        // only shows once the album is re-scored.
        if self.strictness() != before.strictness {
            steps.push(PlanStep {
                label: t("Re-rate sharpness", None, None),
                action: RESCORE,
                args: json!({ "jobId": self.job_id }),
            });
        }
        steps
    }

    /// What a save sets going, said beside the button before it is pressed.
    fn foot_note(&self) -> String {
        let plan = self.plan();
        let rates = plan.iter().any(|step| step.action == RESCORE);
        let groups = plan.iter().any(|step| {
            step.action == REGROUP
                || GROUPS_ITSELF
                    .iter()
                    .any(|key| step.args["patch"].get(key).is_some())
        });
        match (groups, rates) {
            (true, true) => t("Saving groups and rates the photos again.", None, None),
            (true, false) => t("Saving groups the photos again.", None, None),
            (false, true) => t("Saving rates the photos again.", None, None),
            (false, false) => String::new(),
        }
    }

    /// The scan looks for what the shoot type asked for then: anything it asks
    /// for now on top of that takes another one.
    fn needs_scan(&self) -> String {
        let fresh = newly_looked_for(&self.initial.summary, &self.summary);
        if fresh.is_empty() {
            return fresh;
        }
        t(
            "To find {what}, scan the album again afterwards.",
            Some(&[("what", fresh)]),
            None,
        )
    }
}

/// One command of the save, ready to run off the window's thread.
struct PlanStep {
    label: String,
    action: &'static str,
    args: Value,
}

thread_local! {
    /// The one Shoot settings sheet a window has, for a command pool reply that
    /// lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<ShootCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<ShootCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// What the sheet draws, and the engine when one is there to ask.
struct ShootCtl {
    app: slint::Weak<App>,
    draft: RefCell<Draft>,
    /// The album's reject line beside the library's, once the engine said.
    line: RefCell<Option<conrod_view::reject_line::Line>>,
    /// The last reason a change of line failed.
    line_error: RefCell<String>,
    exec: Option<Exec>,
    engine: Option<Arc<dyn EngineApi>>,
}

/// The sheet reads its album every time it is raised. `sample` is the demo
/// page, which raises it at once over the mock's first album.
pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, sample: bool) {
    let ctl = ShootCtl::new(app, engine, sample);
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    ShootCtl::wire(&ctl);
    ctl.sync();
    if sample {
        ctl.fetch_line(app);
        app.global::<Shell>().set_sheet("shoot-settings".into());
        app.global::<Shell>().set_sheet_shoot_settings(true);
    }
}

impl ShootCtl {
    fn new(app: &App, engine: Option<Arc<dyn EngineApi>>, read: bool) -> Rc<ShootCtl> {
        let boot = engine
            .as_ref()
            .filter(|_| read)
            .and_then(|engine| engine.call("bootstrap", json!({})).ok());
        let draft = draft_of(app, boot.as_ref());
        Rc::new(ShootCtl {
            app: app.as_weak(),
            draft: RefCell::new(draft),
            line: RefCell::new(None),
            line_error: RefCell::new(String::new()),
            exec: engine.as_ref().map(|engine| Exec::new(engine.clone())),
            engine,
        })
    }

    /// Push the draft into the window's globals: every string the sheet draws.
    fn sync(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let draft = self.draft.borrow();
        let state = app.global::<ShootSettingsState>();

        state.set_lede(
            t(
                "What Conrod does with “{album}”",
                Some(&[("album", draft.album.clone())]),
                None,
            )
            .into(),
        );

        // Only the presets the engine offers, in the engine's order; the chosen
        // one stays listed even when it was turned off since, so an album keeps
        // showing the type it was imported with.
        let options = shoot_type_options(Some(&draft.globals), Some(&draft.profile));
        let ids: Vec<SharedString> = options
            .iter()
            .map(|option| option.id.clone().into())
            .collect();
        let labels: Vec<SharedString> = options
            .iter()
            .map(|option| option.label.clone().into())
            .collect();
        let at = options
            .iter()
            .position(|option| option.id == draft.profile)
            .map(|index| index as i32);
        state.set_shoot_options(model(ids));
        state.set_shoot_labels(model(labels));
        state.set_shoot_current(at.unwrap_or(0));

        // What that type does, and the switches behind the sentence.
        let identifies = draft.identifies();
        state.set_policy_line(policy_sentence(Some(&draft.summary), identifies).into());
        state.set_policy_note(draft.needs_scan().into());
        state.set_policy_groups(model(policy_card::groups(&draft.summary)));
        state.set_policy_notes(note_list(&draft.summary).join(" · ").into());

        // Blur strictness, and where it comes from while the album has not
        // chosen one of its own.
        state.set_blur_labels(model(
            strictness_stops()
                .iter()
                .map(|stop| SharedString::from(t(stop.name, None, None)))
                .collect(),
        ));
        state.set_blur_current(strictness_index(Some(draft.strictness())));
        let mut reason = strictness_hint(Some(draft.strictness()));
        if draft.blur.is_none() {
            reason.push(' ');
            reason.push_str(&t("Set by the shoot type.", None, None));
        }
        state.set_blur_hint(reason.into());

        // What Conrod does with the album.
        state.set_workflow_labels(model(
            WORKFLOW_OPTIONS
                .iter()
                .map(|option| SharedString::from(t(option.label, None, None)))
                .collect(),
        ));
        state.set_workflow_current(
            WORKFLOW_OPTIONS
                .iter()
                .position(|option| option.id == draft.workflow)
                .unwrap_or(0) as i32,
        );
        state.set_workflow_hint(
            workflow_hint(Some(draft.workflow), is_on(&draft.summary, "vehicles")).into(),
        );
        state.set_identifies(identifies);

        // Identify scope.
        let scope_at = IDENTIFY_SCOPE_OPTIONS
            .iter()
            .position(|option| option.id == draft.scope)
            .unwrap_or(0);
        state.set_scope_labels(model(
            IDENTIFY_SCOPE_OPTIONS
                .iter()
                .map(|option| SharedString::from(t(option.label, None, None)))
                .collect(),
        ));
        state.set_scope_current(scope_at as i32);
        state.set_scope_hint(t(IDENTIFY_SCOPE_OPTIONS[scope_at].hint, None, None).into());

        // Moments, the identify steps, action and grouping.
        state.set_moments(draft.moments as f32);
        state.set_identify_ocr(draft.ocr);
        state.set_vision(draft.vision.unwrap_or_else(|| draft.settings_vision()));
        state.set_vision_hint(album_vision_hint(draft.vision, Some(&draft.globals_map())).into());
        let words = draft.subject_words();
        state.set_read_action(draft.read_action);
        state.set_action_hint(words.fields.action.into());
        state.set_group_vehicles(draft.group_vehicles);
        state.set_group_label(words.fields.group.into());
        state.set_group_hint(words.fields.link.into());

        // The bursts.
        state.set_burst_gap(draft.gap as f32);
        state.set_grouping_stacks(draft.grouping.stacks);
        state.set_grouping_sensitivity(sensitivity_index(Some(draft.grouping.sensitivity)));
        state.set_grouping_pause(draft.grouping.pause as f32);
        state.set_grouping_keep_pans(draft.grouping.keep_pans);
        state.set_grouping_merge(draft.grouping.merge);
        state.set_grouping_focus_anchor(draft.grouping.focus_anchor);

        // The footer.
        state.set_foot_note(draft.foot_note().into());
        state.set_saving(draft.saving);
        let label = if draft.saving {
            t("Saving…", None, None)
        } else {
            t("Save", None, None)
        };
        state.set_save_label(label.into());
        state.set_save_error(draft.error.clone().into());
        drop(draft);
        self.sync_line(&state);
    }

    /// The reject line row: there while the album is not on the line Settings
    /// has, or can go back to the one it had.
    fn sync_line(&self, state: &ShootSettingsState) {
        let line = *self.line.borrow();
        state.set_line_visible(line.is_some_and(|line| line.differs || line.previous.is_some()));
        state.set_line_error(self.line_error.borrow().clone().into());
        let Some(line) = line else {
            return;
        };
        let (hint, label) = conrod_view::reject_line::settings_row(&line);
        state.set_line_hint(hint.into());
        state.set_line_label(label.unwrap_or_default().into());
        state.set_line_back(
            line.previous
                .map(conrod_view::reject_line::back_label)
                .unwrap_or_default()
                .into(),
        );
    }

    /// Ask the engine for the album's line, now and after it moves.
    fn fetch_line(&self, app: &App) {
        let Some(exec) = &self.exec else {
            return;
        };
        let album = self.draft.borrow().job_id;
        if album < 0 {
            return;
        }
        crate::screens::reject_line::fetch(app, exec, album, |app, album, line| {
            let Some(ctl) = installed() else {
                return;
            };
            if ctl.draft.borrow().job_id != album {
                return;
            }
            *ctl.line.borrow_mut() = line;
            ctl.sync_line(&app.global::<ShootSettingsState>());
        });
    }

    /// Move the album onto the library's line (or back off it).
    fn change_line(&self, app: &App, restore: bool) {
        let Some(exec) = &self.exec else {
            return;
        };
        let album = self.draft.borrow().job_id;
        self.line_error.borrow_mut().clear();
        crate::screens::reject_line::change(app, exec, album, restore, |app, album, progress| {
            use crate::screens::reject_line::Progress;
            let Some(ctl) = installed() else {
                return;
            };
            let state = app.global::<ShootSettingsState>();
            match progress {
                Progress::Busy(busy) => state.set_line_busy(busy),
                Progress::Failed(reason) => {
                    *ctl.line_error.borrow_mut() = reason;
                    ctl.sync_line(&state);
                }
                Progress::Changed => {
                    ctl.fetch_line(app);
                    crate::screens::review::album_line_changed(app, album);
                }
            }
        });
    }

    /// Wire the sheet's callbacks. Every one edits the draft and re-syncs.
    fn wire(ctl: &Rc<ShootCtl>) {
        let app = ctl.app.upgrade().expect("the window is open");
        let state = app.global::<ShootSettingsState>();

        {
            let ctl = ctl.clone();
            state.on_shoot_picked(move |index| {
                let Some(app) = ctl.app.upgrade() else {
                    return;
                };
                let Some(id) = app
                    .global::<ShootSettingsState>()
                    .get_shoot_options()
                    .row_data(index.max(0) as usize)
                else {
                    return;
                };
                let mut draft = ctl.draft.borrow_mut();
                if draft.profile != id.as_str() {
                    // A new shoot type starts from the type's own policy.
                    draft.profile = id.to_string();
                    draft.overrides = Map::new();
                    draft.recompute();
                }
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_policy_toggled(move |key, on| {
                let mut draft = ctl.draft.borrow_mut();
                let Some(row) = draft.summary.row(key.as_str()).cloned() else {
                    return;
                };
                draft.overrides =
                    next_overrides(Some(&Value::Object(draft.overrides.clone())), &row, on);
                draft.recompute();
                drop(draft);
                ctl.sync();
            });
        }
        {
            state.on_policy_folded(move |title| {
                policy_card::fold(&title);
                if let Some(ctl) = installed() {
                    ctl.sync();
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_blur_picked(move |index| {
                ctl.draft.borrow_mut().blur = Some(strictness_id(index as i64));
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_workflow_picked(move |index| {
                ctl.draft.borrow_mut().workflow = WORKFLOW_OPTIONS[index.clamp(0, 2) as usize].id;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_scope_picked(move |index| {
                ctl.draft.borrow_mut().scope =
                    IDENTIFY_SCOPE_OPTIONS[index.clamp(0, 1) as usize].id;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_moments_changed(move |confidence| {
                // The slider's `float` is single precision; the album's setting
                // keeps the two-to-three decimals a confidence has.
                ctl.draft.borrow_mut().moments = (f64::from(confidence) * 1000.0).round() / 1000.0;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_ocr_toggled(move |on| {
                ctl.draft.borrow_mut().ocr = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_vision_toggled(move |on| {
                let mut draft = ctl.draft.borrow_mut();
                let global = draft.settings_vision();
                draft.vision = next_album_vision(on, global);
                drop(draft);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_action_toggled(move |on| {
                ctl.draft.borrow_mut().read_action = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_vehicles_toggled(move |on| {
                ctl.draft.borrow_mut().group_vehicles = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_burst_gap_changed(move |seconds| {
                // The field's `float` is single precision; the gap is kept to
                // the tenth of a second the field steps by.
                ctl.draft.borrow_mut().gap =
                    (f64::from(seconds).clamp(0.1, 60.0) * 10.0).round() / 10.0;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_stacks_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.stacks = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_sensitivity_picked(move |index| {
                ctl.draft.borrow_mut().grouping.sensitivity = sensitivity_id(index as i64);
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_pause_changed(move |seconds| {
                // The field's `float` is single precision; a pause is kept to
                // the tenth of a second the field steps by.
                ctl.draft.borrow_mut().grouping.pause =
                    (f64::from(seconds).clamp(0.0, 10.0) * 100.0).round() / 100.0;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_keep_pans_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.keep_pans = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_merge_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.merge = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_grouping_focus_anchor_toggled(move |on| {
                ctl.draft.borrow_mut().grouping.focus_anchor = on;
                ctl.sync();
            });
        }
        {
            let ctl = ctl.clone();
            state.on_save(move || ShootCtl::save(&ctl));
        }
        {
            let weak = ctl.app.clone();
            state.on_cancelled(move || {
                if let Some(app) = weak.upgrade() {
                    app.global::<Shell>().set_sheet_shoot_settings(false);
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_line_use(move || {
                if let Some(app) = ctl.app.upgrade() {
                    ctl.change_line(&app, false);
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_line_undo(move || {
                if let Some(app) = ctl.app.upgrade() {
                    ctl.change_line(&app, true);
                }
            });
        }
        {
            let weak = ctl.app.clone();
            state.on_opened(move || {
                if let Some(app) = weak.upgrade() {
                    if let Some(ctl) = installed() {
                        ctl.reload(&app);
                    }
                }
            });
        }
        {
            let weak = ctl.app.clone();
            state.on_stepped(move |dir| {
                let Some(app) = weak.upgrade() else {
                    return;
                };
                let text: SharedString = if dir < 0 {
                    slint::platform::Key::Backtab.into()
                } else {
                    slint::platform::Key::Tab.into()
                };
                app.window()
                    .dispatch_event(slint::platform::WindowEvent::KeyPressed {
                        text: text.clone(),
                    });
                app.window()
                    .dispatch_event(slint::platform::WindowEvent::KeyReleased { text });
            });
        }
    }

    /// The sheet was raised again: read the album afresh, so a change made
    /// elsewhere shows without a restart. The reply lands on the loop, where
    /// the one controller for this window is reachable again.
    fn reload(&self, app: &App) {
        let Some(exec) = &self.exec else {
            return;
        };
        // The last visit may have been another album's: its form stays out of
        // sight until this one's is here.
        app.global::<ShootSettingsState>().set_reading(true);
        exec.call(app, "bootstrap", json!({}), |app, reply| {
            let Some(ctl) = installed() else {
                return;
            };
            match reply {
                Ok(boot) => ctl.show(app, &boot),
                Err(error) => {
                    app.global::<Shell>().set_sheet_shoot_settings(false);
                    app.global::<Shell>().set_sheet("".into());
                    crate::toast(app, &error.to_string(), true);
                }
            }
        });
    }

    /// The album as it is saved; nothing of the last visit is carried over.
    fn show(&self, app: &App, boot: &Value) {
        *self.draft.borrow_mut() = draft_of(app, Some(boot));
        *self.line.borrow_mut() = None;
        self.sync();
        app.global::<ShootSettingsState>().set_reading(false);
        self.fetch_line(app);
    }

    fn plan(&self) -> Vec<PlanStep> {
        self.draft.borrow().plan()
    }

    /// Save: run the plan off the window's thread, then show
    /// the outcome there. The sheet stays open with every edit intact when a
    /// step fails.
    fn save(ctl: &Rc<ShootCtl>) {
        if ctl.draft.borrow().saving {
            return;
        }
        let plan = ctl.plan();
        let engine = ctl.engine.clone().filter(|_| !plan.is_empty());
        let Some(engine) = engine else {
            ctl.finish_ok(false);
            return;
        };
        {
            let mut draft = ctl.draft.borrow_mut();
            draft.saving = true;
            draft.error.clear();
            if let (Some(first), Some(app)) = (plan.first(), ctl.app.upgrade()) {
                app.global::<ShootSettingsState>()
                    .set_last_command(first.action.into());
            }
        }
        ctl.sync();
        let again = plan.iter().any(|step| step.action == RESCORE);
        let weak = ctl.app.clone();
        std::thread::spawn(move || {
            let outcome = run_plan(&engine, plan);
            let _ = weak.upgrade_in_event_loop(move |_app| {
                if let Some(ctl) = installed() {
                    ctl.finish(outcome, again);
                }
            });
        });
    }

    /// Run the plan here and now: the tests' hands, with no thread and no loop.
    #[cfg(test)]
    fn save_now(&self) {
        if self.draft.borrow().saving {
            return;
        }
        let plan = self.plan();
        let again = plan.iter().any(|step| step.action == RESCORE);
        {
            let mut draft = self.draft.borrow_mut();
            draft.saving = true;
            draft.error.clear();
        }
        match self.engine.clone() {
            Some(engine) => self.finish(run_plan(&engine, plan), again),
            None => self.finish_ok(false),
        }
    }

    /// The save finished with nothing to say: close the sheet. `again` is an
    /// album whose photos are measured again from now, which has a page.
    fn finish_ok(&self, again: bool) {
        let album = {
            let mut draft = self.draft.borrow_mut();
            draft.saving = false;
            draft.error.clear();
            draft.job_id
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.global::<ShootSettingsState>()
            .set_last_command("saved".into());
        app.global::<Shell>().set_sheet_shoot_settings(false);
        app.global::<Shell>().set_sheet("".into());
        self.sync();
        if again {
            crate::job_board::rescan_started(&app, album);
        }
    }

    /// The save ended: close on success, or stay open and say what happened.
    fn finish(&self, outcome: SaveOutcome, again: bool) {
        let message = save_failure_message(Some(&outcome));
        if message.is_empty() {
            self.finish_ok(again);
            return;
        }
        let mut draft = self.draft.borrow_mut();
        draft.saving = false;
        draft.error = message;
        drop(draft);
        self.sync();
    }
}

/// The draft for an album, from a `bootstrap` reply: its own settings over the
/// global ones, exactly as React's `albumSettings`.
fn draft_of(app: &App, boot: Option<&Value>) -> Draft {
    let globals = boot
        .and_then(|boot| boot.get("settings"))
        .cloned()
        .unwrap_or_else(|| json!({}));
    let jobs = boot
        .and_then(|boot| boot.get("jobs"))
        .and_then(|jobs| serde_json::from_value::<Vec<Job>>(jobs.clone()).ok())
        .unwrap_or_default();
    // The album the shell has open, else the first one: React opened the
    // sheet over Review's current album.
    let wanted = app.global::<Shell>().get_job();
    let job = jobs
        .iter()
        .find(|job| job.id == i64::from(wanted))
        .or_else(|| jobs.first());
    let job_id = job.map(|job| job.id).unwrap_or(-1);
    let album = job.map(|job| job.label.clone()).unwrap_or_default();

    let setting = |key: &str| album_setting(job, key, Some(&globals));
    let profile = job
        .and_then(|job| job.scan_profile.clone())
        .or_else(|| {
            globals
                .get("scan_profile")
                .and_then(Value::as_str)
                .map(str::to_string)
        })
        .unwrap_or_else(|| DEFAULT_PROFILE.to_string());
    let identify_decision = setting("identify_decision").and_then(|value| value.as_bool());
    let raw_overrides = setting("overrides");
    let overrides = seed_overrides(&profile, raw_overrides.as_ref(), identify_decision);
    let user_defaults = overrides_of(setting("user_defaults").as_ref());
    let blur = chosen_strictness(
        setting("blur_strictness").as_ref().and_then(Value::as_str),
        setting("blur_explicit").and_then(|value| value.as_bool()),
    );
    let workflow = setting("workflow_mode");
    let scope = setting("identify_scope");
    let mut draft = Draft {
        job_id,
        album,
        initial: Initial {
            profile: profile.clone(),
            strictness: "",
            settings: Map::new(),
            overrides: overrides.clone(),
            summary: Summary::default(),
            user_defaults,
            identify_decision,
        },
        profile,
        overrides,
        vision: album_vision_choice(job),
        ocr: setting("identify_ocr")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        read_action: setting("read_action")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        group_vehicles: setting("group_vehicles")
            .and_then(|v| v.as_bool())
            .unwrap_or(true),
        workflow: workflow_mode_of(workflow.as_ref().and_then(Value::as_str)),
        scope: identify_scope_of(scope.as_ref().and_then(Value::as_str)),
        moments: threshold_of(setting("moments_threshold").and_then(|v| v.as_f64())),
        blur,
        gap: job
            .and_then(|job| job.burst_gap)
            .or_else(|| setting("burst_gap").and_then(|value| value.as_f64()))
            .filter(|gap| *gap > 0.0)
            .unwrap_or(DEFAULT_GAP),
        grouping: grouping_of(Some(&merged_settings(job, &globals))),
        summary: Summary::default(),
        globals,
        saving: false,
        error: String::new(),
    };
    draft.recompute();
    draft.initial.strictness = draft.strictness();
    draft.initial.settings = draft.settings();
    draft.initial.summary = draft.summary.clone();
    draft
}

/// The steps as the engine sees them: `shoot_save` runs them in order and
/// stops at the first failure, so the sentence names what did save.
fn run_plan(engine: &Arc<dyn EngineApi>, plan: Vec<PlanStep>) -> SaveOutcome {
    let labels: Vec<String> = plan.iter().map(|step| step.label.clone()).collect();
    let steps: Vec<SaveStep<'_>> = plan
        .into_iter()
        .enumerate()
        .map(|(at, step)| {
            let engine = engine.clone();
            SaveStep::new(&labels[at], move || {
                engine
                    .call(step.action, step.args)
                    .map(|_| ())
                    .map_err(|error| error.to_string())
            })
        })
        .collect();
    run_save_steps(steps)
}

/// Whether the album's decision step is on: the moment judge's own switch when
/// the shoot has a vocabulary, else what was stored.
fn identify_decision(draft: &Draft) -> bool {
    if !draft.summary.moments.vocabulary.is_empty() {
        return is_on(&draft.summary, "moments_detect");
    }
    draft
        .overrides
        .get("moments_detect")
        .and_then(Value::as_bool)
        .or(draft.initial.identify_decision)
        .unwrap_or(true)
}

/// A global Settings map with the album's own stored settings over it: what an
/// album-scoped setting reads as.
fn merged_settings(job: Option<&Job>, globals: &Value) -> Value {
    let mut merged = match globals {
        Value::Object(map) => map.clone(),
        _ => Map::new(),
    };
    if let Some(Value::Object(own)) = job
        .and_then(|job| job.settings_json.as_deref())
        .and_then(|text| serde_json::from_str::<Value>(text).ok())
    {
        for (key, value) in own {
            merged.insert(key, value);
        }
    }
    Value::Object(merged)
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{PolicyGroupView, PolicyRowView};

    /// The mock engine, as the demo and the tests see it.
    fn mock() -> Arc<dyn EngineApi> {
        crate::bridge::mock::Mock::new(None, "shoot-settings")
    }

    fn page(sample: bool) -> App {
        let app = crate::testing::window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 2200.0));
        install(&app, Some(mock()), sample);
        settle(&app);
        if sample {
            answer(&app);
        }
        app
    }

    /// The album a raised sheet asked for: no loop brings the reply here.
    fn answer(app: &App) {
        slint::platform::update_timers_and_animations();
        let ctl = installed().expect("the sheet is installed");
        let boot = ctl
            .engine
            .clone()
            .unwrap()
            .call("bootstrap", json!({}))
            .unwrap();
        ctl.show(app, &boot);
        settle(app);
    }

    fn settle(app: &App) {
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerMoved {
                position: slint::LogicalPosition::new(0.0, 0.0),
            });
    }

    fn at(app: &App, label: &str) -> Option<(slint::LogicalPosition, slint::LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    fn click(app: &App, x: f32, y: f32) {
        let position = slint::LogicalPosition::new(x, y);
        for event in [
            slint::platform::WindowEvent::PointerMoved { position },
            slint::platform::WindowEvent::PointerPressed {
                position,
                button: slint::platform::PointerEventButton::Left,
            },
            slint::platform::WindowEvent::PointerReleased {
                position,
                button: slint::platform::PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    fn click_label(app: &App, label: &str) {
        let (at, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(app);
    }

    /// The policy group with this heading, as the sheet has it now.
    fn group(app: &App, title: &str) -> PolicyGroupView {
        let state = app.global::<ShootSettingsState>();
        let groups = state.get_policy_groups();
        (0..groups.row_count())
            .filter_map(|index| groups.row_data(index))
            .find(|group| group.title.as_str() == title)
            .unwrap_or_else(|| panic!("no policy group named {title}"))
    }

    fn row(group: &PolicyGroupView, key: &str) -> PolicyRowView {
        let rows: Vec<PolicyRowView> = group
            .left
            .iter()
            .chain(group.right.iter())
            .chain(group.blocked.iter())
            .collect();
        rows.into_iter()
            .find(|row| row.key.as_str() == key)
            .unwrap_or_else(|| panic!("no policy row named {key}"))
    }

    fn shoot_at(app: &App, id: &str) -> i32 {
        let state = app.global::<ShootSettingsState>();
        let options = state.get_shoot_options();
        (0..options.row_count())
            .find(|index| options.row_data(*index).as_deref() == Some(id))
            .unwrap_or_else(|| panic!("{id} is not offered")) as i32
    }

    /// The sheet with both of its folds open.
    fn unfolded() -> App {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        state.set_reading_open(true);
        state.set_bursts_open(true);
        settle(&app);
        app
    }

    /// What a box on the sheet shows, whatever its state says.
    fn ticked(app: &App, label: &str) -> Option<bool> {
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label)
            .next()
            .unwrap_or_else(|| panic!("no control named {label}"))
            .accessible_checked()
    }

    #[test]
    fn every_control_on_the_sheet_is_named() {
        let app = unfolded();
        for label in [
            "Shoot type",
            "Workflow",
            "Blur strictness",
            "Identify",
            "Reading and moments",
            "Read plates, numbers and text (OCR)",
            "Read each subject with the vision model",
            "Read action and atmosphere",
            "Group vehicles by visual likeness",
            "Moment confidence",
            "Bursts",
            "Group photos into bursts",
            "Burst gap",
            "Sensitivity",
            "Pause",
            "Keep pans together",
            "Join look-alike bursts",
            "Anchor on the focus area",
            "Cancel",
            "Close",
            "Save",
        ] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
    }

    #[test]
    fn the_sheet_opens_on_the_album_s_shoot_type_and_what_it_will_do() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        assert_eq!(
            state.get_lede(),
            "What Conrod does with “Challenge Bathurst”"
        );
        // The three headings are the page's, in its order.
        let groups = state.get_policy_groups();
        let titles: Vec<String> = (0..groups.row_count())
            .filter_map(|index| groups.row_data(index))
            .map(|group| group.title.to_string())
            .collect();
        assert_eq!(titles, ["Look for", "Read", "Moments"]);
        // Race numbers are on for a motorsport shoot, and the notes are the
        // shoot's own.
        assert!(row(&group(&app, "Read"), "numbers").ticked);
        assert!(state
            .get_policy_notes()
            .contains("Panning blur is forgiven"));
        // The moments vocabulary is the track's, not a wedding's.
        let moments = group(&app, "Moments").moments.to_string();
        assert!(moments.contains("Tyre smoke"), "{moments}");
        // The album's own controls, untouched.
        assert_eq!(state.get_blur_current(), 0, "motorsport is critical");
        assert_eq!(state.get_scope_current(), 0);
        assert!((state.get_moments() - 0.85).abs() < 0.001);
        assert!(state.get_identify_ocr());
        assert!(state.get_group_vehicles());
        // The stacking body is React's usual five choices.
        assert!(state.get_grouping_stacks());
        assert_eq!(state.get_grouping_sensitivity(), 2);
        assert!((state.get_grouping_pause() - 0.8).abs() < 0.001);
        assert!(state.get_grouping_keep_pans());
        assert!(state.get_grouping_merge());
        assert!(state.get_grouping_focus_anchor());
    }

    #[test]
    fn a_new_shoot_type_rewrites_what_conrod_will_do_and_the_shoot_s_words() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        let meet = shoot_at(&app, "motorsport-meet");
        state.invoke_shoot_picked(meet);
        // A meet reads plates and vehicle data, never race numbers.
        assert!(!row(&group(&app, "Read"), "numbers").ticked);
        assert!(state.get_action_hint().contains("tyre smoke"));
        assert_eq!(state.get_group_label(), "Group vehicles by visual likeness");
        // The strictness is the new type's own.
        assert_eq!(state.get_blur_current(), 2);
        assert!(state.get_blur_hint().ends_with("Set by the shoot type."));
    }

    #[test]
    fn what_no_scan_has_looked_for_yet_takes_another_one() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        assert_eq!(state.get_policy_note(), "");
        state.invoke_policy_toggled("animals".into(), true);
        assert_eq!(
            state.get_policy_note(),
            "To find animals, scan the album again afterwards."
        );
        // Looking for less needs none.
        state.invoke_policy_toggled("animals".into(), false);
        state.invoke_policy_toggled("vehicles".into(), false);
        assert_eq!(state.get_policy_note(), "");
    }

    #[test]
    fn a_shoot_that_is_only_culled_has_nothing_to_say_about_reading() {
        let app = unfolded();
        let state = app.global::<ShootSettingsState>();
        assert!(state.get_policy_line().contains("Reads "));
        state.invoke_workflow_picked(1);
        assert!(!state.get_identifies());
        assert!(!state.get_policy_line().contains("Reads "));
        assert!(at(&app, "Identify").is_none());
        assert!(at(&app, "Reading and moments").is_none());
        assert!(at(&app, "Bursts").is_some());
    }

    #[test]
    fn a_control_shows_the_album_again_after_an_edit_nobody_saved() {
        let app = unfolded();
        let state = app.global::<ShootSettingsState>();
        let boxes = [
            "Read plates, numbers and text (OCR)",
            "Read action and atmosphere",
            "Keep pans together",
        ];
        for label in boxes {
            assert_eq!(ticked(&app, label), Some(true), "{label}");
            click_label(&app, label);
            assert_eq!(ticked(&app, label), Some(false), "{label}");
        }
        assert!(!state.get_identify_ocr());
        answer(&app);
        for label in boxes {
            assert_eq!(ticked(&app, label), Some(true), "{label} kept the click");
        }
    }

    #[test]
    fn a_blocked_reader_waits_for_its_detector_and_folds_away() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        state.invoke_policy_toggled("vehicles".into(), false);
        // Every reader that needs the vehicle detector is blocked with its
        // reason, and the fold names how many wait there.
        let read = group(&app, "Read");
        assert_eq!(read.blocked.row_count(), 4);
        assert_eq!(read.more, "More (4)");
        assert_eq!(row(&read, "numbers").note, "needs Cars & bikes");
        assert!(!row(&read, "numbers").ticked);
        assert!(row(&read, "numbers").blocked);
        // The fold is closed until it is asked for.
        assert!(!read.open);
        state.invoke_policy_folded("Read".into());
        assert!(group(&app, "Read").open);
        // Switching the detector back restores the vehicle readers.
        state.invoke_policy_toggled("vehicles".into(), true);
        let read = group(&app, "Read");
        assert_eq!(read.blocked.row_count(), 0);
        assert!(row(&read, "numbers").ticked);
        assert_eq!(
            row(&read, "numbers").tag,
            "",
            "back at the type's own policy"
        );
        // A row the album switched off says so.
        state.invoke_policy_toggled("numbers".into(), false);
        let read = group(&app, "Read");
        assert_eq!(row(&read, "numbers").tag, "off for this album");
        assert!(!row(&read, "numbers").ticked);
    }

    #[test]
    fn the_strictness_is_the_shoot_type_s_until_the_album_chooses() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        assert_eq!(state.get_blur_current(), 0);
        assert!(state.get_blur_hint().ends_with("Set by the shoot type."));
        state.invoke_blur_picked(2);
        assert_eq!(state.get_blur_current(), 2);
        assert_eq!(state.get_blur_hint(), strictness_hint(Some("moderate")));
    }

    #[test]
    fn picking_another_scope_prints_its_own_hint() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        assert_eq!(
            state.get_scope_hint(),
            "The keeper you picked, or the suggested keeper of each burst."
        );
        state.invoke_scope_picked(1);
        assert_eq!(
            state.get_scope_hint(),
            "Every subject, including photos you have not kept."
        );
    }

    #[test]
    fn the_vision_switch_says_where_the_album_s_choice_comes_from() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        assert!(state.get_vision());
        assert_eq!(
            state.get_vision_hint(),
            "Follows Settings: on, using glm-5.3-flash."
        );
        state.invoke_vision_toggled(false);
        assert_eq!(
            state.get_vision_hint(),
            "Off for this album. Conrod reads plates and numbers only."
        );
        // Back to Settings' own choice is no choice at all.
        state.invoke_vision_toggled(true);
        assert_eq!(
            state.get_vision_hint(),
            "Follows Settings: on, using glm-5.3-flash."
        );
    }

    #[test]
    fn the_stack_switch_turns_the_rest_of_the_body_quiet() {
        let app = unfolded();
        let state = app.global::<ShootSettingsState>();
        assert!(state.get_grouping_stacks());
        click_label(&app, "Group photos into bursts");
        assert!(!state.get_grouping_stacks());
        assert_eq!(ticked(&app, "Group photos into bursts"), Some(false));
        // The sensitivity picker and the pause field stand down with it.
        let quiet: Vec<Option<bool>> =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Sensitivity")
                .map(|element| element.accessible_enabled())
                .collect();
        assert!(
            quiet.iter().any(|enabled| *enabled == Some(false)),
            "{quiet:?}"
        );
    }

    #[test]
    fn the_stacking_choices_reach_the_draft() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        state.invoke_burst_gap_changed(2.34);
        assert!((state.get_burst_gap() - 2.3).abs() < 0.001, "to the tenth");
        state.invoke_grouping_sensitivity_picked(3);
        state.invoke_grouping_pause_changed(2.5);
        state.invoke_grouping_keep_pans_toggled(false);
        state.invoke_grouping_merge_toggled(false);
        state.invoke_grouping_focus_anchor_toggled(false);
        assert_eq!(state.get_grouping_sensitivity(), 3);
        assert!((state.get_grouping_pause() - 2.5).abs() < 0.001);
        assert!(!state.get_grouping_keep_pans());
        assert!(!state.get_grouping_merge());
        assert!(!state.get_grouping_focus_anchor());
    }

    #[test]
    fn the_primary_saves_the_album_in_react_s_order() {
        let app = page(true);
        let ctl = installed().expect("the sheet is installed");
        let engine = ctl.engine.clone().expect("the mock engine");
        {
            let state = app.global::<ShootSettingsState>();
            state.invoke_moments_changed(0.9);
            state.invoke_ocr_toggled(false);
            state.invoke_policy_toggled("numbers".into(), false);
            state.invoke_grouping_pause_changed(2.5);
            state.invoke_grouping_sensitivity_picked(1);
        }
        ctl.save_now();

        let state = app.global::<ShootSettingsState>();
        assert_eq!(state.get_last_command(), "saved");
        assert_eq!(state.get_save_error(), "");
        assert!(!app.global::<Shell>().get_sheet_shoot_settings());
        // The album's settings now hold what the sheet said.
        let jobs = engine
            .call("jobs", json!({}))
            .expect("the mock answers jobs");
        let job = jobs
            .as_array()
            .and_then(|jobs| jobs.iter().find(|job| job["id"] == json!(1)))
            .expect("album 1");
        let saved: Value = job["settings_json"]
            .as_str()
            .and_then(|text| serde_json::from_str(text).ok())
            .expect("the album's settings");
        assert_eq!(saved["moments_threshold"], json!(0.9));
        assert_eq!(saved["identify_ocr"], json!(false));
        assert_eq!(saved["grouping_pause"], json!(2.5));
        assert_eq!(saved["grouping_sensitivity"], json!("gentle"));
        // The one changed reader went through `set_feature`.
        assert_eq!(saved["overrides"], json!({ "numbers": false }));
    }

    #[test]
    fn the_workflow_is_chosen_here_and_saved_with_the_album() {
        let app = page(true);
        let ctl = installed().expect("the sheet is installed");
        let state = app.global::<ShootSettingsState>();
        let labels: Vec<String> = state
            .get_workflow_labels()
            .iter()
            .map(|label| label.to_string())
            .collect();
        assert_eq!(labels.len(), 3);
        assert!(at(&app, "Workflow").is_some(), "it has its own section");
        state.invoke_workflow_picked(1);
        assert_eq!(state.get_workflow_current(), 1);
        assert_ne!(state.get_workflow_hint(), "");
        assert_eq!(ctl.plan()[0].args["patch"]["workflow_mode"], "cull");
    }

    #[test]
    fn the_reject_line_row_appears_with_the_two_lines_and_can_go_back() {
        use conrod_view::reject_line::Line;
        let app = page(true);
        let ctl = installed().expect("the sheet is installed");
        let state = app.global::<ShootSettingsState>();
        assert!(
            !state.get_line_visible(),
            "hidden until the engine has answered"
        );
        *ctl.line.borrow_mut() = Some(Line {
            album: 2,
            global: 3,
            differs: true,
            previous: None,
        });
        ctl.sync();
        assert!(state.get_line_visible());
        assert_eq!(state.get_line_label(), "Use 3 stars");
        assert!(state.get_line_hint().contains("under 2 stars"));
        assert_eq!(state.get_line_back(), "", "nothing to go back to yet");

        *ctl.line.borrow_mut() = Some(Line {
            album: 3,
            global: 3,
            differs: false,
            previous: Some(2),
        });
        ctl.sync();
        assert_eq!(state.get_line_label(), "", "already on that line");
        assert_eq!(state.get_line_back(), "Go back to 2 stars");

        *ctl.line.borrow_mut() = Some(Line {
            album: 3,
            global: 3,
            differs: false,
            previous: None,
        });
        ctl.sync();
        assert!(!state.get_line_visible(), "nothing to do about it");
    }

    #[test]
    fn a_failed_step_keeps_the_sheet_open_and_names_what_saved() {
        let app = crate::testing::window();
        app.window()
            .set_size(slint::LogicalSize::new(1440.0, 2200.0));
        let engine: Arc<dyn EngineApi> = Arc::new(Failing {
            inner: mock(),
            action: "regroup",
        });
        install(&app, Some(engine), true);
        settle(&app);
        let ctl = installed().expect("the sheet is installed");
        let state = app.global::<ShootSettingsState>();
        state.invoke_grouping_pause_changed(2.5);
        ctl.save_now();
        assert_eq!(
            state.get_save_error(),
            "Regroup bursts could not be saved: the library is open in another window. Already saved: Shoot settings."
        );
        assert!(!state.get_saving());
        assert!(
            app.global::<Shell>().get_sheet_shoot_settings(),
            "still open"
        );
    }

    #[test]
    fn a_window_s_sheet_reads_its_album_when_it_is_raised() {
        let app = page(false);
        let state = app.global::<ShootSettingsState>();
        assert!(!app.global::<Shell>().get_sheet_shoot_settings());
        app.global::<Shell>().set_job(1);
        app.global::<Shell>().set_sheet_shoot_settings(true);
        settle(&app);
        slint::platform::update_timers_and_animations();
        assert!(state.get_reading(), "the form waits for its album");
        assert!(at(&app, "Save").is_some());
        answer(&app);
        assert!(!state.get_reading());
        assert_eq!(
            state.get_lede(),
            "What Conrod does with “Challenge Bathurst”"
        );
        assert!(state.get_workflow_labels().row_count() == 3);
    }

    #[test]
    fn a_form_that_was_only_looked_at_writes_nothing() {
        let app = page(true);
        let ctl = installed().expect("the sheet is installed");
        assert!(ctl.plan().is_empty());
        // There and back is no change either.
        let state = app.global::<ShootSettingsState>();
        state.invoke_ocr_toggled(false);
        state.invoke_ocr_toggled(true);
        assert!(ctl.plan().is_empty());
        ctl.save_now();
        assert!(!app.global::<Shell>().get_sheet_shoot_settings());
    }

    #[test]
    fn a_save_does_what_the_changes_need_and_no_more() {
        let app = page(true);
        let ctl = installed().expect("the sheet is installed");
        let state = app.global::<ShootSettingsState>();
        let actions =
            || -> Vec<&'static str> { ctl.plan().iter().map(|step| step.action).collect() };
        assert_eq!(state.get_foot_note(), "");
        state.invoke_moments_changed(0.9);
        assert_eq!(actions(), ["update_job_settings"]);
        assert_eq!(
            ctl.plan()[0].args["patch"],
            json!({ "moments_threshold": 0.9 })
        );
        assert_eq!(state.get_foot_note(), "");
        state.invoke_grouping_merge_toggled(false);
        assert_eq!(actions(), ["update_job_settings", "regroup"]);
        assert_eq!(state.get_foot_note(), "Saving groups the photos again.");
        // The level the shoot type has anyway changes no star.
        state.invoke_blur_picked(0);
        assert_eq!(actions(), ["update_job_settings", "regroup"]);
        state.invoke_blur_picked(2);
        assert_eq!(actions(), ["update_job_settings", "regroup", "rescore"]);
        assert_eq!(
            state.get_foot_note(),
            "Saving groups and rates the photos again."
        );
        // The engine groups again by itself for a new gap.
        state.invoke_burst_gap_changed(3.0);
        assert_eq!(actions(), ["update_job_settings", "rescore"]);
        assert_eq!(ctl.plan()[0].args["patch"]["burst_gap"], 3.0);
        assert_eq!(
            state.get_foot_note(),
            "Saving groups and rates the photos again."
        );
    }

    #[test]
    fn another_shoot_type_measures_the_stars_at_its_own_strictness() {
        let app = page(true);
        let ctl = installed().expect("the sheet is installed");
        let state = app.global::<ShootSettingsState>();
        state.invoke_shoot_picked(shoot_at(&app, "motorsport-meet"));
        let plan = ctl.plan();
        assert_eq!(plan[0].args["patch"]["scan_profile"], "motorsport-meet");
        assert!(plan[0].args["patch"].get("blur_strictness").is_none());
        assert_eq!(plan.last().unwrap().action, "rescore");
    }

    #[test]
    fn cancel_closes_the_sheet_without_writing_anything() {
        let app = page(true);
        assert!(app.global::<Shell>().get_sheet_shoot_settings());
        click_label(&app, "Cancel");
        assert!(!app.global::<Shell>().get_sheet_shoot_settings());
    }

    #[test]
    fn the_sheet_survives_with_no_engine_at_all() {
        let app = crate::testing::window();
        install(&app, None, true);
        settle(&app);
        let state = app.global::<ShootSettingsState>();
        assert!(state.get_shoot_options().row_count() > 0);
        assert!((state.get_moments() - 0.85).abs() < 0.001);
        assert!(state.get_grouping_stacks());
        let ctl = installed().expect("the sheet is installed");
        ctl.save_now();
        assert!(!app.global::<Shell>().get_sheet_shoot_settings());
    }

    /// The mock, with one action always failing as an engine would.
    struct Failing {
        inner: Arc<dyn EngineApi>,
        action: &'static str,
    }

    impl EngineApi for Failing {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            if action == self.action {
                anyhow::bail!("the library is open in another window");
            }
            self.inner.call(action, args)
        }

        fn thumb_path(&self, image: i64) -> Option<std::path::PathBuf> {
            self.inner.thumb_path(image)
        }

        fn preview_path(&self, image: i64) -> Option<std::path::PathBuf> {
            self.inner.preview_path(image)
        }

        fn crop_path(&self, detection: i64) -> Option<std::path::PathBuf> {
            self.inner.crop_path(detection)
        }

        fn cover_path(&self, job: i64, full: bool) -> Option<std::path::PathBuf> {
            self.inner.cover_path(job, full)
        }

        fn review(&self, job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            self.inner.review(job)
        }

        fn snapshots(&self) -> crate::bridge::Snapshots {
            self.inner.snapshots()
        }
    }
}
