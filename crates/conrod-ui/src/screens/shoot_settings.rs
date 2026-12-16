//! The Shoot settings sheet (`--page shoot-settings`, `--sheet shoot-settings`),
//! split lane L44a.
//!
//! Everything React's `ShootSettingsModal.tsx:158-282` shows: the album's shoot
//! type and what that type will do (the policy card), the blur strictness, what
//! identification reads, how sure a moment must be, the two identify steps,
//! action and grouping, and the stacking body. Saving is React's sequence from
//! `Review.tsx:1166-1191`: one `update_job_settings`, a `set_feature` for each
//! changed detector or reader, a `regroup`, and a `rescore` when the blur
//! strictness changed, stopping at the first failure and saying exactly what
//! did and did not save.
//!
//! Every sentence and every decision comes from the ported conrod-view modules:
//! `wizard` for the shoot-type list (the presets the backend still offers),
//! `preset_policy` for the summary, the row rules and the notes, `vision` and
//! `subjects` for the album's own words, `identify` for the scope hints,
//! `moments` for the confidence, `settings` for the blur stops,
//! `grouping_fields` for the stacking choices, and `shoot_save` for the save's
//! order and its failure sentence. This module keeps the draft the sheet edits
//! and turns it into the commands React sent.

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
use conrod_view::moments::threshold_of;
use conrod_view::preset_policy::{
    apply_overrides, default_summary, is_on, lanes_of, needs_label, next_overrides, note_list,
    overrides_of, seed_overrides, Row, Summary,
};
use conrod_view::settings::{strictness_id, strictness_index, strictness_of, strictness_stops};
use conrod_view::shoot_save::{
    feature_label, run_save_steps, save_failure_message, SaveOutcome, SaveStep,
};
use conrod_view::subjects::{subject_words, SubjectWords};
use conrod_view::types::{Job, Settings};
use conrod_view::vision::{album_vision_choice, album_vision_hint, next_album_vision};
use conrod_view::wizard::{shoot_type_hint, shoot_type_options};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::{App, PolicyGroupView, PolicyRowView, Shell, ShootSettingsState};

/// The shoot type an album that has never chosen one is taken to be.
const DEFAULT_PROFILE: &str = "motorsport";

/// The settings the sheet opened with: what "changed" is measured against.
struct Initial {
    profile: String,
    /// The album's own blur strictness, or `None` while it follows the type.
    blur: Option<&'static str>,
    overrides: Map<String, Value>,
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
    scope: &'static str,
    moments: f64,
    /// The album's own strictness, or `None` while it follows the shoot type.
    blur: Option<&'static str>,
    grouping: GroupingValues,
    /// What the policy card says, with the draft's switches applied.
    summary: Summary,
    /// The global Settings, for the vision hint an album follows.
    globals: Value,
    saving: bool,
    error: String,
}

impl Draft {
    /// The photographer's defaults the policy asks about: an album's own copy
    /// counts only while the shoot type is the one it opened with, exactly as
    /// React's `user={profile === initialProfile ? userDefaults : undefined}`.
    fn user(&self) -> Value {
        if self.profile == self.initial.profile {
            Value::Object(self.initial.user_defaults.clone())
        } else {
            json!({})
        }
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

    /// The resolved lanes, for the shoot's own words (vehicles, people, …).
    fn subject_words(&self) -> &'static SubjectWords {
        let lanes = lanes_of(
            &self.summary,
            Some(&Value::Object(self.overrides.clone())),
            Some(&self.user()),
        );
        subject_words(Some(&lanes))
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
    /// Which policy folds the photographer has opened, by the heading's words.
    static FOLDS: RefCell<BTreeSet<String>> = const { RefCell::new(BTreeSet::new()) };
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

pub fn install(app: &App, engine: Option<Arc<dyn EngineApi>>, sample: bool) {
    let ctl = ShootCtl::new(app, engine);
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    ShootCtl::wire(&ctl);
    ctl.sync();
    ctl.fetch_line(app);
    if sample {
        // The demo page is the sheet the React baseline holds: the mock's first
        // album, its own shoot type and nothing touched yet.
        app.global::<Shell>().set_sheet("shoot-settings".into());
        app.global::<Shell>().set_sheet_shoot_settings(true);
    }
}

impl ShootCtl {
    fn new(app: &App, engine: Option<Arc<dyn EngineApi>>) -> Rc<ShootCtl> {
        let boot = engine
            .as_ref()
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
                "Customize processing for “{album}”",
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
        state.set_shoot_hint(shoot_type_hint(&draft.profile).into());

        // The policy card.
        state.set_policy_title(
            t(
                "For {type}, Conrod will",
                Some(&[("type", t(&draft.summary.label, None, None).to_lowercase())]),
                None,
            )
            .into(),
        );
        state.set_policy_groups(model(policy_groups(&draft)));
        state.set_policy_notes(note_list(&draft.summary).join(" · ").into());

        // Blur strictness: the shoot type's own stop carries the suffix until
        // the album chooses one of its own.
        let stops = strictness_stops();
        let preset = draft.preset_blur();
        let following = draft.blur.is_none();
        state.set_blur_options(model(
            stops
                .iter()
                .map(|stop| SharedString::from(stop.id))
                .collect(),
        ));
        state.set_blur_labels(model(
            stops
                .iter()
                .map(|stop| {
                    let mut name = t(stop.name, None, None);
                    if following && stop.id == preset {
                        name.push_str(&t(" (shoot type default)", None, None));
                    }
                    SharedString::from(name)
                })
                .collect(),
        ));
        state.set_blur_current(strictness_index(Some(draft.blur.unwrap_or(preset))));

        // Identify scope.
        let scope_at = IDENTIFY_SCOPE_OPTIONS
            .iter()
            .position(|option| option.id == draft.scope)
            .unwrap_or(0);
        state.set_scope_options(model(
            IDENTIFY_SCOPE_OPTIONS
                .iter()
                .map(|option| SharedString::from(option.id))
                .collect(),
        ));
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

        // The stacking body.
        state.set_grouping_stacks(draft.grouping.stacks);
        state.set_grouping_sensitivity(sensitivity_index(Some(draft.grouping.sensitivity)));
        state.set_grouping_pause(draft.grouping.pause as f32);
        state.set_grouping_keep_pans(draft.grouping.keep_pans);
        state.set_grouping_merge(draft.grouping.merge);
        state.set_grouping_focus_anchor(draft.grouping.focus_anchor);

        // The footer.
        state.set_saving(draft.saving);
        let label = if draft.saving {
            t("Saving…", None, None)
        } else {
            t("Save Shoot Settings", None, None)
        };
        state.set_save_label(label.into());
        state.set_save_error(draft.error.clone().into());
        drop(draft);
        self.sync_line(&state);
    }

    /// The reject line row: shown once the engine has told both lines.
    fn sync_line(&self, state: &ShootSettingsState) {
        let line = *self.line.borrow();
        state.set_line_visible(line.is_some());
        state.set_line_error(self.line_error.borrow().clone().into());
        let Some(line) = line else {
            return;
        };
        let (label, hint, enabled) = conrod_view::reject_line::settings_row(&line);
        state.set_line_label(label.into());
        state.set_line_hint(hint.into());
        state.set_line_enabled(enabled);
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
                FOLDS.with(|folds| {
                    let mut folds = folds.borrow_mut();
                    if !folds.remove(title.as_str()) {
                        folds.insert(title.to_string());
                    }
                });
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
        exec.call(app, "bootstrap", json!({}), |app, reply| {
            let Ok(boot) = reply else {
                return;
            };
            let Some(ctl) = installed() else {
                return;
            };
            // A freshly opened sheet starts from the album's saved settings;
            // nothing of the previous visit is carried over.
            *ctl.draft.borrow_mut() = draft_of(app, Some(&boot));
            ctl.sync();
            ctl.fetch_line(app);
        });
    }

    /// The save React ran: the settings first, then each changed detector or
    /// reader, the regroup, and a re-rate when the strictness changed.
    fn plan(&self) -> Vec<PlanStep> {
        let draft = self.draft.borrow();
        let mut rest = Map::new();
        rest.insert("scan_profile".to_string(), json!(draft.profile));
        // `None` is React's `null`: follow the Settings switch again.
        rest.insert("use_vlm".to_string(), json!(draft.vision));
        rest.insert("read_action".to_string(), json!(draft.read_action));
        rest.insert("group_vehicles".to_string(), json!(draft.group_vehicles));
        rest.insert("identify_scope".to_string(), json!(draft.scope));
        rest.insert("moments_threshold".to_string(), json!(draft.moments));
        rest.insert("identify_ocr".to_string(), json!(draft.ocr));
        rest.insert(
            "identify_decision".to_string(),
            json!(identify_decision(&draft)),
        );
        // Present only when the photographer changed it: saving it makes it the
        // album's own choice.
        if let Some(blur) = draft.blur {
            if draft.initial.blur != Some(blur) {
                rest.insert("blur_strictness".to_string(), json!(blur));
            }
        }
        for (key, value) in grouping_patch(&draft.grouping) {
            rest.insert(key, value);
        }

        let mut steps = vec![PlanStep {
            label: t("Shoot settings", None, None),
            action: "update_job_settings",
            args: json!({ "jobId": draft.job_id, "patch": Value::Object(rest) }),
        }];

        // Each changed detector or reader goes through `set_feature`: it
        // re-rates, and finds faces for a shoot that had none.
        let mut keys: BTreeSet<String> = draft.overrides.keys().cloned().collect();
        keys.extend(draft.initial.overrides.keys().cloned());
        for key in keys {
            let wanted = draft.overrides.get(&key).and_then(Value::as_bool);
            let before = draft.initial.overrides.get(&key).and_then(Value::as_bool);
            if wanted == before {
                continue;
            }
            steps.push(PlanStep {
                label: feature_label(Some(&key)),
                action: "set_feature",
                args: json!({
                    "jobId": draft.job_id,
                    "feature": key,
                    "value": wanted.map(Value::Bool).unwrap_or(Value::Null),
                }),
            });
        }

        // A grouping choice only shows once the album is regrouped; a preset or
        // detection change is safe to regroup too.
        steps.push(PlanStep {
            label: t("Regroup stacks", None, None),
            action: "regroup",
            args: json!({ "jobId": draft.job_id }),
        });
        // Stars are stored at the strictness they were measured with: a new one
        // only shows once the album is re-scored.
        if draft.blur.is_some() && draft.blur != draft.initial.blur {
            steps.push(PlanStep {
                label: t("Re-rate sharpness", None, None),
                action: "rescore",
                args: json!({ "jobId": draft.job_id }),
            });
        }
        steps
    }

    /// `Save Shoot Settings`: run the plan off the window's thread, then show
    /// the outcome there. The sheet stays open with every edit intact when a
    /// step fails.
    fn save(ctl: &Rc<ShootCtl>) {
        if ctl.draft.borrow().saving {
            return;
        }
        let plan = ctl.plan();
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
        let Some(engine) = ctl.engine.clone() else {
            ctl.finish_ok();
            return;
        };
        let weak = ctl.app.clone();
        std::thread::spawn(move || {
            let outcome = run_plan(&engine, plan);
            let _ = weak.upgrade_in_event_loop(move |_app| {
                if let Some(ctl) = installed() {
                    ctl.finish(outcome);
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
        {
            let mut draft = self.draft.borrow_mut();
            draft.saving = true;
            draft.error.clear();
        }
        match self.engine.clone() {
            Some(engine) => self.finish(run_plan(&engine, plan)),
            None => self.finish_ok(),
        }
    }

    /// The save finished with nothing to say: close the sheet.
    fn finish_ok(&self) {
        {
            let mut draft = self.draft.borrow_mut();
            draft.saving = false;
            draft.error.clear();
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        app.global::<ShootSettingsState>()
            .set_last_command("saved".into());
        app.global::<Shell>().set_sheet_shoot_settings(false);
        app.global::<Shell>().set_sheet("".into());
        self.sync();
    }

    /// The save ended: close on success, or stay open and say what happened.
    fn finish(&self, outcome: SaveOutcome) {
        let message = save_failure_message(Some(&outcome));
        if message.is_empty() {
            self.finish_ok();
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
    // What the album's blur switch says: only an explicit choice counts.
    let blur = if setting("blur_explicit").and_then(|value| value.as_bool()) == Some(true) {
        setting("blur_strictness")
            .and_then(|value| value.as_str().map(|id| strictness_of(Some(id))))
    } else {
        None
    };
    let scope = setting("identify_scope");
    let mut draft = Draft {
        job_id,
        album,
        initial: Initial {
            profile: profile.clone(),
            blur,
            overrides: overrides.clone(),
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
        scope: identify_scope_of(scope.as_ref().and_then(Value::as_str)),
        moments: threshold_of(setting("moments_threshold").and_then(|v| v.as_f64())),
        blur,
        grouping: grouping_of(Some(&merged_settings(job, &globals))),
        summary: Summary::default(),
        globals,
        saving: false,
        error: String::new(),
    };
    draft.recompute();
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

/// The policy card's three headings, with each row's own reason and tag, and
/// the rows this shoot type cannot use folded away.
fn policy_groups(draft: &Draft) -> Vec<PolicyGroupView> {
    let summary = &draft.summary;
    let folds = FOLDS.with(|folds| folds.borrow().clone());
    let row_view = |row: &Row| PolicyRowView {
        key: row.key.clone().into(),
        label: t(&row.label, None, None).into(),
        ticked: row.on,
        blocked: row.blocked,
        note: if row.blocked {
            t(&needs_label(summary, row), None, None)
        } else {
            String::new()
        }
        .into(),
        tag: if row.overridden && !row.blocked {
            t(
                if row.default {
                    "off for this album"
                } else {
                    "on for this album"
                },
                None,
                None,
            )
        } else {
            String::new()
        }
        .into(),
    };
    let list = |title: &str, rows: Vec<&Row>| -> PolicyGroupView {
        let mut usable = Vec::new();
        let mut blocked = Vec::new();
        for row in rows {
            if row.blocked {
                blocked.push(row_view(row));
            } else {
                usable.push(row_view(row));
            }
        }
        // React's policy list is a two-column grid that fills row by row, so a
        // pair of rows shares a line.
        let mut left = Vec::new();
        let mut right = Vec::new();
        for (at, row) in usable.into_iter().enumerate() {
            if at % 2 == 0 {
                left.push(row);
            } else {
                right.push(row);
            }
        }
        let words = t(title, None, None);
        PolicyGroupView {
            title: words.clone().into(),
            left: model(left),
            right: model(right),
            more: if blocked.is_empty() {
                SharedString::default()
            } else {
                t(
                    "More ({count})",
                    Some(&[("count", blocked.len().to_string())]),
                    None,
                )
                .into()
            },
            open: folds.contains(words.as_str()),
            blocked: model(blocked),
            moments: SharedString::default(),
        }
    };

    let mut groups = vec![
        list("Look for", summary.detects.iter().collect()),
        list("Read", summary.reads.iter().collect()),
    ];
    if !summary.moments.vocabulary.is_empty() {
        // The moment judge's two switches are never folded: both are the
        // photographer's, with a note when ranking waits for spotting.
        let mut left = Vec::new();
        let mut right = Vec::new();
        for (at, row) in [&summary.moments.detect, &summary.moments.rank]
            .into_iter()
            .enumerate()
        {
            if at % 2 == 0 {
                left.push(row_view(row));
            } else {
                right.push(row_view(row));
            }
        }
        groups.push(PolicyGroupView {
            title: t("Moments", None, None).into(),
            left: model(left),
            right: model(right),
            blocked: model(Vec::<PolicyRowView>::new()),
            more: SharedString::default(),
            open: false,
            moments: summary
                .moments
                .vocabulary
                .iter()
                .map(|moment| t(&moment.label, None, None))
                .collect::<Vec<_>>()
                .join(" · ")
                .into(),
        });
    }
    groups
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
        app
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

    #[test]
    fn every_control_on_the_sheet_is_named() {
        let app = page(true);
        for label in [
            "Type of shoot",
            "Shoot type",
            "Blur strictness",
            "Identify",
            "Moment confidence",
            "Identify steps",
            "Read plates, numbers and text (OCR)",
            "Read each subject with the vision model",
            "Action and grouping",
            "Read action and atmosphere",
            "Group vehicles by visual likeness",
            "Stacking",
            "Stack photos",
            "Sensitivity",
            "Pause",
            "Keep pans together",
            "Join look-alike bursts",
            "Anchor on the focus area",
            "Cancel",
            "Close",
            "Save Shoot Settings",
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
            "Customize processing for “Challenge Bathurst”"
        );
        assert_eq!(state.get_shoot_hint(), "Numbers, pans and moments");
        assert_eq!(
            state.get_policy_title(),
            "For motorsport, Conrod will",
            "the type's own label, lower-cased"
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
        assert!(state.get_policy_notes().contains("Blur check: critical"));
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
        assert_eq!(state.get_policy_title(), "For meet (cars), Conrod will");
        assert_eq!(
            state.get_shoot_hint(),
            "Parked cars or bikes, owners and badges"
        );
        // A meet reads plates and vehicle data, never race numbers.
        assert!(!row(&group(&app, "Read"), "numbers").ticked);
        assert!(state.get_action_hint().contains("tyre smoke"));
        assert_eq!(state.get_group_label(), "Group vehicles by visual likeness");
        // The blur choices follow the new type's own default.
        assert_eq!(
            state.get_blur_labels().row_data(2).unwrap(),
            "Moderate (shoot type default)"
        );
        assert_eq!(state.get_blur_current(), 2);
    }

    #[test]
    fn a_blocked_reader_waits_for_its_detector_and_folds_away() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        state.invoke_policy_toggled("vehicles".into(), false);
        // Every reader that needs the vehicle detector is blocked with its
        // reason, and the fold names how many wait there.
        let read = group(&app, "Read");
        // `names` was already waiting for faces; the four vehicle readers
        // join it.
        assert_eq!(read.blocked.row_count(), 5);
        assert_eq!(read.more, "More (5)");
        assert_eq!(row(&read, "numbers").note, "needs Cars & bikes");
        assert!(!row(&read, "numbers").ticked);
        assert!(row(&read, "numbers").blocked);
        // The fold is closed until it is asked for.
        assert!(!read.open);
        state.invoke_policy_folded("Read".into());
        assert!(group(&app, "Read").open);
        // Switching the detector back restores the vehicle readers; `names`
        // still waits for faces, as it always did on this shoot.
        state.invoke_policy_toggled("vehicles".into(), true);
        let read = group(&app, "Read");
        assert_eq!(read.blocked.row_count(), 1);
        assert_eq!(row(&read, "names").note, "needs Faces & eyes");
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
    fn the_blur_stop_names_the_shoot_type_default_until_the_album_chooses() {
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        assert_eq!(
            state.get_blur_labels().row_data(0).unwrap(),
            "Critical (shoot type default)"
        );
        state.invoke_blur_picked(2);
        assert_eq!(state.get_blur_current(), 2);
        assert_eq!(state.get_blur_labels().row_data(2).unwrap(), "Moderate");
        assert_eq!(
            state.get_blur_labels().row_data(0).unwrap(),
            "Critical",
            "the suffix belongs to the follow-the-type state only"
        );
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
            "Every subject, including frames you have not kept."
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
        let app = page(true);
        let state = app.global::<ShootSettingsState>();
        assert!(state.get_grouping_stacks());
        click_label(&app, "Stack photos");
        assert!(!state.get_grouping_stacks());
        let boxed =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Stack photos")
                .next()
                .expect("the switch is drawn");
        assert_eq!(boxed.accessible_checked(), Some(false));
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
        assert_eq!(saved["scan_profile"], json!("motorsport"));
        assert_eq!(saved["moments_threshold"], json!(0.9));
        assert_eq!(saved["identify_ocr"], json!(false));
        assert_eq!(saved["identify_scope"], json!("keepers"));
        assert_eq!(saved["grouping_pause"], json!(2.5));
        assert_eq!(saved["grouping_sensitivity"], json!("gentle"));
        // The one changed reader went through `set_feature`.
        assert_eq!(saved["overrides"], json!({ "numbers": false }));
    }

    #[test]
    fn the_reject_line_row_appears_with_the_two_lines_and_can_go_back() {
        use conrod_view::reject_line::Line;
        let app = page(true);
        let ctl = installed().expect("the sheet is installed");
        let state = app.global::<ShootSettingsState>();
        assert!(!state.get_line_visible(), "hidden until the engine has answered");
        *ctl.line.borrow_mut() = Some(Line {
            album: 2,
            global: 3,
            differs: true,
            previous: None,
        });
        ctl.sync();
        assert!(state.get_line_visible());
        assert_eq!(state.get_line_label(), "Use the current reject line (3 stars)");
        assert!(state.get_line_enabled());
        assert!(state.get_line_hint().contains("under 2 stars"));
        assert_eq!(state.get_line_back(), "", "nothing to go back to yet");

        *ctl.line.borrow_mut() = Some(Line {
            album: 3,
            global: 3,
            differs: false,
            previous: Some(2),
        });
        ctl.sync();
        assert!(!state.get_line_enabled(), "already on the current line");
        assert_eq!(state.get_line_back(), "Go back to 2 stars");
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
        ctl.save_now();
        let state = app.global::<ShootSettingsState>();
        assert_eq!(
            state.get_save_error(),
            "Regroup stacks could not be saved: the library is open in another window. Already saved: Shoot settings."
        );
        assert!(!state.get_saving());
        assert!(
            app.global::<Shell>().get_sheet_shoot_settings(),
            "still open"
        );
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
