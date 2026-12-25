//! The Setup wizard's controller (`--page wizard`, `--sheet wizard`).
//!
//! Five short screens that tune Conrod to the photographer, drawn by
//! `ui/panel/wizard.slint`. The answers and the summary are the engine's own
//! rules from `conrod_view::wizard`; the model sizes and the "what it needs"
//! lines come from `conrod_view::model_size` and `conrod_view::ai_card`; the
//! save is the one `save_settings` call the React sheet made, in the same
//! shape. Nothing is saved until the last screen, and Skip keeps whatever
//! profile there was. Escape is neither: it puts the sheet down for this
//! session only, saving nothing, so the next launch offers the
//! setup again (start-up raises it once per launch — see `land` in main). Each
//! time it goes up it starts on its first screen, from what is saved by then.
//!
//! Every word on screen is built here and handed to the global as a model, so
//! the Slint file draws and does not decide. The state lives on the event
//! loop's thread (the one the command pool answers on), which is what the
//! `WIZARD` slot holds.

use std::cell::RefCell;
use std::rc::Rc;

use conrod_view::ai_card::{
    builtin_vision_enabled, local_model_needs, needs_line, set_builtin_vision, vram_consequence,
    vram_words,
};
use conrod_view::i18n::t;
use conrod_view::model_size::{
    size_choice, size_download_bytes, size_download_ids, size_option, size_to_install,
    wizard_size_choice, wizard_size_options, WizardSizeOption,
};
use conrod_view::settings::{
    choose_strictness, strictness_hint, strictness_id, strictness_in, strictness_index,
    strictness_stops, DEFAULT_STRICTNESS,
};
use conrod_view::types::{
    DeciderStatus, GpuInfo, ModelInfo, ModelSizeOption, ModelSizes, Settings,
};
use conrod_view::wizard::{
    answers_from_profile, build_profile, choice_title, list_words, order_selected, prefilled_reads,
    profile_of, read_label, reader_applies, shoot_type_options, summary_lines, wizard_presets,
    wizard_screen_title, wizard_step_name, Group, WizardAnswers, PEOPLE_PRESETS, WIZARD_GROUPS,
    WIZARD_STEPS,
};
use serde_json::{json, Map, Value};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::settings;
use crate::bridge::exec::Exec;
use crate::models::{kept, kept_by, kept_list};
use crate::{
    App, SettingsState, WizardAsk, WizardChip, WizardGroup, WizardRead, WizardSize, WizardState,
    WizardSummary,
};

thread_local! {
    /// The open wizard's answers. The command pool hands its replies back on
    /// the event loop's thread, which is where every callback below runs, so a
    /// thread's slot is its window's (and a test's window is its own thread's).
    static WIZARD: RefCell<Option<Wizard>> = const { RefCell::new(None) };
    /// The command pool of this window: a reply that has to make another call
    /// (the save, then the download it asked for) finds it here. `Exec` is not
    /// `Send`, so it cannot ride inside the reply's own closure.
    static POOL: RefCell<Option<Rc<RefCell<Option<Exec>>>>> = const { RefCell::new(None) };
}

/// The shoot types the wizard offers to pick: the bridge's own list, with the
/// ones the engine turns off left out.
///
/// The capability registry decides (`conrod_view::wizard::shoot_type_options`,
/// straight from `conrod_core::capabilities`), and every picker shares that one
/// source. The wizard still needs the ids alone, in its group order.
pub fn enabled_presets(settings: Option<&Settings>) -> Vec<&'static str> {
    let as_value = settings.map(|settings| {
        Value::Object(
            settings
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
        )
    });
    let offered = shoot_type_options(as_value.as_ref(), None);
    wizard_presets()
        .into_iter()
        .filter(|id| {
            offered
                .iter()
                .any(|option| option.enabled && option.id == *id)
        })
        .collect()
}

/// Fill the wizard's state, wire its answers, and show the screen `step`
/// starts on. `exec` is the command pool: absent, the wizard is all there but
/// keeps its answers to itself (which is how the UI tests drive it).
pub fn install(app: &App, exec: Option<Rc<RefCell<Option<Exec>>>>, step: usize) {
    WIZARD.with(|slot| *slot.borrow_mut() = Some(Wizard::new(step)));
    POOL.with(|slot| *slot.borrow_mut() = exec);
    wire(app);
    app.global::<WizardState>().set_step_names(list(
        (0..WIZARD_STEPS.len())
            .map(|at| wizard_step_name(at).into())
            .collect(),
    ));
    render(app);
    maybe_ask_hardware(app);
    load_settings(app);
}

/// Adoption's second touch on a window the demo install already wired
/// (finding 4): point the pool at the now-open engine and re-ask for the
/// settings and the computer screen's card. Unlike [`install`] it does not
/// reset the answers or rewire the handlers — `main` calls `install`
/// exactly once per window and `refresh` where adoption would have
/// installed again. This controller owns no timer and spawns no thread.
pub fn refresh(app: &App, exec: Option<Rc<RefCell<Option<Exec>>>>) {
    POOL.with(|slot| *slot.borrow_mut() = exec);
    maybe_ask_hardware(app);
    load_settings(app);
}

/// What this computer can run is asked once, as soon as the first screen is
/// left: the last one says what will be downloaded, whichever way it is reached.
fn maybe_ask_hardware(app: &App) {
    let step = WIZARD.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|wizard| wizard.step)
            .unwrap_or(0)
    });
    if step > 0 {
        ask_hardware(app);
    }
}

/// The sheet went up. It starts from what is saved now: Settings may have
/// changed some of it since the last time.
fn opened(app: &App) {
    let Some(Value::Object(saved)) = settings::current() else {
        return;
    };
    if !saved.is_empty() {
        seed(app, saved.into_iter().collect());
    }
}

fn seed(app: &App, settings: Settings) {
    update(app, |wizard| wizard.seed(settings));
}

/// Run a command on this window's pool, handing the reply to `done` on the
/// event loop. False when there is no pool (a test, or one not up yet).
fn pool_call(
    app: &App,
    action: &str,
    args: Value,
    done: impl FnOnce(&App, anyhow::Result<Value>) + Send + 'static,
) -> bool {
    POOL.with(|slot| {
        let slot = slot.borrow();
        let Some(pool) = slot.as_ref() else {
            return false;
        };
        let pool = pool.borrow();
        let Some(exec) = pool.as_ref() else {
            return false;
        };
        exec.call(app, action, args, done);
        true
    })
}

/// One shoot type's chip, in the order the wizard lists them.
fn groups(settings: &Settings, selected: &[String]) -> Vec<WizardGroup> {
    let enabled = enabled_presets(Some(settings));
    WIZARD_GROUPS
        .iter()
        .filter_map(|group: &Group| {
            let chips: Vec<WizardChip> = group
                .choices
                .iter()
                // A type the engine has turned off stays on screen while the
                // profile still selects it, so the answer can be changed here.
                .filter(|choice| {
                    enabled.contains(&choice.id) || selected.iter().any(|id| id == choice.id)
                })
                .map(|choice| WizardChip {
                    id: choice.id.into(),
                    text: t(choice.title, None, None).into(),
                    hint: t(choice.hint, None, None).into(),
                    on: selected.iter().any(|id| id == choice.id),
                })
                .collect();
            if chips.is_empty() {
                return None;
            }
            Some(WizardGroup {
                category: t(group.category, None, None).into(),
                chips: list(chips),
            })
        })
        .collect()
}

/// The answers, the summary, and the one save.
struct Wizard {
    /// The settings the engine sent: the profile seeds the answers and the
    /// pointers (model size, built-in reader) are compared against it.
    settings: Settings,
    step: usize,
    /// The picks in the order they were made; the default is moved first.
    selected: Vec<String>,
    default_id: Option<String>,
    people: Map<String, Value>,
    /// Only the readers the photographer changed; the rest follow the types.
    reads: Map<String, Value>,
    /// One blur level for all shoot types, or each type's own.
    blur: Option<&'static str>,
    moments_rank: bool,
    saving: bool,
    // What only the fourth screen asks the engine for, once.
    status: Option<DeciderStatus>,
    sizes: Option<ModelSizes>,
    vision_row: Option<ModelInfo>,
    decider_row: Option<ModelInfo>,
    use_vision: Option<bool>,
    use_decider: Option<bool>,
    /// The size word the radios show: `best`, `small`, or `auto`.
    size: String,
    asked: bool,
}

impl Wizard {
    fn new(step: usize) -> Wizard {
        Wizard {
            settings: Settings::new(),
            step: step.min(WIZARD_STEPS.len() - 1),
            selected: Vec::new(),
            default_id: None,
            people: Map::new(),
            reads: Map::new(),
            blur: None,
            moments_rank: true,
            saving: false,
            status: None,
            sizes: None,
            vision_row: None,
            decider_row: None,
            use_vision: None,
            use_decider: None,
            size: "auto".into(),
            asked: false,
        }
    }

    /// The saved profile's answers, reseeded as each open of the sheet did.
    fn seed(&mut self, settings: Settings) {
        let back = answers_from_profile(settings.get("user_profile"));
        self.selected = back.selected;
        self.default_id = back.default_id;
        self.people = back.people;
        self.reads = back.reads;
        self.blur = strictness_in(|key| settings.get(key));
        self.moments_rank = back.moments_rank;
        self.size = size_choice(Some(&settings)).to_string();
        self.settings = settings;
    }

    /// The picks in the order saved: the default first, then the rest.
    fn ordered(&self) -> Vec<String> {
        let picks: Vec<&str> = self.selected.iter().map(String::as_str).collect();
        order_selected(&picks, self.default_id.as_deref())
    }

    /// Whether a reader is ticked: the photographer's own answer, else what the
    /// chosen types prefill.
    fn checked(&self, key: &str) -> bool {
        if let Some(on) = self.reads.get(key).and_then(Value::as_bool) {
            return on;
        }
        let ordered = self.ordered();
        let picks: Vec<&str> = ordered.iter().map(String::as_str).collect();
        prefilled_reads(&picks, &self.people)
            .get(key)
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    /// The profile the last screen previews and the save writes.
    fn profile(&self) -> Map<String, Value> {
        let ordered = self.ordered();
        let picks: Vec<&str> = ordered.iter().map(String::as_str).collect();
        let answers = WizardAnswers {
            selected: picks,
            people: self.people.clone(),
            reads: self.reads.clone(),
            moments_rank: self.moments_rank,
        };
        build_profile(&answers, self.settings.get("user_profile"))
    }

    /// What the fourth screen shows: the card, the sizes and the two helpers.
    fn facts(&self) -> Facts {
        let spotter = self.sizes.as_ref().map(|sizes| sizes.spotter.clone());
        let decider = self.sizes.as_ref().map(|sizes| sizes.decider.clone());
        let models = [spotter.as_ref(), decider.as_ref()];
        let free = self
            .status
            .as_ref()
            .and_then(|status| status.gpu.as_ref())
            .map(|gpu| gpu.free as f64)
            .or_else(|| {
                self.sizes
                    .as_ref()
                    .and_then(|sizes| sizes.free_bytes)
                    .map(|bytes| bytes as f64)
            });
        let chosen = wizard_size_choice(&self.size, &models, free);
        let vision_size = size_option(
            spotter.as_ref(),
            size_to_install(chosen, spotter.as_ref(), free).unwrap_or("small"),
        )
        .cloned();
        let decider_size = size_option(
            decider.as_ref(),
            size_to_install(chosen, decider.as_ref(), free).unwrap_or("small"),
        )
        .cloned();
        let installed = self
            .status
            .as_ref()
            .map(|status| {
                status.installed
                    && !status.needs_install
                    && status.state != "no_gpu"
                    && status.state != "no_vram"
            })
            .unwrap_or(false);
        let want_decider = self.use_decider.unwrap_or_else(|| {
            if installed {
                self.status
                    .as_ref()
                    .map(|status| status.enabled)
                    .unwrap_or(false)
            } else {
                false
            }
        });
        let vision_installed = self
            .vision_row
            .as_ref()
            .and_then(|row| row.downloaded)
            .unwrap_or(false);
        let vision_available = self
            .vision_row
            .as_ref()
            .and_then(|row| row.available)
            .unwrap_or(true);
        let decider_available = self
            .decider_row
            .as_ref()
            .and_then(|row| row.available)
            .unwrap_or(true);

        // The reader's need, in the size the download would fetch until it is on
        // this PC, then the row's own figure.
        let vision_need = if vision_size.is_some() && !vision_installed {
            let option = vision_size.as_ref();
            json!({
                "total_bytes": size_download_bytes(option),
                "vramBytes": option.map(|option| option.vram_bytes).unwrap_or(0),
            })
        } else {
            row_json(self.vision_row.as_ref(), None)
        };
        let vision_needs = local_model_needs("conrod-spotter-2b", Some(&vision_need));
        // The judge: the size's figures, else the card's own need.
        let decider_need = match &decider_size {
            Some(option) => json!({
                "total_bytes": size_download_bytes(Some(option)),
                "vramBytes": option.vram_bytes,
            }),
            None => {
                let needs = self.status.as_ref().map(|status| status.needs as f64);
                row_json(self.decider_row.as_ref(), needs)
            }
        };
        let decider_needs = local_model_needs("conrod-decider-local", Some(&decider_need));

        let gpu_free = self
            .status
            .as_ref()
            .and_then(|status| status.gpu.as_ref())
            .map(|gpu| gpu.free as f64);
        let vision_fits = gpu_free.is_some_and(|free| free >= vision_needs.1);
        let decider_fits = gpu_free.is_some_and(|free| free >= decider_needs.1);
        let builtin_on = builtin_vision_enabled(&self.settings);
        let want_vision = self.use_vision.unwrap_or_else(|| {
            if vision_installed {
                builtin_on
            } else {
                vision_available && vision_fits
            }
        });
        let install_decider = self.status.is_some()
            && !installed
            && want_decider
            && decider_fits
            && decider_available;
        let size_choices = if self.sizes.is_some() {
            wizard_size_options(&models, free, chosen)
        } else {
            Vec::new()
        };
        Facts {
            installed,
            want_decider,
            chosen,
            vision_size,
            decider_size,
            vision_needs,
            decider_needs,
            vision_installed,
            vision_available,
            vision_fits,
            builtin_on,
            want_vision,
            decider_available,
            decider_fits,
            install_decider,
            size_choices,
        }
    }
}

/// The fourth screen's numbers, computed once for the screen and for the save.
struct Facts {
    installed: bool,
    want_decider: bool,
    chosen: &'static str,
    vision_size: Option<ModelSizeOption>,
    decider_size: Option<ModelSizeOption>,
    vision_needs: (f64, f64),
    decider_needs: (f64, f64),
    vision_installed: bool,
    vision_available: bool,
    vision_fits: bool,
    builtin_on: bool,
    want_vision: bool,
    decider_available: bool,
    decider_fits: bool,
    install_decider: bool,
    size_choices: Vec<WizardSizeOption>,
}

/// A model row's two figures, in the shape `local_model_needs` reads; `vram`
/// overrides the row's own.
fn row_json(row: Option<&ModelInfo>, vram: Option<f64>) -> Value {
    let mut out = Map::new();
    if let Some(row) = row {
        if let Some(total) = row.total_bytes {
            out.insert("total_bytes".into(), json!(total));
        }
        if let Some(bytes) = row.vram_bytes {
            out.insert("vramBytes".into(), json!(bytes));
        }
    }
    if let Some(bytes) = vram {
        out.insert("vramBytes".into(), json!(bytes));
    }
    Value::Object(out)
}

/// "8.0 GB", as the wizard writes a card's memory.
fn gb(bytes: f64) -> String {
    format!("{:.1} GB", bytes / 1073741824.0)
}

fn capitalize(words: &str) -> String {
    let mut letters = words.chars();
    match letters.next() {
        Some(first) => first.to_uppercase().collect::<String>() + letters.as_str(),
        None => String::new(),
    }
}

/// The five screens' headings and ledes.
fn lede(step: usize) -> String {
    match step {
        0 => t(
            "Pick everything you shoot. It decides what Conrod looks for and what it reads.",
            None,
            None,
        ),
        1 => t(
            "What you leave alone keeps Conrod's usual choice.",
            None,
            None,
        ),
        2 => t(
            "How soft a photo can be before Conrod marks it as blurred.",
            None,
            None,
        ),
        3 => t(
            "Conrod can read photos on this computer. It needs a graphics card with enough memory.",
            None,
            None,
        ),
        _ => String::new(), // the summary's own lede, built with its lines
    }
}

/// Everything the sheet draws, from the answers as they stand.
fn render(app: &App) {
    WIZARD.with(|slot| {
        if let Some(wizard) = slot.borrow().as_ref() {
            wizard.render(app);
        }
    });
}

impl Wizard {
    fn render(&self, app: &App) {
        let state = app.global::<WizardState>();
        let step = self.step;
        let last = step == WIZARD_STEPS.len() - 1;

        // The head, the same on every screen.
        let moved = state.get_step() != step as i32;
        state.set_step(step as i32);
        state.set_step_word(
            t(
                "Step {step} of {total}",
                Some(&[
                    ("step", (step + 1).to_string()),
                    ("total", WIZARD_STEPS.len().to_string()),
                ]),
                None,
            )
            .into(),
        );
        state.set_title(wizard_screen_title(step).into());

        // The last screen's lines, and the footer's words that follow them.
        let profile = self.profile();
        let lines = if last {
            summary_lines(Some(&Value::Object(profile.clone())), self.blur)
        } else {
            Vec::new()
        };
        let next_text = if last {
            if self.saving {
                t("Saving…", None, None)
            } else if lines.is_empty() {
                t("Finish", None, None)
            } else {
                t("Save and finish", None, None)
            }
        } else if step == 0 && self.selected.is_empty() {
            t("Skip this step", None, None)
        } else {
            t("Next", None, None)
        };
        state.set_lede(
            if last {
                self.summary_lede(&lines)
            } else {
                lede(step)
            }
            .into(),
        );
        state.set_back_visible(step > 0);
        state.set_next_text(next_text.into());
        state.set_next_primary(!(step == 0 && self.selected.is_empty() && !last));
        state.set_saving(self.saving);
        // Another screen has none of the controls that had the keys.
        if moved {
            state.set_focus_tick(state.get_focus_tick().wrapping_add(1));
        }

        match step {
            0 => self.render_shoots(&state),
            1 => self.render_people(&state),
            2 => self.render_picky(&state),
            3 => self.render_computer(&state),
            _ => self.render_summary(&state, &lines),
        }
    }

    fn render_shoots(&self, state: &WizardState) {
        let ordered = self.ordered();
        state.set_groups(kept_by(
            state.get_groups(),
            groups(&self.settings, &self.selected),
            |group| group.category.clone(),
            |old, new| new.chips = kept_list(old.chips, &new.chips),
        ));
        state.set_show_default(ordered.len() > 1);
        state.set_default_options(kept(
            state.get_default_options(),
            ordered
                .iter()
                .map(|id| SharedString::from(t(choice_title(id), None, None)))
                .collect(),
        ));
        state.set_default_index(0);
        state.set_show_single(ordered.len() == 1);
        state.set_single_note(
            ordered
                .first()
                .map(|id| {
                    t(
                        "New imports will start as {type}.",
                        Some(&[("type", t(choice_title(id), None, None))]),
                        None,
                    )
                })
                .unwrap_or_default()
                .into(),
        );
    }

    fn render_people(&self, state: &WizardState) {
        let ordered = self.ordered();
        let picks: Vec<&str> = ordered.iter().map(String::as_str).collect();
        state.set_picked(!picks.is_empty());
        let asks = picks
            .iter()
            .filter(|id| PEOPLE_PRESETS.contains(id))
            .map(|id| {
                let title = t(choice_title(id), None, None);
                WizardAsk {
                    id: (*id).into(),
                    legend: t(
                        "Who is in your pictures? {type}",
                        Some(&[("type", title.clone())]),
                        None,
                    )
                    .into(),
                    title: title.into(),
                    people: self.people.get(*id).and_then(Value::as_str) != Some("none"),
                }
            })
            .collect();
        state.set_asks(kept_by(
            state.get_asks(),
            asks,
            |ask| ask.id.clone(),
            |_, _| {},
        ));
        let reads = conrod_view::preset_policy::READ_KEYS
            .iter()
            .map(|key| {
                let at_work = reader_applies(&picks, key, &self.people);
                let dead = at_work.is_empty();
                let note = if dead {
                    t("Nothing you shoot can use this", None, None)
                } else if at_work.len() < picks.len() {
                    let types: Vec<String> = at_work
                        .iter()
                        .map(|id| t(choice_title(id), None, None))
                        .collect();
                    t(
                        "Only for {types}",
                        Some(&[("types", list_words(&types))]),
                        None,
                    )
                } else {
                    String::new()
                };
                WizardRead {
                    key: (*key).into(),
                    label: t(read_label(key), None, None).into(),
                    note: note.into(),
                    checked: self.checked(key) && !dead,
                    dead,
                }
            })
            .collect();
        state.set_reads(kept_by(
            state.get_reads(),
            reads,
            |read| read.key.clone(),
            |_, _| {},
        ));
    }

    fn render_picky(&self, state: &WizardState) {
        state.set_blur_same(self.blur.is_some());
        state.set_strictness(strictness_index(self.blur));
        state.set_strictness_labels(list(
            strictness_stops()
                .iter()
                .map(|stop| SharedString::from(t(stop.name, None, None)))
                .collect(),
        ));
        state.set_strictness_hint(strictness_hint(self.blur).into());
        state.set_moments(self.moments_rank);
    }

    fn render_computer(&self, state: &WizardState) {
        // React draws the card, the sizes and the two helpers only once the
        // engine has said what is there: until then, the one quiet line.
        if self.status.is_none() {
            state.set_checking(true);
            state.set_gpu_name("".into());
            state.set_gpu_memory("".into());
            state.set_show_sizes(false);
            state.set_vision_warning("".into());
            state.set_vision_consequence("".into());
            state.set_vision_unavailable(false);
            state.set_show_vision(false);
            state.set_decider_warning("".into());
            state.set_show_decider(false);
            return;
        }
        state.set_checking(false);
        let facts = self.facts();
        let gpu: Option<&GpuInfo> = self.status.as_ref().and_then(|status| status.gpu.as_ref());
        state.set_gpu_name(
            match gpu {
                Some(gpu) => gpu.name.clone(),
                None => t("No graphics card found", None, None),
            }
            .into(),
        );
        state.set_gpu_memory(
            gpu.map(|gpu| {
                t(
                    "{used} video memory, {free} free",
                    Some(&[
                        ("used", gb(gpu.total as f64)),
                        ("free", gb(gpu.free as f64)),
                    ]),
                    None,
                )
            })
            .unwrap_or_default()
            .into(),
        );
        state.set_show_sizes(!facts.size_choices.is_empty());
        state.set_sizes(kept(
            state.get_sizes(),
            facts
                .size_choices
                .iter()
                .map(|option| WizardSize {
                    size: option.size.into(),
                    label: option.label.clone().into(),
                    detail: option.detail.clone().into(),
                    ready: option.ready,
                    selected: option.selected,
                    recommended: option.recommended,
                })
                .collect(),
        ));

        // The built-in reader: why it cannot run here, or the tick that asks
        // for it (downloading first, when it is not on this PC).
        let reason = |size: f64| {
            if gpu.is_some() {
                t(
                    "it needs about {size} of video memory and this has less",
                    Some(&[("size", vram_words(size))]),
                    None,
                )
            } else {
                t("no graphics card it can use", None, None)
            }
        };
        state.set_vision_warning(
            if facts.vision_fits {
                String::new()
            } else {
                t(
                    "The built-in vision model cannot run here ({reason}). Conrod still works with a vision service you set up in Settings.",
                    Some(&[("reason", reason(facts.vision_needs.1))]),
                    None,
                )
            }
            .into(),
        );
        state.set_vision_consequence(
            if facts.vision_fits {
                String::new()
            } else {
                vram_consequence(false, facts.decider_fits)
            }
            .into(),
        );
        state.set_vision_unavailable(
            self.vision_row
                .as_ref()
                .and_then(|row| row.available)
                .is_some_and(|available| !available),
        );
        state.set_show_vision(facts.vision_fits && facts.vision_available);
        state.set_vision(facts.want_vision);
        state.set_vision_title(
            if facts.vision_installed {
                t("Use the built-in reader", None, None)
            } else {
                t("Download the built-in reader", None, None)
            }
            .into(),
        );
        state.set_vision_hint(
            if facts.vision_installed {
                t(
                    "Already on this computer, with the Conrod Spotter. It reads the subject: make, model, plate, race number, colour and caption.",
                    None,
                    None,
                )
            } else {
                t(
                    "Reads the subject: make, model, plate, race number, colour and caption. One download that carries on after setup.",
                    None,
                    None,
                )
            }
            .into(),
        );
        let vision_line = match &facts.vision_size {
            Some(option) => json!({
                "total_bytes": size_download_bytes(Some(option)),
                "vramBytes": option.vram_bytes,
            }),
            None => json!({
                "total_bytes": facts.vision_needs.0,
                "vramBytes": facts.vision_needs.1,
            }),
        };
        state.set_vision_needs(
            needs_line(
                "conrod-spotter-2b",
                Some(&vision_line),
                facts.vision_installed,
            )
            .into(),
        );

        // The moment judge.
        state.set_decider_warning(
            if !facts.installed && !facts.decider_fits {
                t(
                    "The built-in moment judge cannot run here ({reason}).",
                    Some(&[("reason", reason(facts.decider_needs.1))]),
                    None,
                )
            } else {
                String::new()
            }
            .into(),
        );
        state.set_show_decider(facts.installed || (facts.decider_fits && facts.decider_available));
        state.set_decider(facts.want_decider);
        state.set_decider_title(
            if facts.installed {
                t("Use the moment judge", None, None)
            } else {
                t("Download the moment judge", None, None)
            }
            .into(),
        );
        state.set_decider_hint(
            if facts.installed {
                t(
                    "Already on this computer. It judges which photos show the moment, and the shoot type.",
                    None,
                    None,
                )
            } else {
                t(
                    "Judges which photos show the moment, and the shoot type. One download that carries on after setup.",
                    None,
                    None,
                )
            }
            .into(),
        );
        let decider_line = match &facts.decider_size {
            Some(option) => json!({
                "total_bytes": size_download_bytes(Some(option)),
                "vramBytes": option.vram_bytes,
            }),
            None => json!({
                "total_bytes": facts.decider_needs.0,
                "vramBytes": facts.decider_needs.1,
            }),
        };
        state.set_decider_needs(
            needs_line("conrod-decider-local", Some(&decider_line), facts.installed).into(),
        );
    }

    fn summary_lede(&self, lines: &[conrod_view::wizard::SummaryLine]) -> String {
        if lines.is_empty() {
            t(
                "Conrod keeps its usual choices for new albums. You can set it up again from Settings any time.",
                None,
                None,
            )
        } else {
            t(
                "Here is what Conrod will do. New albums start from this; each album can still change any of it.",
                None,
                None,
            )
        }
    }

    fn render_summary(&self, state: &WizardState, lines: &[conrod_view::wizard::SummaryLine]) {
        state.set_summary(list(
            lines
                .iter()
                .map(|line| {
                    let looks = list_words(&line.looks);
                    let looks = if looks.is_empty() {
                        t("nothing in particular", None, None)
                    } else {
                        looks
                    };
                    let mut sentence = t("Looks for {list}.", Some(&[("list", looks)]), None);
                    if line.reads.is_empty() {
                        sentence += &t(" Reads no text.", None, None);
                    } else {
                        sentence += " ";
                        sentence += &t(
                            "Reads {list}.",
                            Some(&[("list", list_words(&line.reads))]),
                            None,
                        );
                    }
                    if !line.moments.is_empty() {
                        sentence += " ";
                        sentence += &t(&capitalize(line.moments), None, None);
                        sentence += ".";
                    }
                    sentence += " ";
                    let level = strictness_stops()
                        .iter()
                        .find(|stop| stop.id == line.blur)
                        .map_or(line.blur.as_str(), |stop| stop.name);
                    sentence += &t(
                        "Blur check: {level}.",
                        Some(&[("level", t(level, None, None))]),
                        None,
                    );
                    WizardSummary {
                        title: t(line.title, None, None).into(),
                        sentence: sentence.into(),
                    }
                })
                .collect(),
        ));
        // The two helpers that will start downloading on Finish.
        let facts = self.facts();
        state.set_note_vision(
            if self.vision_row.is_some() && !facts.vision_installed && facts.want_vision {
                t(
                    "The photo helper starts downloading when you finish.",
                    None,
                    None,
                )
            } else {
                String::new()
            }
            .into(),
        );
        state.set_note_decider(
            if facts.install_decider {
                t(
                    "The moment judge starts downloading when you finish.",
                    None,
                    None,
                )
            } else {
                String::new()
            }
            .into(),
        );
    }
}

// ── The answers ─────────────────────────────────────────────────────

/// Read the answers under one borrow and put them back.
fn update(app: &App, change: impl FnOnce(&mut Wizard)) {
    WIZARD.with(|slot| {
        if let Some(wizard) = slot.borrow_mut().as_mut() {
            change(wizard);
        }
    });
    render(app);
}

/// Seed from the engine's settings, and re-seed when it answers.
fn load_settings(app: &App) {
    pool_call(app, "bootstrap", json!({}), |app, result| {
        let Ok(reply) = result else { return };
        let Some(settings) = reply.get("settings") else {
            return;
        };
        if let Ok(settings) = serde_json::from_value::<Settings>(settings.clone()) {
            seed(app, settings);
        }
    });
}

/// Ask the fourth screen's questions, once: the card, the sizes, the rows.
fn ask_hardware(app: &App) {
    let asked = WIZARD.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|wizard| wizard.asked)
            .unwrap_or(true)
    });
    if asked {
        return;
    }
    let sent = pool_call(app, "decider_status", json!({}), |app, result| {
        let status = result
            .ok()
            .and_then(|value| serde_json::from_value::<DeciderStatus>(value).ok());
        WIZARD.with(|slot| {
            if let Some(wizard) = slot.borrow_mut().as_mut() {
                wizard.status = status;
            }
        });
        render(app);
    });
    if !sent {
        return;
    }
    WIZARD.with(|slot| {
        if let Some(wizard) = slot.borrow_mut().as_mut() {
            wizard.asked = true;
        }
    });
    pool_call(app, "models_status", json!({}), |app, result| {
        let Ok(reply) = result else { return };
        let rows: Vec<ModelInfo> = reply
            .get("rows")
            .and_then(|rows| serde_json::from_value(rows.clone()).ok())
            .unwrap_or_default();
        let sizes: Option<ModelSizes> = reply
            .get("sizes")
            .and_then(|sizes| serde_json::from_value(sizes.clone()).ok());
        let row = |id: &str| {
            rows.iter()
                .find(|row| row.id.as_deref() == Some(id))
                .cloned()
        };
        let (vision, decider) = (row("builtin-vision"), row("decider"));
        WIZARD.with(|slot| {
            if let Some(wizard) = slot.borrow_mut().as_mut() {
                wizard.vision_row = vision;
                wizard.decider_row = decider;
                wizard.sizes = sizes;
            }
        });
        render(app);
    });
}

/// Another screen, which is `to` of the one that is up.
fn go(app: &App, to: impl FnOnce(&Wizard) -> usize) {
    update(app, |wizard| {
        if !wizard.saving {
            wizard.step = to(wizard).min(WIZARD_STEPS.len() - 1);
        }
    });
    maybe_ask_hardware(app);
}

/// Next: another screen, or the save on the last one. Who is around and what to
/// read is only asked about shoots that were picked.
fn advance(app: &App) {
    let last = WIZARD.with(|slot| {
        slot.borrow()
            .as_ref()
            .is_none_or(|wizard| wizard.step == WIZARD_STEPS.len() - 1)
    });
    if last {
        save(app, false, false);
        return;
    }
    go(app, |wizard| match wizard.step {
        0 if wizard.selected.is_empty() => 2,
        step => step + 1,
    });
}

fn back(app: &App) {
    go(app, |wizard| match wizard.step {
        2 if wizard.selected.is_empty() => 0,
        step => step.saturating_sub(1),
    });
}

/// Escape: put the sheet down for this session, saving nothing. Unlike
/// Skip (which marks the stored profile done) and Finish (which saves the
/// answers), an accidental Escape leaves completion unsaved, so the setup
/// is offered again on the next launch. Start-up's `land` has already
/// spent its one auto-raise for this launch, so the sheet does not come
/// straight back; a manual launch (Settings, the Library overflow) still
/// opens it, as it sets the sheet slot directly.
fn dismiss(app: &App) {
    let saving = WIZARD.with(|slot| {
        slot.borrow()
            .as_ref()
            .map(|wizard| wizard.saving)
            .unwrap_or(false)
    });
    if saving {
        return;
    }
    close(app, false);
}

/// The sheet goes down over the page it stood on, or over the AI models in
/// Settings. The next time starts over.
fn close(app: &App, to_settings: bool) {
    let shell = app.global::<crate::Shell>();
    shell.set_sheet_wizard(false);
    shell.set_sheet("".into());
    update(app, |wizard| {
        let settings = std::mem::take(&mut wizard.settings);
        *wizard = Wizard::new(0);
        wizard.seed(settings);
    });
    if to_settings {
        shell.invoke_set_page("settings".into());
        app.global::<SettingsState>()
            .invoke_pick("photo-reading".into());
    }
}

/// The last screen's one save: the profile, the pointers it changed, and the
/// downloads the photographer asked for. A failure keeps the sheet and its
/// answers up, as React did.
fn save(app: &App, skip: bool, then_settings: bool) {
    // Everything the patch needs, under one borrow.
    let plan = WIZARD.with(|slot| {
        let mut slot = slot.borrow_mut();
        let wizard = slot.as_mut()?;
        if wizard.saving {
            return None;
        }
        wizard.saving = true;
        let facts = wizard.facts();
        let profile = if skip {
            // Skipping keeps whatever profile there was and marks it done.
            let mut old = profile_of(wizard.settings.get("user_profile"));
            old.insert("done".into(), Value::Bool(true));
            old
        } else {
            wizard.profile()
        };
        let mut patch = Map::new();
        patch.insert("user_profile".into(), Value::Object(profile.clone()));
        if !skip {
            choose_strictness(&mut patch, wizard.blur);
            if let Some(preset) = profile.get("default_preset").and_then(Value::as_str) {
                patch.insert("scan_profile".into(), json!(preset));
            }
        }
        let install_vision =
            !skip && !facts.vision_installed && facts.want_vision && facts.vision_available;
        if !skip
            && wizard.vision_row.is_some()
            && facts.want_vision != facts.builtin_on
            && (facts.vision_installed || install_vision)
        {
            patch.insert(
                "vlm_services".into(),
                json!(set_builtin_vision(&wizard.settings, facts.want_vision)),
            );
        }
        if !skip {
            if let (Some(status), true) = (wizard.status.as_ref(), facts.installed) {
                if facts.want_decider != status.enabled {
                    patch.insert("use_decider".into(), json!(facts.want_decider));
                }
            } else if facts.install_decider {
                patch.insert("use_decider".into(), json!(true));
            }
            if wizard.sizes.is_some() && facts.chosen != size_choice(Some(&wizard.settings)) {
                patch.insert("model_size".into(), json!(facts.chosen));
            }
        }
        // Exactly the chosen size's files, else everything the row lists.
        let ids: Vec<String> = if install_vision {
            let ids = size_download_ids("spotter", facts.vision_size.as_ref());
            if ids.is_empty() {
                wizard
                    .vision_row
                    .as_ref()
                    .map(|row| row.assets.clone())
                    .unwrap_or_default()
            } else {
                ids
            }
        } else {
            Vec::new()
        };
        let plan = SavePlan {
            patch: Value::Object(patch),
            install_vision,
            ids,
            install_decider: !skip && facts.install_decider,
            skip,
        };
        Some(plan)
    });
    render(app);
    let Some(plan) = plan else { return };

    let sent = pool_call(
        app,
        "save_settings",
        plan.patch.clone(),
        move |app, result| match result {
            Ok(saved) => {
                crate::screens::settings::saved(app, &saved);
                if plan.install_vision {
                    pool_call(
                        app,
                        "install_models",
                        json!({ "ids": plan.ids }),
                        |app, _| {
                            app.global::<WizardState>().invoke_toast(
                                t(
                                    "Downloading the photo helper. It carries on in the background.",
                                    None,
                                    None,
                                )
                                .into(),
                                false,
                            );
                        },
                    );
                }
                if plan.install_decider {
                    pool_call(app, "install_decider", json!({}), |app, _| {
                        app.global::<WizardState>().invoke_toast(
                            t(
                                "Downloading the moment judge. It carries on in the background.",
                                None,
                                None,
                            )
                            .into(),
                            false,
                        );
                    });
                }
                if !plan.skip {
                    app.global::<WizardState>().invoke_toast(
                        t(
                            "Conrod is set up. Change any of it from Settings.",
                            None,
                            None,
                        )
                        .into(),
                        false,
                    );
                }
                close(app, then_settings);
            }
            Err(error) => {
                let state = app.global::<WizardState>();
                state.set_saving(false);
                state.set_notice(error.to_string().into());
                state.set_notice_bad(true);
                WIZARD.with(|slot| {
                    if let Some(wizard) = slot.borrow_mut().as_mut() {
                        wizard.saving = false;
                    }
                });
            }
        },
    );
    if !sent {
        // No engine (a test, or the pool not up yet): the sheet still closes.
        close(app, then_settings);
    }
}

/// A save, decided under the borrow and sent after it.
struct SavePlan {
    patch: Value,
    install_vision: bool,
    ids: Vec<String>,
    install_decider: bool,
    skip: bool,
}

// ── Wiring ──────────────────────────────────────────────────────────

fn wire(app: &App) {
    let state = app.global::<WizardState>();

    {
        let weak = app.as_weak();
        state.on_toggle_shoot(move |id| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| {
                let id = id.to_string();
                match wizard.selected.iter().position(|pick| *pick == id) {
                    Some(at) => {
                        wizard.selected.remove(at);
                    }
                    None => wizard.selected.push(id),
                }
            });
        });
    }

    {
        let weak = app.as_weak();
        state.on_pick_default(move |index| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| {
                let ordered = wizard.ordered();
                if let Some(id) = ordered.get(index.max(0) as usize) {
                    wizard.default_id = Some(id.clone());
                }
            });
        });
    }

    {
        let weak = app.as_weak();
        state.on_pick_people(move |id, people| {
            let Some(app) = weak.upgrade() else { return };
            let answer = if people { "around" } else { "none" };
            update(&app, |wizard| {
                wizard
                    .people
                    .insert(id.to_string(), Value::String(answer.into()));
            });
        });
    }

    {
        let weak = app.as_weak();
        state.on_toggle_read(move |key| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| {
                let key = key.to_string();
                let now = wizard.checked(&key);
                wizard.reads.insert(key, Value::Bool(!now));
            });
        });
    }

    {
        let weak = app.as_weak();
        state.on_pick_blur(move |same| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| {
                wizard.blur = if same {
                    wizard.blur.or(Some(DEFAULT_STRICTNESS))
                } else {
                    None
                };
            });
        });
    }

    {
        let weak = app.as_weak();
        state.on_set_strictness(move |level| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| {
                wizard.blur = Some(strictness_id(i64::from(level)))
            });
        });
    }

    {
        let weak = app.as_weak();
        state.on_toggle_moments(move |on| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| wizard.moments_rank = on);
        });
    }

    {
        let weak = app.as_weak();
        state.on_set_size(move |size| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| wizard.size = size.to_string());
        });
    }

    {
        let weak = app.as_weak();
        state.on_toggle_vision(move |on| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| wizard.use_vision = Some(on));
        });
    }

    {
        let weak = app.as_weak();
        state.on_toggle_decider(move |on| {
            let Some(app) = weak.upgrade() else { return };
            update(&app, |wizard| wizard.use_decider = Some(on));
        });
    }

    {
        let weak = app.as_weak();
        state.on_opened(move || {
            let Some(app) = weak.upgrade() else { return };
            opened(&app);
        });
    }

    {
        let weak = app.as_weak();
        state.on_step_picked(move |step| {
            let Some(app) = weak.upgrade() else { return };
            go(&app, |_| step.max(0) as usize);
        });
    }

    {
        let weak = app.as_weak();
        state.on_back(move || {
            let Some(app) = weak.upgrade() else { return };
            back(&app);
        });
    }

    {
        let weak = app.as_weak();
        state.on_next(move || {
            let Some(app) = weak.upgrade() else { return };
            advance(&app);
        });
    }

    {
        let weak = app.as_weak();
        state.on_skip(move || {
            let Some(app) = weak.upgrade() else { return };
            save(&app, true, false);
        });
    }

    {
        let weak = app.as_weak();
        state.on_dismiss(move || {
            let Some(app) = weak.upgrade() else { return };
            dismiss(&app);
        });
    }

    {
        let weak = app.as_weak();
        state.on_open_settings(move || {
            let Some(app) = weak.upgrade() else { return };
            save(&app, false, true);
        });
    }

    {
        // The wizard draws its own plate, so its focus ring's wrap is
        // wired here like the kit sheets' hosts wire theirs.
        let weak = app.as_weak();
        state.on_stepped(move |dir| {
            if let Some(app) = weak.upgrade() {
                crate::dispatch_tab(&app, dir);
            }
        });
    }
}

fn list<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use crate::AppState;
    use slint::platform::{Key, PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model};

    /// The wizard, shown, at `step`, with no engine behind it.
    fn wizard_at(step: usize) -> App {
        let app = window();
        // The shell's wizard slot is what opens the sheet (React's modal).
        app.global::<crate::Shell>().set_sheet_wizard(true);
        install(&app, None, step);
        settle(&app);
        app
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    /// An engine that only records: every command the pool sends lands
    /// here, so a test can say whether completion was saved or not.
    #[derive(Default)]
    struct Recorder {
        calls: std::sync::Mutex<Vec<(String, Value)>>,
    }

    impl crate::bridge::EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            self.calls.lock().unwrap().push((action.to_string(), args));
            if action == "bootstrap" {
                return Ok(json!({ "settings": {} }));
            }
            Ok(Value::Null)
        }
        fn thumb_path(&self, _image: i64) -> Option<std::path::PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<std::path::PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<std::path::PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<std::path::PathBuf> {
            None
        }
        fn review(&self, _job: i64) -> anyhow::Result<conrod_view::review_types::ReviewPayload> {
            Ok(conrod_view::review_types::ReviewPayload::default())
        }
        fn snapshots(&self) -> crate::bridge::Snapshots {
            crate::bridge::Snapshots::default()
        }
    }

    /// The wizard, shown, at `step`, over a recording engine.
    fn wizard_at_engine(step: usize) -> (App, std::sync::Arc<Recorder>) {
        let app = window();
        app.global::<crate::Shell>().set_sheet_wizard(true);
        let recorder = std::sync::Arc::new(Recorder::default());
        let engine: std::sync::Arc<dyn crate::bridge::EngineApi> = recorder.clone();
        let exec = Rc::new(RefCell::new(Some(Exec::new(engine))));
        install(&app, Some(exec), step);
        settle(&app);
        (app, recorder)
    }

    /// Poll the recorder until the pool's `save_settings` lands there.
    /// The recording happens on the pool's worker thread, so it needs no
    /// event loop — unlike the reply, which `Exec` delivers through
    /// `upgrade_in_event_loop` and the no-event-loop testing backend
    /// (`init_no_event_loop`) never runs. That is the pattern the scan
    /// workers' save test uses too: assert on what reached the engine
    /// and on the synchronous UI state, not on the reply's effects.
    fn wait_for_saved_patch(recorder: &Recorder) -> Value {
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            if let Some(patch) = saved_patch(recorder) {
                return patch;
            }
            assert!(
                std::time::Instant::now() < limit,
                "no save_settings reached the engine: {:?}",
                recorder.calls.lock().unwrap()
            );
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }

    /// The first `save_settings` patch the engine was sent, if any.
    fn saved_patch(recorder: &Recorder) -> Option<Value> {
        recorder
            .calls
            .lock()
            .unwrap()
            .iter()
            .find(|(action, _)| action == "save_settings")
            .map(|(_, args)| args.clone())
    }

    fn at(app: &App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    fn click(app: &App, label: &str) {
        let (at, size) = at(app, label).unwrap_or_else(|| panic!("{label} is on the page"));
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed {
                position,
                button: PointerEventButton::Left,
            },
            WindowEvent::PointerReleased {
                position,
                button: PointerEventButton::Left,
            },
        ] {
            app.window().dispatch_event(event);
        }
    }

    fn press(app: &App, key: Key) {
        let text: SharedString = key.into();
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
    }

    fn step(app: &App) -> i32 {
        app.global::<WizardState>().get_step()
    }

    /// `--page wizard` / `--sheet wizard` must actually show the sheet: its
    /// slot sits after the Library page's slot in `app.slint`, or the page's
    /// opaque canvas covers the plate and only the dim backdrop renders
    /// (the L70pre wizard defect). Pin both the layer order and that the
    /// plate's own group is on the window once the sheet is up.
    #[test]
    fn the_wizard_sheet_renders_over_the_library_page() {
        let window = include_str!("../../ui/app.slint");
        let wizard = window
            .find("WizardSheet {")
            .expect("the wizard has its slot in app.slint");
        for page in ["LibraryPage {", "ImportSheet {", "SettingsPage {"] {
            let at = window.find(page).expect("the page has its slot");
            assert!(
                wizard > at,
                "{page} must be drawn before the wizard sheet, or it covers the plate"
            );
        }
        let app = wizard_at(0);
        settle(&app);
        let title = app.global::<WizardState>().get_title().to_string();
        assert!(!title.is_empty(), "step 0 has its heading");
        assert!(
            at(&app, &title).is_some(),
            "the wizard plate ({title:?}) is on the window"
        );
    }

    #[test]
    fn enabled_presets_are_the_registry_default_until_an_override_says_otherwise() {
        let default = enabled_presets(None);
        assert_eq!(default.len(), 14, "13 vehicle presets and Mix");
        assert!(default.contains(&"motorsport"));
        assert!(default.contains(&"mix"));
        assert!(!default.contains(&"portrait"));
        assert!(!default.contains(&"wedding"));
        let mut settings = Settings::new();
        settings.insert(
            "preset_overrides".into(),
            json!({ "motorsport": false, "wedding": true }),
        );
        let some = enabled_presets(Some(&settings));
        assert!(!some.contains(&"motorsport"));
        assert!(some.contains(&"wedding"));
        assert!(
            !some.contains(&"portrait"),
            "a type with no override stays off"
        );
        assert_eq!(some.len(), default.len());
    }

    /// Every control on the first screen says what it is: a screen reader, and
    /// this harness, finds each by its label.
    #[test]
    fn the_wizard_names_every_control_it_draws() {
        use i_slint_backend_testing::{AccessibleRole, ElementRoot};
        use std::ops::ControlFlow;

        let app = wizard_at(0);
        let interactive = [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::RadioButton,
            AccessibleRole::Slider,
            AccessibleRole::Switch,
            AccessibleRole::TextInput,
        ];
        let mut unnamed = Vec::new();
        let mut counted = 0;
        app.root_element().visit_descendants(|element| {
            let Some(role) = element.accessible_role() else {
                return ControlFlow::<()>::Continue(());
            };
            if !interactive.contains(&role) {
                return ControlFlow::Continue(());
            }
            counted += 1;
            if !element
                .accessible_label()
                .is_some_and(|words| !words.trim().is_empty())
            {
                unnamed.push(format!(
                    "{role:?} at {:.0},{:.0}",
                    element.absolute_position().x,
                    element.absolute_position().y
                ));
            }
            ControlFlow::Continue(())
        });
        assert!(counted >= 20, "only {counted} controls on the first screen");
        assert!(unnamed.is_empty(), "controls with no name: {unnamed:#?}");

        // The pieces the spec lists are built, not just named somewhere.
        for label in [
            "Skip setup",
            "Skip this step",
            "Racing",
            "Motorsport",
            "Track days",
            "Mixed",
            "Heavy vehicles",
        ] {
            assert!(at(&app, label).is_some(), "{label} is on the first screen");
        }
        // Only the shoot types the engine offers are drawn: the registry turns
        // the rest off until a reader for them exists.
        assert!(
            at(&app, "Weddings").is_none(),
            "a shoot type with no trained reader is not a chip"
        );
        assert!(
            at(&app, "Landscape").is_none(),
            "a shoot type with no trained reader is not a chip"
        );
    }

    /// Next and Back move through the five screens, and the head follows.
    #[test]
    fn next_and_back_walk_the_five_screens() {
        let app = wizard_at(0);
        assert!(at(&app, "Step 1 of 5").is_some());

        click(&app, "Track days");
        settle(&app);
        click(&app, "Next");
        settle(&app);
        assert_eq!(step(&app), 1);
        assert!(at(&app, "Step 2 of 5").is_some());
        assert!(at(&app, "Back").is_some());

        click(&app, "Back");
        settle(&app);
        assert_eq!(step(&app), 0);
    }

    /// Finding 4: adoption's second touch is `refresh`, not a second
    /// install: the step the photographer is on survives it, and the
    /// handlers the one install wired still answer.
    #[test]
    fn refreshing_after_install_does_not_reset_the_wizard() {
        let app = wizard_at(0);
        click(&app, "Track days");
        settle(&app);
        click(&app, "Next");
        settle(&app);
        assert_eq!(step(&app), 1, "setup: Next reached step 2");
        refresh(&app, None);
        settle(&app);
        assert_eq!(step(&app), 1, "refresh kept the step");
        click(&app, "Back");
        settle(&app);
        assert_eq!(step(&app), 0, "the original handlers still answer");
    }

    /// The stages in the head go straight to their screen, both ways.
    #[test]
    fn a_stage_goes_to_its_screen() {
        let app = wizard_at(0);
        click(&app, "Track days");
        click(&app, &wizard_step_name(3));
        settle(&app);
        assert_eq!(step(&app), 3);
        click(&app, &wizard_step_name(1));
        settle(&app);
        assert_eq!(step(&app), 1);
    }

    /// Both answers to "Who is in your pictures?" can be read and pressed.
    #[test]
    fn the_people_question_shows_both_answers() {
        let app = wizard_at(0);
        click(&app, "Drag racing");
        click(&app, &wizard_step_name(1));
        settle(&app);
        for (answer, people) in [("Vehicles only", false), ("With people", true)] {
            let (_, size) = at(&app, answer).unwrap_or_else(|| panic!("{answer} is up"));
            assert!(size.width > 100.0, "{answer} is {} px wide", size.width);
            click(&app, answer);
            settle(&app);
            assert_eq!(
                app.global::<WizardState>()
                    .get_asks()
                    .row_data(0)
                    .unwrap()
                    .people,
                people
            );
        }
    }

    /// Who is around and what to read is asked about the picks: with none the
    /// second screen is passed over, and says so when it is pressed.
    #[test]
    fn with_no_picks_the_second_screen_is_passed_over() {
        let app = wizard_at(0);
        click(&app, "Skip this step");
        settle(&app);
        assert_eq!(step(&app), 2);
        click(&app, "Back");
        settle(&app);
        assert_eq!(step(&app), 0);
        click(&app, &wizard_step_name(1));
        settle(&app);
        assert!(at(&app, "Pick what you shoot first.").is_some());
        assert!(at(&app, "Number plates").is_none());
        click(&app, "What you shoot");
        settle(&app);
        assert_eq!(step(&app), 0);
    }

    /// The plate and its buttons stand in the same place on every screen.
    #[test]
    fn next_stays_where_it_is() {
        let app = wizard_at(0);
        click(&app, "Track days");
        settle(&app);
        let place = |app: &App, label: &str| {
            let (at, size) = at(app, label).unwrap_or_else(|| panic!("{label} is up"));
            (at.x + size.width, at.y)
        };
        let next = place(&app, "Next");
        for to in 1..4 {
            click(&app, "Next");
            settle(&app);
            assert_eq!(step(&app), to);
            assert_eq!(place(&app, "Next"), next, "on screen {to}");
        }
    }

    /// Enter goes on; Escape dismisses the setup for this session (and
    /// closes the sheet) without saving completion. The engine-backed
    /// tests below pin that no `save_settings` leaves on this path.
    #[test]
    fn enter_advances_and_escape_dismisses() {
        let app = wizard_at(0);
        app.global::<AppState>().set_page("settings".into());
        click(&app, "Track days");
        settle(&app);
        press(&app, Key::Return);
        settle(&app);
        assert_eq!(step(&app), 1, "Enter is Next");

        press(&app, Key::Escape);
        settle(&app);
        assert!(
            !app.global::<crate::Shell>().get_sheet_wizard(),
            "Escape dismisses the setup and puts the sheet down"
        );
        assert_eq!(
            app.global::<AppState>().get_page(),
            "settings",
            "over the page it stood on"
        );
        assert_eq!(step(&app), 0, "the next time starts over");
        assert!(!chip_on(&app, "Track days"), "from what is saved");
    }

    /// Item 5: an accidental Escape must not permanently mark first-run
    /// setup done. A real Escape key press puts the sheet down for this
    /// session, sends no save at all, and a manual relaunch (the slots
    /// Settings and the Library overflow set directly) still opens the
    /// sheet — and Escape dismisses that showing too, still unsaved.
    #[test]
    fn escape_dismisses_without_saving_and_a_manual_relaunch_still_opens() {
        let (app, recorder) = wizard_at_engine(0);
        click(&app, "Track days");
        settle(&app);

        press(&app, Key::Escape);
        settle(&app);
        assert!(
            !app.global::<crate::Shell>().get_sheet_wizard(),
            "Escape puts the sheet down"
        );
        // Give any wrongly-sent save a chance to reach the recorder: had
        // Escape taken the Skip path, `save_settings` would be queued
        // before the sheet could close.
        for _ in 0..20 {
            settle(&app);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert_eq!(
            saved_patch(&recorder),
            None,
            "Escape saved nothing: {:?}",
            recorder.calls.lock().unwrap()
        );
        assert!(
            !app.global::<crate::Shell>().get_sheet_wizard(),
            "the sheet stays down this session (no immediate reopen)"
        );

        // Manual launch preserved: Settings and the Library overflow set
        // the sheet id and its switch directly.
        let shell = app.global::<crate::Shell>();
        shell.set_sheet("wizard".into());
        shell.set_sheet_wizard(true);
        settle(&app);
        assert!(
            shell.get_sheet_wizard(),
            "a manual launch reopens the sheet"
        );
        let title = app.global::<WizardState>().get_title().to_string();
        assert!(at(&app, &title).is_some(), "the plate is back up");

        press(&app, Key::Escape);
        settle(&app);
        assert!(!shell.get_sheet_wizard(), "Escape dismisses it again");
        assert_eq!(saved_patch(&recorder), None, "still nothing saved");
    }

    /// The explicit Skip cross is the deliberate path: it still saves,
    /// marking the kept profile done. The sheet-close on the save reply
    /// runs on the real event loop, which this backend never runs (see
    /// `wait_for_saved_patch`), so what is pinned here is the synchronous
    /// saving state and the patch that reached the engine; the close
    /// itself is pinned by the no-engine last-screen test below.
    #[test]
    fn the_skip_cross_still_marks_setup_done() {
        let (app, recorder) = wizard_at_engine(0);
        click(&app, "Skip setup");
        settle(&app);
        assert!(
            app.global::<WizardState>().get_saving(),
            "the save is in flight, sheet held up for its reply"
        );
        assert!(
            app.global::<crate::Shell>().get_sheet_wizard(),
            "and the sheet stays up until that reply"
        );
        let patch = wait_for_saved_patch(&recorder);
        assert_eq!(
            patch["user_profile"]["done"],
            json!(true),
            "Skip marks setup done: {patch}"
        );
    }

    /// Finish on the last screen still saves completion (the answers,
    /// here none), under the same harness rule as Skip above.
    #[test]
    fn finish_still_saves_completion() {
        let (app, recorder) = wizard_at_engine(4);
        assert!(at(&app, "Finish").is_some(), "no picks: Finish");
        click(&app, "Finish");
        settle(&app);
        assert!(
            app.global::<WizardState>().get_saving(),
            "the save is in flight, sheet held up for its reply"
        );
        let patch = wait_for_saved_patch(&recorder);
        assert_eq!(
            patch["user_profile"]["done"],
            json!(true),
            "Finish marks setup done: {patch}"
        );
    }

    /// Tab past the last control wraps to the first and Shift+Tab before
    /// the first wraps to the last: the wizard is a modal, so its ring
    /// never walks the focus out to the page behind it. The `stepped`
    /// callback is counted instead of dispatched, so the walk itself is
    /// what is under test (the dispatch is `dispatch_tab`'s, covered by
    /// the kit sheets' tests).
    #[test]
    fn tab_and_backtab_wrap_inside_the_wizard() {
        let app = wizard_at(0);
        let stepped = Rc::new(RefCell::new(Vec::new()));
        let got = stepped.clone();
        app.global::<WizardState>()
            .on_stepped(move |dir| got.borrow_mut().push(dir));

        for _ in 0..60 {
            press(&app, Key::Tab);
        }
        settle(&app);
        assert!(
            stepped.borrow().contains(&1),
            "Tab past the tail asked for a wrap to the head: {:?}",
            stepped.borrow()
        );

        let backward = |v: &Vec<i32>| v.iter().filter(|d| **d == -1).count();
        let before = backward(&stepped.borrow());
        for _ in 0..80 {
            press(&app, Key::Backtab);
            if backward(&stepped.borrow()) > before {
                break;
            }
        }
        settle(&app);
        assert!(
            backward(&stepped.borrow()) > before,
            "Shift+Tab at the head asked for a wrap to the tail: {:?}",
            stepped.borrow()
        );
    }

    /// The last screen's button saves and closes; no engine, so nothing is
    /// written, but the sheet's own path is the same one.
    #[test]
    fn the_last_screen_finishes_and_closes() {
        let app = wizard_at(4);
        assert!(at(&app, "Finish").is_some(), "no picks: Finish");
        click(&app, "Finish");
        settle(&app);
        assert!(!app.global::<crate::Shell>().get_sheet_wizard());
    }

    /// A tick and a pick reach the summary: the last screen lists the shoot
    /// type that was chosen and what Conrod will do there.
    #[test]
    fn answers_reach_the_last_screen() {
        let app = wizard_at(0);
        click(&app, "Motorsport");
        settle(&app);
        assert!(
            at(&app, "Save and finish").is_none(),
            "the footer still says Next on the first screen"
        );
        for _ in 0..4 {
            click(&app, "Next");
            settle(&app);
        }
        assert_eq!(step(&app), 4);
        assert!(
            at(&app, "Motorsport").is_some(),
            "the summary names the shoot type"
        );
        assert!(
            at(&app, "Save and finish").is_some(),
            "one pick: the last screen saves"
        );
        assert!(
            at(&app, "New imports start as this").is_some(),
            "the first line is the new-imports default"
        );
    }

    /// The blur screen: "Always the same level" brings the four-stop slider,
    /// and its stop is the profile's word.
    #[test]
    fn the_blur_screen_offers_the_four_levels() {
        let app = wizard_at(2);
        click(&app, "Always the same level");
        settle(&app);
        assert!(
            at(&app, "Strictness").is_some(),
            "the slider is up once a level is asked for"
        );
        click(&app, "Lenient");
        settle(&app);
        let state = app.global::<WizardState>();
        assert_eq!(state.get_strictness(), 3, "Lenient is the fourth stop");
        assert!(at(&app, "Only clearly blurred photos count as soft.").is_some());
    }

    /// The computer screen over the mock engine's own answers: the card, both
    /// sizes, and the two helpers it would download.
    #[test]
    fn the_computer_screen_reads_the_mocks_card_and_sizes() {
        use crate::bridge::{mock::Mock, EngineApi};

        let mock = Mock::new(None, "wizard");
        let settings: Settings =
            serde_json::from_value(mock.call("bootstrap", json!({})).unwrap()["settings"].clone())
                .expect("the mock's settings");
        let status: DeciderStatus =
            serde_json::from_value(mock.call("decider_status", json!({})).unwrap())
                .expect("the mock's card");
        let models = mock.call("models_status", json!({})).unwrap();
        let rows: Vec<ModelInfo> =
            serde_json::from_value(models["rows"].clone()).expect("the mock's rows");
        let sizes: ModelSizes =
            serde_json::from_value(models["sizes"].clone()).expect("the mock's sizes");
        let row = |id: &str| {
            rows.iter()
                .find(|row| row.id.as_deref() == Some(id))
                .cloned()
        };

        let app = window();
        app.global::<crate::Shell>().set_sheet_wizard(true);
        WIZARD.with(|slot| {
            let mut wizard = Wizard::new(3);
            wizard.seed(settings);
            wizard.status = Some(status);
            wizard.sizes = Some(sizes);
            wizard.vision_row = row("builtin-vision");
            wizard.decider_row = row("decider");
            *slot.borrow_mut() = Some(wizard);
        });
        render(&app);
        settle(&app);

        assert!(
            !app.global::<WizardState>().get_checking(),
            "the card answered"
        );
        for label in [
            "NVIDIA GeForce RTX 3070 Ti Laptop GPU",
            "Model size",
            "Best quality (needs about 4.3 GB of video memory)",
            "Smaller and faster (needs about 3.3 GB of video memory)",
            "Recommended for your card",
            "Download the built-in reader",
            "Use the moment judge",
        ] {
            assert!(at(&app, label).is_some(), "{label} is on the screen");
        }
        // Both helpers say what they need, in the model size's own figures.
        let state = app.global::<WizardState>();
        assert!(
            state.get_vision_needs().contains("video memory"),
            "{}",
            state.get_vision_needs()
        );
        assert!(
            state.get_decider_needs().contains("video memory"),
            "{}",
            state.get_decider_needs()
        );
    }

    /// Whether the named shoot-type chip is on, read from the state the
    /// controller filled in.
    fn chip_on(app: &App, label: &str) -> bool {
        use slint::Model as _;
        for group in app.global::<WizardState>().get_groups().iter() {
            let chips = group.chips.clone();
            for chip in chips.iter() {
                if chip.text == label {
                    return chip.on;
                }
            }
        }
        false
    }

    fn pointer(app: &App, x: f32, y: f32) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(x, y),
        });
    }

    fn pointer_press(app: &App, x: f32, y: f32) {
        pointer(app, x, y);
        app.window().dispatch_event(WindowEvent::PointerPressed {
            position: LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        });
    }

    fn pointer_release(app: &App, x: f32, y: f32) {
        app.window().dispatch_event(WindowEvent::PointerReleased {
            position: LogicalPosition::new(x, y),
            button: PointerEventButton::Left,
        });
    }

    /// L73: on Wayland a window move started from the title strip takes the
    /// pointer device away from the surface (xdg-shell: the surface loses the
    /// device focus, with no guarantee it returns), so the button release
    /// never reaches the app. The strip used to be a TouchArea that called
    /// `drag_window()` on the press itself: it grabbed the mouse, the grab
    /// never cleared, and from then on every press anywhere routed to the
    /// strip and dragged the window instead of reaching a control. A lost
    /// release on the strip must therefore leave the next chip click working.
    #[test]
    fn a_lost_release_on_the_title_strip_does_not_steal_later_clicks() {
        let app = wizard_at(0);
        assert!(!chip_on(&app, "Rallies"), "setup: the chip starts off");

        // Press the title strip (the middle of the 40 px strip, away from the
        // window controls) and never release it, as the compositor move grab
        // leaves it.
        pointer_press(&app, 720.0, 20.0);
        settle(&app);

        // The next click, on a chip's centre, toggles the chip.
        click(&app, "Rallies");
        settle(&app);
        assert!(
            chip_on(&app, "Rallies"),
            "a click after the lost release reaches the chip, not the strip's drag"
        );

        // A full press-move-release on the strip (a real drag attempt) also
        // leaves the following click working, and toggles the chip back off.
        pointer_press(&app, 720.0, 20.0);
        pointer(&app, 780.0, 20.0);
        pointer_release(&app, 780.0, 20.0);
        settle(&app);
        click(&app, "Rallies");
        settle(&app);
        assert!(
            !chip_on(&app, "Rallies"),
            "and the click after a strip drag works too"
        );
    }

    /// The wizard is modal: a press on the dim backdrop outside the plate is
    /// absorbed there, not delivered to the page behind the sheet. The
    /// Library header's Import photos button, right of the plate and below
    /// the title strip, stands in for the page behind.
    #[test]
    fn the_wizard_backdrop_absorbs_presses_outside_the_plate() {
        use std::cell::Cell;
        use std::rc::Rc;
        let app = wizard_at(0);
        // The page behind the sheet (the testing window starts on no page).
        app.global::<AppState>().set_page("library".into());
        settle(&app);
        let imports = Rc::new(Cell::new(0i32));
        let counter = imports.clone();
        app.global::<crate::LibraryState>()
            .on_import_photos(move || counter.set(counter.get() + 1));

        // The header button: the right-hand "Import photos", clear of the
        // plate (which ends at x=1040 in the 1440 px testing window).
        let button =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(&app, "Import photos")
                .filter(|element| {
                    let pos = element.absolute_position();
                    pos.x > 1100.0 && pos.y >= 40.0
                })
                .next()
                .expect("the Library header's Import photos button is behind the wizard");
        let pos = button.absolute_position();
        let size = button.size();
        pointer_press(&app, pos.x + size.width / 2.0, pos.y + size.height / 2.0);
        pointer_release(&app, pos.x + size.width / 2.0, pos.y + size.height / 2.0);
        settle(&app);
        assert_eq!(
            imports.get(),
            0,
            "the backdrop press does not reach the page behind the sheet"
        );
        assert!(
            app.global::<crate::Shell>().get_sheet_wizard(),
            "and the sheet stays up"
        );
    }

    /// The settings screen asks the engine, and says so until it answers.
    #[test]
    fn the_computer_screen_waits_for_the_card() {
        let app = wizard_at(3);
        assert!(app.global::<WizardState>().get_checking());
        assert!(
            at(&app, "Checking your graphics card").is_some(),
            "an unanswered card is said, not hidden"
        );
        assert!(
            at(&app, "Finish and open Settings").is_some(),
            "the way to Settings is on the screen"
        );
    }

    /// Opening straight on step 4 before adoption installs the pool must not
    /// spend the one `asked` flag with no command sent: adoption's `refresh`
    /// still asks for the card and the model rows.
    #[test]
    fn adoption_asks_hardware_after_an_install_with_no_pool() {
        let app = wizard_at(3);
        let recorder = std::sync::Arc::new(Recorder::default());
        let engine: std::sync::Arc<dyn crate::bridge::EngineApi> = recorder.clone();
        let exec = Rc::new(RefCell::new(Some(Exec::new(engine))));
        refresh(&app, Some(exec));
        let limit = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let calls = recorder.calls.lock().unwrap();
            let asked_card = calls.iter().any(|(action, _)| action == "decider_status");
            let asked_models = calls.iter().any(|(action, _)| action == "models_status");
            if asked_card && asked_models {
                break;
            }
            assert!(
                std::time::Instant::now() < limit,
                "adoption did not ask the engine: {calls:?}"
            );
            drop(calls);
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    }
}
