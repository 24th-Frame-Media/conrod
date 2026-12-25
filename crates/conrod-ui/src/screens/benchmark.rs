//! The Model benchmark page's controller (`--page benchmark`).
//!
//! The page is a sample of sharp photos with what is on them typed by hand, the
//! vision models of the services that are switched on, a run, and the scores the
//! engine returns. The rules (the run gate, the truth fill, the model ticks, the
//! answers and the bridge payloads) live in `conrod_view::benchmark`; this file
//! keeps the picks, the truth record, the run and the pictures.
//!
//! The truth record goes to `ui-prefs.json` by way of the host: the page
//! publishes it in `BenchmarkState.truth-json`, and the shell's tick stores it.

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use conrod_view::benchmark::{
    self as bench, Answer, BenchItem, ModelSpec, ResultRow, Truth, TruthStore, VlmService,
};
use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::t;

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};
use crate::models::{kept_by, kept_list};
use crate::{
    App, AppState, BenchAnswer, BenchGroup, BenchItemRow, BenchModel, BenchResult, BenchmarkState,
    SettingsState, Shell, Status,
};

/// A card's picture and the one shown large, on their long edge: the close-ups
/// are cut at about the second.
const CARD_PX: u32 = 560;
const LARGE_PX: u32 = 2048;
/// How often a run's progress is read, and a picture whose file was not there
/// yet is asked for again: the mock album paints its files in the background.
const TICK: Duration = Duration::from_millis(250);
/// How many tries a picture gets.
const TRIES: u32 = 12;

/// What the page keeps between events.
#[derive(Default)]
struct Page {
    items: Vec<BenchItem>,
    truth: TruthStore,
    selected: Vec<ModelSpec>,
    groups: Vec<Group>,
    picking: bool,
    running: bool,
    /// The run's progress line, filled by the tick while `running`.
    progress: f32,
    progress_text: String,
    error: String,
    rows: Vec<ResultRow>,
    /// The photos `rows` are about, with what was said of them at the time: the
    /// page may show others by now.
    ran: Vec<BenchItem>,
    ran_truth: TruthStore,
    /// The results row whose answers are open.
    expanded: Option<usize>,
    /// The photo shown large.
    zoom: Option<i64>,
    /// The path whose `describe_image` is in flight.
    asking: Option<String>,
}

/// A service that is switched on, with its models or why there are none.
struct Group {
    service: VlmService,
    models: Vec<String>,
    words: String,
}

impl Group {
    fn new(service: VlmService) -> Group {
        let asks = service.provider == "ollama";
        Group {
            models: bench::initial_models(&service),
            words: if asks {
                bench::asking_server()
            } else {
                String::new()
            },
            service,
        }
    }
}

thread_local! {
    /// The one Benchmark page a window has, for a command pool reply that
    /// lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<BenchCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<BenchCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The page, its engine and its pictures.
struct BenchCtl {
    app: slint::Weak<App>,
    exec: Option<Exec>,
    /// `--mock` seeds a complete page: three picks, their truth, a ticked
    /// model and two result rows, because the browser mock answers
    /// `bench_pick` with null.
    sample: Vec<BenchItem>,
    page: RefCell<Page>,
    images: RefCell<HashMap<i64, slint::Image>>,
    /// The pictures whose files were not there yet, and how often each has been
    /// asked for.
    missing: RefCell<HashMap<i64, u32>>,
    thumbs: Arc<ThumbService>,
    timer: slint::Timer,
}

/// Install the page. `sample` seeds the browser mock's complete benchmark
/// when the engine has no picks; only a `--mock` run asks for it.
#[cfg(test)]
pub fn install(
    app: &App,
    engine: Option<Arc<dyn EngineApi>>,
    sample: bool,
    truth_blob: Option<String>,
) {
    install_adopting(app, engine, sample, truth_blob, None);
}

/// [`install`], reading the settings from the bootstrap the window already
/// holds (`adopt`) instead of asking the engine for it again on the window's
/// thread.
pub fn install_adopting(
    app: &App,
    engine: Option<Arc<dyn EngineApi>>,
    sample: bool,
    truth_blob: Option<String>,
    adopt: Option<&crate::bridge::adoption::Adoption>,
) {
    let settings = adopt
        .map(|adopt| adopt.bootstrap.clone())
        .or_else(|| {
            engine
                .as_ref()
                .and_then(|engine| engine.call("bootstrap", json!({})).ok())
        })
        .and_then(|boot| boot.get("settings").cloned())
        .unwrap_or(Value::Null);
    let mut services = bench::enabled_services(&settings);
    let mut page = Page {
        truth: TruthStore::from_json(truth_blob.as_deref()),
        ..Page::default()
    };
    let sample = if sample {
        sample_items(engine.as_deref())
    } else {
        Vec::new()
    };

    if !sample.is_empty() {
        if services.is_empty() {
            services = vec![VlmService {
                id: "vlm-opencode".into(),
                provider: "opencode".into(),
                model: "glm-5.3-flash".into(),
                host: String::new(),
                enabled: true,
            }];
        }
        // The demo's finished run scores two models, so the Models card
        // lists both of them: without the Ollama server the results table
        // named a model no group offered. Its models arrive through
        // `ollama_models` like a real server's, qwen2.5vl:7b included.
        if !services.iter().any(|service| service.provider == "ollama") {
            services.push(VlmService {
                id: "vlm-ollama".into(),
                provider: "ollama".into(),
                model: "qwen2.5vl:7b".into(),
                host: "http://127.0.0.1:11434".into(),
                enabled: true,
            });
        }
        page.items = sample[..3].to_vec();
        // The demo is deterministic: the sample truth, never a stored record.
        page.truth = sample_truth(&page.items);
        // Every group starts ticked on its first model (an Ollama group's
        // first model is the one its configured name resolves to once the
        // server answers), so the ticked models are the run's two rows.
        page.selected = services
            .iter()
            .flat_map(|service| {
                let first = if service.provider == "ollama" {
                    (!service.model.is_empty()).then(|| service.model.clone())
                } else {
                    bench::initial_models(service).into_iter().next()
                };
                first.map(|model| ModelSpec::new(service.id.clone(), model))
            })
            .collect();
        page.rows = sample_rows(&page.items);
        page.ran = page.items.clone();
        page.ran_truth = page.truth.clone();
    }
    page.groups = services.into_iter().map(Group::new).collect();
    tick_the_only_model(&mut page);

    let settings = ThumbSettings {
        threads: 2,
        ..ThumbSettings::default()
    };
    let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
    // A picture is made into an image on the loop that owns the window; the
    // controller is reached through its installed slot.
    let thumbs = ThumbService::new(settings, colors, move |event| match event {
        ThumbEvent::Ready {
            id,
            px,
            picture,
            pending,
            ..
        } => {
            let _ = slint::invoke_from_event_loop(move || {
                if let Some(ctl) = installed() {
                    ctl.landed(id, px, picture.to_image());
                }
                pending.done();
            });
        }
        ThumbEvent::Failed {
            id,
            px,
            error,
            pending,
            ..
        } => {
            let _ = slint::invoke_from_event_loop(move || {
                eprintln!("Conrod benchmark: picture: {error}");
                pending.done();
                if let Some(ctl) = installed().filter(|_| px == CARD_PX) {
                    ctl.not_there(id);
                }
            });
        }
    });

    let ctl = Rc::new(BenchCtl {
        app: app.as_weak(),
        exec: engine.map(Exec::new),
        sample,
        page: RefCell::new(page),
        images: RefCell::default(),
        missing: RefCell::default(),
        thumbs,
        timer: slint::Timer::default(),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    BenchCtl::wire(&ctl);
    ctl.sync();
    ctl.sync_results();
    ctl.request_pictures();
    // Any other time `shown` asks the servers, when the page is wanted.
    if app.global::<AppState>().get_page() == "benchmark" {
        ctl.ask_servers();
    }
}

/// The page came up: it offers the services that are switched on by now.
pub fn shown() {
    let Some(ctl) = installed() else {
        return;
    };
    let settings = crate::screens::settings::current();
    if let Some(settings) = settings.filter(|_| ctl.sample.is_empty()) {
        ctl.offer(bench::enabled_services(&settings));
    }
    ctl.ask_servers();
}

/// What the engine answered, or its reason on screen.
fn said(app: &App, reply: anyhow::Result<Value>) -> Option<Value> {
    reply
        .map_err(|error| crate::toast(app, &engine_text_str(&error.to_string()), true))
        .ok()
}

impl BenchCtl {
    /// Ask the engine and hand the page its answer. False without an engine.
    fn ask(
        &self,
        action: &str,
        args: Value,
        done: impl FnOnce(&BenchCtl, &App, anyhow::Result<Value>) + Send + 'static,
    ) -> bool {
        let Some(app) = self.app.upgrade() else {
            return false;
        };
        app.global::<BenchmarkState>()
            .set_last_command(action.into());
        let Some(exec) = &self.exec else {
            return false;
        };
        exec.call(&app, action, args, move |app, reply| {
            if let Some(ctl) = installed() {
                done(&ctl, app, reply);
            }
        });
        true
    }

    fn offer(&self, services: Vec<VlmService>) {
        {
            let mut page = self.page.borrow_mut();
            let same = page.groups.iter().map(|group| &group.service).eq(&services);
            if page.running {
                return;
            }
            if !same {
                page.selected
                    .retain(|spec| services.iter().any(|service| service.id == spec.service_id));
                page.groups = services.into_iter().map(Group::new).collect();
            }
            tick_the_only_model(&mut page);
        }
        self.sync();
    }

    /// Ask each Ollama server which vision models it has.
    fn ask_servers(&self) {
        let servers: Vec<VlmService> = self
            .page
            .borrow()
            .groups
            .iter()
            .map(|group| group.service.clone())
            .filter(|service| service.provider == "ollama")
            .collect();
        for service in servers {
            let args = json!({ "host": service.host });
            self.ask("ollama_models", args, move |ctl, _app, reply| {
                let (models, words) = bench::server_models(&reply.unwrap_or_default());
                {
                    let mut page = ctl.page.borrow_mut();
                    let of = page
                        .groups
                        .iter_mut()
                        .find(|group| group.service == service);
                    if let Some(group) = of {
                        group.models = models;
                        group.words = words;
                    }
                    tick_the_only_model(&mut page);
                }
                ctl.sync();
            });
        }
    }

    /// Push the picks, the models and the run into the window's global.
    fn sync(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let page = self.page.borrow();
        let state = app.global::<BenchmarkState>();

        let images = self.images.borrow();
        let items: Vec<BenchItemRow> = page
            .items
            .iter()
            .map(|item| {
                let truth = page.truth.get(&item.path);
                BenchItemRow {
                    image_id: item.image_id as i32,
                    name: bench::file_name(&item.path).into(),
                    thumb: images.get(&item.image_id).cloned().unwrap_or_default(),
                    make: truth.make.into(),
                    model: truth.model.into(),
                    colour: truth.colour.into(),
                    number: truth.number.into(),
                    asking: page.asking.as_deref() == Some(item.path.as_str()),
                }
            })
            .collect();
        // Written in place: every typed letter comes back through here, and the
        // field it was typed in has to stay.
        state.set_items(kept_by(
            state.get_items(),
            items,
            |item| item.image_id,
            |_, _| {},
        ));
        state.set_picking(page.picking);
        state.set_pick_label(bench::pick_label(page.items.len(), page.picking).into());
        state.set_asking(page.asking.is_some());

        let groups: Vec<BenchGroup> = page
            .groups
            .iter()
            .map(|group| {
                let service = &group.service;
                let rows: Vec<BenchModel> = group
                    .models
                    .iter()
                    .map(|model| BenchModel {
                        service_id: service.id.clone().into(),
                        model: model.clone().into(),
                        name: bench::model_name(&service.provider, model).into(),
                        checked: bench::model_selected(&page.selected, &service.id, model),
                    })
                    .collect();
                BenchGroup {
                    title: bench::group_title(service).into(),
                    models: ModelRc::new(VecModel::from(rows)),
                    words: group.words.clone().into(),
                }
            })
            .collect();
        state.set_groups(kept_by(
            state.get_groups(),
            groups,
            |group| group.title.clone(),
            |old, new| new.models = kept_list(old.models, &new.models),
        ));

        let labelled = page.truth.labelled(&page.items).len();
        state.set_run_enabled(bench::can_run(page.selected.len(), labelled, page.running));
        state.set_run_needs(bench::run_needs(page.selected.len(), labelled).into());
        state.set_run_label(bench::run_label(page.running).into());
        state.set_running(page.running);
        state.set_progress(page.progress);
        state.set_progress_text(page.progress_text.clone().into());
        state.set_error(page.error.clone().into());
        state.set_truth_json(
            if page.truth.is_empty() {
                String::new()
            } else {
                page.truth.to_json()
            }
            .into(),
        );
    }

    /// Push the scores and the answers under them.
    fn sync_results(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let page = self.page.borrow();
        let images = self.images.borrow();
        let results: Vec<BenchResult> = page
            .rows
            .iter()
            .enumerate()
            .map(|(at, row)| {
                let answers: Vec<BenchAnswer> = page
                    .ran
                    .iter()
                    .enumerate()
                    .map(|(photo, item)| {
                        let want = page.ran_truth.get(&item.path);
                        let line = bench::answer_line(row.answers.get(photo), &want);
                        let [make, model, colour, number] = line.said.map(SharedString::from);
                        let [make_wanted, model_wanted, colour_wanted, number_wanted] =
                            line.wanted.map(SharedString::from);
                        BenchAnswer {
                            image_id: item.image_id as i32,
                            name: bench::file_name(&item.path).into(),
                            thumb: images.get(&item.image_id).cloned().unwrap_or_default(),
                            failed: line.failed.into(),
                            make,
                            model,
                            colour,
                            number,
                            make_wanted,
                            model_wanted,
                            colour_wanted,
                            number_wanted,
                        }
                    })
                    .collect();
                BenchResult {
                    title: row.title().into(),
                    score: bench::score_text(row.score).into(),
                    secs: bench::secs_text(row.avg_secs).into(),
                    errors: row.errors as i32,
                    expanded: page.expanded == Some(at),
                    answers: ModelRc::new(VecModel::from(answers)),
                }
            })
            .collect();
        let state = app.global::<BenchmarkState>();
        state.set_results(kept_by(
            state.get_results(),
            results,
            |result| result.title.clone(),
            |old, new| new.answers = kept_list(old.answers, &new.answers),
        ));
        state.set_results_for(bench::photos_words(page.ran.len()).into());
    }

    /// Ask for the pictures of every card that has none yet.
    fn request_pictures(&self) {
        let page = self.page.borrow();
        for item in &page.items {
            if !self.images.borrow().contains_key(&item.image_id) {
                self.picture(item, CARD_PX);
            }
        }
    }

    fn picture(&self, item: &BenchItem, px: u32) {
        if !item.thumb.is_empty() {
            let path = PathBuf::from(&item.thumb);
            self.thumbs.request(item.image_id, path, px, VISIBLE, 0);
        }
    }

    fn landed(&self, id: i64, px: u32, image: slint::Image) {
        if px == LARGE_PX {
            if let (Some(app), true) = (self.app.upgrade(), self.page.borrow().zoom == Some(id)) {
                app.global::<BenchmarkState>().set_zoom_image(image);
            }
            return;
        }
        self.missing.borrow_mut().remove(&id);
        self.images.borrow_mut().insert(id, image);
        self.sync();
        self.sync_results();
    }

    fn not_there(&self, id: i64) {
        let mut missing = self.missing.borrow_mut();
        let tries = missing.entry(id).or_insert(0);
        *tries += 1;
        if *tries >= TRIES {
            missing.remove(&id);
        }
        drop(missing);
        self.watch();
    }

    /// Tick while there is something to wait for.
    fn watch(&self) {
        if !self.timer.running() {
            self.timer.start(slint::TimerMode::Repeated, TICK, || {
                if let Some(ctl) = installed() {
                    ctl.tick();
                }
            });
        }
    }

    fn tick(&self) {
        let waiting = !self.missing.borrow().is_empty();
        if waiting {
            self.request_pictures();
        }
        if self.page.borrow().running {
            self.tick_progress();
        } else if !waiting {
            self.timer.stop();
        }
    }

    /// The running run's progress line: the engine's "Benchmarking models" task
    /// while it is running, `Starting…` before it.
    fn tick_progress(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let task = app.global::<Status>().get_tasks().iter().find(|task| {
            task.label.as_str() == "Benchmarking models" && task.state.as_str() == "running"
        });
        let (done, total, detail) = task
            .map(|task| (task.done as i64, task.total as i64, task.detail.to_string()))
            .unwrap_or_default();
        {
            let mut page = self.page.borrow_mut();
            page.progress = bench::progress_fraction(done, total);
            page.progress_text = bench::progress_text(&detail);
        }
        self.sync();
    }

    /// A new sample of sharp photos.
    fn pick(&self) {
        if self.page.borrow().picking {
            return;
        }
        let asked = self.ask("bench_pick", json!({}), |ctl, app, reply| {
            let picked = said(app, reply).map(|value| bench::items_from_json(&value));
            {
                let mut page = ctl.page.borrow_mut();
                page.picking = false;
                match picked {
                    Some(picked) if !picked.is_empty() => page.items = picked,
                    // The browser mock answers null: a demo still shows its sample.
                    Some(_) if !ctl.sample.is_empty() => page.items = ctl.sample.clone(),
                    Some(_) => crate::toast(app, &bench::no_photo_toast(), true),
                    None => {}
                }
            }
            ctl.sync();
            ctl.request_pictures();
        });
        if asked {
            self.page.borrow_mut().picking = true;
            self.sync();
        }
    }

    /// Another photo in the place of one.
    fn repick(&self, index: usize) {
        let shown: Vec<i64> = {
            let page = self.page.borrow();
            page.items.iter().map(|item| item.image_id).collect()
        };
        let Some(old) = shown.get(index).copied() else {
            return;
        };
        let args = json!({ "count": 1, "without": shown });
        self.ask("bench_pick", args, move |ctl, app, reply| {
            let Some(reply) = said(app, reply) else {
                return;
            };
            let mut fresh = bench::items_from_json(&reply);
            fresh.extend(ctl.sample.clone());
            fresh.retain(|item| !shown.contains(&item.image_id));
            let Some(fresh) = fresh.into_iter().next() else {
                crate::toast(app, &bench::no_other_photo_toast(), true);
                return;
            };
            {
                let mut page = ctl.page.borrow_mut();
                let place = page.items.iter_mut().find(|item| item.image_id == old);
                if let Some(place) = place {
                    *place = fresh;
                }
            }
            ctl.sync();
            ctl.request_pictures();
        });
    }

    /// Fill one card's blanks with what the naming model reads.
    fn fill(&self, index: usize) {
        let path = {
            let page = self.page.borrow();
            page.items.get(index).map(|item| item.path.clone())
        };
        let Some(path) = path else {
            return;
        };
        let of = path.clone();
        let asked = self.ask(
            "describe_image",
            json!({ "path": path }),
            move |ctl, app, reply| {
                {
                    let mut page = ctl.page.borrow_mut();
                    page.asking = None;
                    if let Some(value) = said(app, reply) {
                        let got = Truth::from_json(&value);
                        let filled = bench::fill_blanks(&page.truth.get(&of), &got);
                        page.truth.set(&of, filled);
                    }
                }
                ctl.sync();
            },
        );
        if asked {
            self.page.borrow_mut().asking = Some(path);
            self.sync();
        }
    }

    /// One truth field typed in.
    fn truth_edited(&self, index: usize, field: &str, words: &str) {
        {
            let mut page = self.page.borrow_mut();
            let Some(path) = page.items.get(index).map(|item| item.path.clone()) else {
                return;
            };
            page.truth.set_field(&path, field, words);
        }
        self.sync();
    }

    fn model_toggled(&self, service_id: &str, model: &str) {
        bench::toggle_model(
            &mut self.page.borrow_mut().selected,
            ModelSpec::new(service_id, model),
        );
        self.sync();
    }

    fn run(&self) {
        let (items, truth, models) = {
            let page = self.page.borrow();
            let items = page.truth.labelled(&page.items);
            if !bench::can_run(page.selected.len(), items.len(), page.running) {
                return;
            }
            (items, page.truth.clone(), bench::run_models(&page.selected))
        };
        let args = json!({ "items": bench::run_items(&items, &truth), "models": models });
        let asked = self.ask("bench_run", args, move |ctl, app, reply| {
            {
                let mut page = ctl.page.borrow_mut();
                page.running = false;
                match reply {
                    Ok(value) => {
                        page.rows = bench::rows_from_json(&value);
                        // The browser mock answers null.
                        if page.rows.is_empty() && !ctl.sample.is_empty() {
                            page.rows = sample_rows(&items);
                        }
                        page.ran = items;
                        page.ran_truth = truth;
                        page.expanded = None;
                    }
                    Err(error) => page.error = engine_text_str(&error.to_string()),
                }
            }
            ctl.sync();
            ctl.sync_results();
            if app.global::<AppState>().get_page() != "benchmark" {
                let open = t("Open", None, None);
                crate::toast_offer(app, &bench::complete_toast(), &open, |app| {
                    app.global::<Shell>().invoke_set_page("benchmark".into());
                });
            }
        });
        if asked {
            {
                let mut page = self.page.borrow_mut();
                page.running = true;
                page.error.clear();
                page.progress = 0.0;
                page.progress_text = bench::progress_text("");
            }
            self.sync();
            self.watch();
        }
    }

    /// Show a model's answers, or put them away.
    fn expand(&self, index: usize) {
        {
            let mut page = self.page.borrow_mut();
            page.expanded = (page.expanded != Some(index)).then_some(index);
        }
        self.sync_results();
    }

    /// Show a photo large.
    fn zoom(&self, id: i64) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let item = {
            let page = self.page.borrow();
            let mut known = page.items.iter().chain(&page.ran);
            known.find(|item| item.image_id == id).cloned()
        };
        let Some(item) = item else {
            return;
        };
        self.page.borrow_mut().zoom = Some(id);
        // The card's picture, until the large one is there.
        let small = self.images.borrow().get(&id).cloned().unwrap_or_default();
        let state = app.global::<BenchmarkState>();
        state.set_zoom_image(small);
        state.set_zoom_open(true);
        self.picture(&item, LARGE_PX);
    }

    fn close_zoom(&self) {
        self.page.borrow_mut().zoom = None;
        if let Some(app) = self.app.upgrade() {
            let state = app.global::<BenchmarkState>();
            state.set_zoom_open(false);
            state.set_zoom_image(slint::Image::default());
        }
    }

    fn wire(ctl: &Rc<BenchCtl>) {
        let app = ctl.app.upgrade().expect("the window is open");
        let state = app.global::<BenchmarkState>();
        let place = |index: i32| index.max(0) as usize;

        {
            let app = ctl.app.clone();
            state.on_back(move || {
                if let Some(app) = app.upgrade() {
                    app.global::<Shell>().invoke_set_page("settings".into());
                }
            });
        }
        {
            let app = ctl.app.clone();
            state.on_open_services(move || {
                if let Some(app) = app.upgrade() {
                    app.global::<SettingsState>()
                        .invoke_pick("photo-reading".into());
                    app.global::<Shell>().invoke_set_page("settings".into());
                }
            });
        }
        {
            let ctl = ctl.clone();
            state.on_pick(move || ctl.pick());
        }
        {
            let ctl = ctl.clone();
            state.on_repick(move |index| ctl.repick(place(index)));
        }
        {
            let ctl = ctl.clone();
            state.on_fill(move |index| ctl.fill(place(index)));
        }
        {
            let ctl = ctl.clone();
            state.on_truth_edited(move |index, field, words| {
                ctl.truth_edited(place(index), field.as_str(), words.as_str());
            });
        }
        {
            let ctl = ctl.clone();
            state.on_model_toggled(move |service_id, model| {
                ctl.model_toggled(service_id.as_str(), model.as_str());
            });
        }
        {
            let ctl = ctl.clone();
            state.on_run(move || ctl.run());
        }
        {
            let ctl = ctl.clone();
            state.on_expand(move |index| ctl.expand(place(index)));
        }
        {
            let ctl = ctl.clone();
            state.on_zoom(move |id| ctl.zoom(id.into()));
        }
        {
            let ctl = ctl.clone();
            state.on_close_zoom(move || ctl.close_zoom());
        }
    }
}

/// With one model there is nothing to choose.
fn tick_the_only_model(page: &mut Page) {
    let mut all = page.groups.iter().flat_map(|group| {
        group
            .models
            .iter()
            .map(move |model| (&group.service.id, model))
    });
    if let (true, Some((id, model)), None) = (page.selected.is_empty(), all.next(), all.next()) {
        page.selected = vec![ModelSpec::new(id, model)];
    }
}

/// `--mock`'s four invented picks, one more than the page shows so a repick
/// finds a fresh photo. The frame ids are the mock album's own, so there are
/// files to decode.
fn sample_items(engine: Option<&dyn EngineApi>) -> Vec<BenchItem> {
    (1000..1004)
        .map(|id| BenchItem {
            image_id: id,
            path: format!(
                "/home/photographer/Pictures/2026/10/{}/{}{}.CR3",
                crate::bridge::mock::FIXTURE_ALBUM_CHALLENGE,
                crate::bridge::mock::FIXTURE_FRAME_PREFIX,
                4200 + (id - 1000)
            ),
            // Its first car is detection 5000 and up.
            thumb: engine
                .and_then(|engine| engine.crop_path(id + 4000))
                .map(|path| path.to_string_lossy().into_owned())
                .unwrap_or_default(),
            sharp: true,
        })
        .collect()
}

/// The truth the mock cards start with, matching the sample album's cars.
fn sample_truth(items: &[BenchItem]) -> TruthStore {
    let cars = [
        ("Ford", "Mustang GT", "red", "17"),
        ("Chevrolet", "Camaro ZL1", "dodgerblue", "88"),
        ("Toyota", "GR Supra", "white", "5"),
    ];
    let mut store = TruthStore::default();
    for (item, (make, model, colour, number)) in items.iter().zip(cars) {
        store.set(
            &item.path,
            Truth {
                make: make.into(),
                model: model.into(),
                colour: colour.into(),
                number: number.into(),
            },
        );
    }
    store
}

/// A finished run for the demo: the first model has one field wrong, the second
/// could not read one photo.
fn sample_rows(items: &[BenchItem]) -> Vec<ResultRow> {
    let truth = sample_truth(items);
    let right: Vec<Answer> = items
        .iter()
        .map(|item| Answer::Fields(truth.get(&item.path)))
        .collect();
    let mut wrong = right.clone();
    if let Some(Answer::Fields(fields)) = wrong.get_mut(1) {
        fields.model = "Camaro".into();
    }
    let mut failed = right;
    if let Some(answer) = failed.get_mut(2) {
        *answer = Answer::Error("the model timed out".into());
    }
    let row = |service: &str, model: &str, score, avg_secs, errors, answers| ResultRow {
        service_id: format!("vlm-{service}"),
        provider: service.into(),
        model: model.into(),
        score,
        sharp_score: score,
        blurry_score: 0.0,
        avg_secs,
        errors,
        answers,
    };
    vec![
        row("opencode", "glm-5.3-flash", 11.0 / 12.0, 2.4, 0, wrong),
        row("ollama", "qwen2.5vl:7b", 2.0 / 3.0, 3.1, 1, failed),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    /// The page, shown, with the demo's three picks or nothing.
    fn page(sample: bool) -> App {
        let app = window();
        app.window().set_size(LogicalSize::new(1440.0, 920.0));
        app.global::<AppState>().set_page("benchmark".into());
        install(&app, None, sample, None);
        settle(&app);
        app
    }

    fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    fn at(app: &App, label: &str) -> Option<(LogicalPosition, LogicalSize)> {
        settle(app);
        let found =
            i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, label).next()?;
        Some((found.absolute_position(), found.size()))
    }

    fn click(app: &App, x: f32, y: f32) {
        let position = LogicalPosition::new(x, y);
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

    fn click_label(app: &App, label: &str) {
        let (at, size) = at(app, label).unwrap_or_else(|| panic!("no control named {label}"));
        click(app, at.x + size.width / 2.0, at.y + size.height / 2.0);
        settle(app);
    }

    /// Every control the page draws is named for a screen reader.
    #[test]
    fn every_control_on_the_page_is_named() {
        let app = page(true);
        for label in [
            "Back to Settings",
            "Pick other photos",
            "IMG_4200.CR3",
            "Another photo",
            "Fill in",
            "Make",
            "Model",
            "Colour",
            "Race number",
            "glm-5.3-flash",
            "Run benchmark",
            "glm-5.3-flash · OpenCode 92%",
        ] {
            assert!(at(&app, label).is_some(), "no control named {label}");
        }
    }

    /// The demo state (`--mock`): three picks with the sample album's truth,
    /// one ticked model, and two result rows.
    #[test]
    fn the_page_opens_on_the_mock_sample() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        assert_eq!(state.get_items().row_count(), 3);
        assert_eq!(state.get_pick_label(), "Pick other photos");
        assert!(state.get_run_enabled());
        assert_eq!(state.get_run_label(), "Run benchmark");

        let first = state.get_items().row_data(0).unwrap();
        assert_eq!(first.make.as_str(), "Ford");
        assert_eq!(first.model.as_str(), "Mustang GT");
        assert_eq!(first.colour.as_str(), "red");
        assert_eq!(first.number.as_str(), "17");
        assert!(!first.asking);

        // Both models the demo run scored are listed: the cloud group and
        // the Ollama server (its models arrive via `ollama_models`; with no
        // engine here the group is still empty).
        assert_eq!(state.get_groups().row_count(), 2);
        let group = state.get_groups().row_data(0).unwrap();
        assert_eq!(group.title.as_str(), "OpenCode");
        assert_eq!(group.models.row_count(), 1);
        assert!(group.models.row_data(0).unwrap().checked);
        let local = state.get_groups().row_data(1).unwrap();
        assert_eq!(local.title.as_str(), "Local Ollama · 127.0.0.1:11434");
        assert_eq!(local.words, "Asking the server…");
        assert_eq!(local.models.row_count(), 0);

        assert_eq!(state.get_results().row_count(), 2);
        let row = state.get_results().row_data(0).unwrap();
        assert_eq!(row.title.as_str(), "glm-5.3-flash · OpenCode");
        assert_eq!(row.score.as_str(), "92%");
        assert_eq!(row.secs.as_str(), "2.4");
        assert_eq!(row.errors, 0);
        assert!(!row.expanded);
        assert!(state.get_truth_json().as_str().contains("Mustang GT"));
    }

    /// `Benchmark.tsx:129-135`: the run needs truth and a ticked model; the
    /// page follows both edits.
    #[test]
    fn the_truth_and_the_model_tick_gate_the_run() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        assert!(state.get_run_enabled());

        // Clear every field of every card.
        for index in 0..3 {
            for field in ["make", "model", "colour", "number"] {
                state.invoke_truth_edited(index, field.into(), "".into());
            }
        }
        assert!(!state.get_run_enabled());
        assert_eq!(state.get_run_needs(), "Say what is on at least one photo.");

        state.invoke_truth_edited(0, "make".into(), "Ford".into());
        assert!(state.get_run_enabled());

        // Untick the cloud model: the demo's Ollama model stays ticked, so
        // the run is still offered; unticking matters only with none left.
        click_label(&app, "glm-5.3-flash");
        assert!(state.get_run_enabled(), "the Ollama model is still ticked");
        assert!(
            !state
                .get_groups()
                .row_data(0)
                .unwrap()
                .models
                .row_data(0)
                .unwrap()
                .checked
        );
        click_label(&app, "glm-5.3-flash");
        assert!(
            state
                .get_groups()
                .row_data(0)
                .unwrap()
                .models
                .row_data(0)
                .unwrap()
                .checked
        );
        assert!(state.get_run_enabled());
    }

    /// `Benchmark.tsx:122-127`: a field typed in is kept per image; a number
    /// keeps its letters.
    #[test]
    fn a_truth_field_saves_and_a_number_keeps_its_letters() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        state.invoke_truth_edited(0, "number".into(), "C151".into());
        assert_eq!(
            state.get_items().row_data(0).unwrap().number.as_str(),
            "C151"
        );
        state.invoke_truth_edited(0, "make".into(), "  ".into());
        assert_eq!(state.get_items().row_data(0).unwrap().make.as_str(), "  ");
        assert!(state.get_truth_json().as_str().contains("C151"));
    }

    #[test]
    fn a_word_is_typed_into_a_truth_field_in_one_go() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        state.invoke_truth_edited(0, "make".into(), "".into());
        click_label(&app, "Make");
        for letter in "Alfa Romeo".chars() {
            let text = slint::SharedString::from(letter);
            app.window()
                .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window()
                .dispatch_event(WindowEvent::KeyReleased { text });
            settle(&app);
        }
        assert_eq!(state.get_items().row_data(0).unwrap().make, "Alfa Romeo");
    }

    /// A press on a model opens its answers: a wrong one stands over the right
    /// one, and a photo without an answer says why. They are about the photos of
    /// the run and what was said of them then, whatever the page shows by now.
    #[test]
    fn a_result_row_opens_its_answers() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        assert!(!state.get_results().row_data(0).unwrap().expanded);
        click_label(&app, "glm-5.3-flash · OpenCode 92%");
        let row = state.get_results().row_data(0).unwrap();
        assert!(row.expanded);
        assert_eq!(row.answers.row_count(), 3);
        assert_eq!(row.answers.row_data(0).unwrap().make, "Ford");
        let second = row.answers.row_data(1).unwrap();
        assert_eq!(second.name, "IMG_4201.CR3");
        assert_eq!(second.model, "Camaro");
        assert_eq!(second.model_wanted, "Camaro ZL1");
        assert_eq!(second.make_wanted, "");

        state.invoke_truth_edited(1, "model".into(), "Corvette".into());
        installed().unwrap().page.borrow_mut().items.remove(1);
        state.invoke_expand(1);
        let row = state.get_results().row_data(1).unwrap();
        assert!(row.expanded && !state.get_results().row_data(0).unwrap().expanded);
        assert_eq!(row.answers.row_count(), 3);
        assert_eq!(row.answers.row_data(1).unwrap().model, "Camaro ZL1");
        assert_eq!(row.answers.row_data(1).unwrap().model_wanted, "");
        assert_eq!(
            row.answers.row_data(2).unwrap().failed,
            "the model timed out"
        );

        state.invoke_expand(1);
        assert!(!state.get_results().row_data(1).unwrap().expanded);
    }

    #[test]
    fn a_photo_is_shown_large_until_escape() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        state.invoke_zoom(1000);
        assert!(state.get_zoom_open());
        settle(&app);
        slint::platform::update_timers_and_animations();
        let text = slint::SharedString::from(slint::platform::Key::Escape);
        app.window()
            .dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        app.window()
            .dispatch_event(WindowEvent::KeyReleased { text });
        assert!(!state.get_zoom_open());
        state.invoke_zoom(77);
        assert!(!state.get_zoom_open(), "a photo the page does not know");
    }

    /// `Benchmark.tsx:89-153`: the pick button, a card's repick, the fill and
    /// the run ask the bridge for their work.
    #[test]
    fn the_pick_and_fill_buttons_ask_the_bridge() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        click_label(&app, "Pick other photos");
        assert_eq!(state.get_last_command(), "bench_pick");
        click_label(&app, "Another photo");
        assert_eq!(state.get_last_command(), "bench_pick");
        click_label(&app, "Fill in");
        assert_eq!(state.get_last_command(), "describe_image");
        click_label(&app, "Run benchmark");
        assert_eq!(state.get_last_command(), "bench_run");
    }

    fn fill_button(app: &App) -> i_slint_backend_testing::ElementHandle {
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(app, "Fill in")
            .next()
            .expect("a fill button")
    }

    /// `Benchmark.tsx:179-181`: while one card asks the model, every fill
    /// button waits, not only the asking card's.
    #[test]
    fn one_asking_card_waits_the_whole_fill_row() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        assert_eq!(fill_button(&app).accessible_enabled(), Some(true));
        state.set_asking(true);
        settle(&app);
        assert_eq!(fill_button(&app).accessible_enabled(), Some(false));
    }

    /// Without a service there is nothing to compare, and the page says where
    /// they are. With one it begins with the photos.
    #[test]
    fn an_empty_page_says_what_comes_first() {
        let app = page(false);
        let state = app.global::<BenchmarkState>();
        assert_eq!(state.get_items().row_count(), 0);
        assert!(!state.get_run_enabled());
        assert!(at(&app, "Run benchmark").is_none());
        assert!(at(&app, "Open AI models").is_some());
        assert!(at(&app, "Pick photos").is_none());

        installed().unwrap().offer(vec![VlmService {
            id: "cloud".into(),
            provider: "gemini".into(),
            model: "flash".into(),
            host: String::new(),
            enabled: true,
        }]);
        assert!(at(&app, "Open AI models").is_none());
        // The only model there is.
        assert!(
            state
                .get_groups()
                .row_data(0)
                .unwrap()
                .models
                .row_data(0)
                .unwrap()
                .checked
        );
        click_label(&app, "Pick photos");
        assert_eq!(state.get_last_command(), "bench_pick");
    }
}
