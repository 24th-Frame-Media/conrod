//! The Benchmark page's controller (`--page benchmark`), split lane L50b.
//!
//! The page is a sharp-photo sample with the truth marked by hand, one group
//! of vision models per enabled server, a run, and the score table the engine
//! returns. React's `screens/Benchmark.tsx` is the behaviour reference; the
//! rules themselves (the run gate, the truth fill, the model ticks, the result
//! cells and the bridge payloads) live in `conrod_view::benchmark`, and this
//! file keeps the picks, the truth record, the run and the pictures.
//!
//! The bridge commands are the ones the React page called: `bench_pick`,
//! `bench_run`, `describe_image` and `ollama_models`. The truth record React
//! kept in `localStorage` under `conrod.bench.truth` is mirrored to
//! `ui-prefs.json` by the host (the L50 doc's gap): the page publishes its
//! record in `BenchmarkState.truth-json` and the 250 ms tick stores it.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, VecModel};

use conrod_view::benchmark::{
    self as bench, Answer, BenchItem, ModelSpec, ResultRow, Truth, TruthStore, VlmService,
};

use crate::bridge::exec::Exec;
use crate::bridge::EngineApi;
use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::preview::{PreviewService, PreviewSettings};
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};
use crate::models::{kept_by, kept_list};
use crate::{
    App, BenchAnswer, BenchGroup, BenchItemRow, BenchModel, BenchResult, BenchmarkState, Shell,
    Status,
};

/// The width a sample card asks its thumbnail for: React's 220 px card, at
/// the mock library's 320 px thumbnail.
const THUMB_PX: u32 = 320;
/// How often the run's progress line looks at the engine's task hub.
const TICK: Duration = Duration::from_millis(250);
/// How long a thumbnail waits for its file to appear before its card stays
/// blank: the mock album paints its JPEGs in the background, and the grid
/// retries the same way (`grid_ctl.rs`).
const THUMB_RETRY: Duration = Duration::from_millis(250);
/// How many tries a thumbnail gets.
const THUMB_TRIES: u32 = 12;

/// What the page keeps between events.
struct Page {
    items: Vec<BenchItem>,
    truth: TruthStore,
    selected: Vec<ModelSpec>,
    /// The enabled vision services from settings, in their own order.
    services: Vec<VlmService>,
    /// Each service's models, by the service's place in `services`.
    models: Vec<Vec<String>>,
    picking: bool,
    running: bool,
    /// The run's progress line, filled by the tick while `running`.
    progress: f32,
    progress_text: String,
    error: String,
    rows: Vec<ResultRow>,
    /// The results row whose answers are open (`expanded` in React).
    expanded: Option<usize>,
    /// The sample card the zoom overlay shows.
    zoom: Option<usize>,
    /// The picture in the overlay: the thumbnail until the preview lands.
    zoom_image: Option<slint::Image>,
    /// The path whose `describe_image` is in flight (`asking`).
    asking: Option<String>,
}

thread_local! {
    /// The one Benchmark page a window has, for a command pool reply that
    /// lands on the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<BenchCtl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<BenchCtl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// The page, its engine and its image services.
struct BenchCtl {
    app: slint::Weak<App>,
    exec: Option<Exec>,
    engine: Option<Arc<dyn EngineApi>>,
    /// `--mock` seeds a complete page: three picks, their truth, a ticked
    /// model and two result rows, because the browser mock answers
    /// `bench_pick` with null.
    sample: bool,
    page: RefCell<Page>,
    images: Rc<RefCell<HashMap<i64, slint::Image>>>,
    /// The thumbnails asked for already.
    asked: RefCell<HashSet<i64>>,
    /// Failed thumbnail asks and their counts, for the retry.
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
    _thumbs: Arc<ThumbService>,
    preview: Arc<PreviewService>,
    timer: slint::Timer,
    /// The preview request's epoch: a picture from an older zoom is dropped.
    zoom_epoch: Cell<u64>,
}

/// Install the page. `sample` seeds the browser mock's complete benchmark
/// when the engine has no picks; only a `--mock` run asks for it.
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
    let mut truth = TruthStore::from_json(truth_blob.as_deref());
    let mut items: Vec<BenchItem> = Vec::new();
    let mut rows: Vec<ResultRow> = Vec::new();
    let mut selected: Vec<ModelSpec> = Vec::new();

    if sample {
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
        let all = sample_items();
        items = all.iter().take(3).cloned().collect();
        // The demo is deterministic: the sample truth, never a stored record.
        truth = sample_truth(&items);
        // Every group starts ticked on its first model (an Ollama group's
        // first model is the one its configured name resolves to once the
        // server answers), so the ticked models are the run's two rows.
        selected = services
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
        rows = sample_rows(&items);
    }

    let models: Vec<Vec<String>> = services
        .iter()
        .map(|service| bench::initial_models(service))
        .collect();

    let images: Rc<RefCell<HashMap<i64, slint::Image>>> = Rc::new(RefCell::new(HashMap::new()));
    let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
    let thumbs = ThumbService::new(ThumbSettings::default(), colors.clone(), move |event| {
        match event {
            ThumbEvent::Ready {
                id,
                picture,
                pending,
                ..
            } => {
                // The picture is made into an image on the loop that owns the
                // window; the controller's own map is reached through its
                // installed slot.
                let _ = slint::invoke_from_event_loop(move || {
                    if let Some(ctl) = installed() {
                        ctl.tries.borrow_mut().remove(&id);
                        ctl.retry_at.borrow_mut().remove(&id);
                        ctl.images.borrow_mut().insert(id, picture.to_image());
                        ctl.sync();
                    }
                    pending.done();
                });
            }
            ThumbEvent::Failed {
                id, error, pending, ..
            } => {
                let _ = slint::invoke_from_event_loop(move || {
                    eprintln!("Conrod benchmark: thumbnail: {error}");
                    pending.done();
                    if let Some(ctl) = installed() {
                        ctl.thumb_failed(id);
                    }
                });
            }
        }
    });

    let resolver = engine.clone();
    let preview = PreviewService::new(
        move |id| resolver.as_ref().and_then(|engine| engine.preview_path(id)),
        PreviewSettings::default(),
        colors,
    );

    let ctl = Rc::new(BenchCtl {
        app: app.as_weak(),
        exec: engine.clone().map(Exec::new),
        engine,
        sample,
        page: RefCell::new(Page {
            items,
            truth,
            selected,
            services,
            models,
            picking: false,
            running: false,
            progress: 0.0,
            progress_text: String::new(),
            error: String::new(),
            rows,
            expanded: None,
            zoom: None,
            zoom_image: None,
            asking: None,
        }),
        images,
        asked: RefCell::new(HashSet::new()),
        tries: RefCell::new(HashMap::new()),
        retry_at: RefCell::new(HashMap::new()),
        _thumbs: thumbs,
        preview,
        timer: slint::Timer::default(),
        zoom_epoch: Cell::new(0),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    BenchCtl::wire(&ctl);
    ctl.sync();
    ctl.request_thumbs();
    ctl.resolve_ollama();
    ctl.start_timer();
}

impl BenchCtl {
    /// Push the state into the window's globals: every string, every card and
    /// every result row.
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
                    path: item.path.clone().into(),
                    thumb: images.get(&item.image_id).cloned().unwrap_or_default(),
                    sharp: item.sharp,
                    make: truth.make.into(),
                    model: truth.model.into(),
                    colour: truth.colour.into(),
                    number: truth.number.into(),
                    asking: page.asking.as_deref() == Some(item.path.as_str()),
                }
            })
            .collect();
        let has_items = !items.is_empty();
        // Written in place: every typed letter comes back through here, and the
        // field it was typed in has to stay.
        state.set_items(kept_by(
            state.get_items(),
            items,
            |item| (item.image_id, item.path.clone()),
            |_, _| {},
        ));
        state.set_has_items(has_items);
        state.set_picking(page.picking);
        state.set_pick_label(bench::pick_label(page.items.len(), page.picking).into());
        state.set_asking(page.asking.is_some());

        let groups: Vec<BenchGroup> = page
            .services
            .iter()
            .zip(page.models.iter())
            .map(|(service, models)| {
                let rows: Vec<BenchModel> = models
                    .iter()
                    .map(|model| BenchModel {
                        service_id: service.id.clone().into(),
                        model: model.clone().into(),
                        checked: bench::model_selected(&page.selected, &service.id, model),
                    })
                    .collect();
                BenchGroup {
                    title: bench::group_title(service).into(),
                    models: ModelRc::new(VecModel::from(rows)),
                    empty_text: if models.is_empty() {
                        bench::no_vision_models().into()
                    } else {
                        Default::default()
                    },
                }
            })
            .collect();
        state.set_groups(kept_by(
            state.get_groups(),
            groups,
            |group| group.title.clone(),
            |old, new| new.models = kept_list(old.models, &new.models),
        ));
        state.set_no_providers(bench::no_vision_providers().into());

        let has_truth = page.truth.has_truth(&page.items);
        state.set_run_enabled(bench::can_run(
            page.selected.len(),
            page.items.len(),
            has_truth,
            page.running,
        ));
        state.set_run_label(bench::run_label(page.running).into());
        state.set_running(page.running);
        state.set_progress_visible(page.running);
        state.set_progress(page.progress);
        state.set_progress_text(page.progress_text.clone().into());
        state.set_error(page.error.clone().into());

        let results: Vec<BenchResult> = page
            .rows
            .iter()
            .enumerate()
            .map(|(index, row)| {
                let answers: Vec<BenchAnswer> = page
                    .items
                    .iter()
                    .enumerate()
                    .map(|(at, item)| {
                        let answer = row
                            .answers
                            .get(at)
                            .cloned()
                            .unwrap_or(Answer::Fields(Truth::default()));
                        let want = page.truth.get(&item.path);
                        let cell = |field: &str| {
                            let words = bench::answer_text(&answer, field);
                            if words.is_empty() {
                                "-".to_string()
                            } else {
                                words
                            }
                        };
                        BenchAnswer {
                            image: bench::file_name(&item.path).into(),
                            make: cell("make").into(),
                            model: cell("model").into(),
                            colour: cell("colour").into(),
                            number: cell("number").into(),
                            make_bad: bench::answer_mismatch(&answer, &want, "make"),
                            model_bad: bench::answer_mismatch(&answer, &want, "model"),
                            colour_bad: bench::answer_mismatch(&answer, &want, "colour"),
                            number_bad: bench::answer_mismatch(&answer, &want, "number"),
                        }
                    })
                    .collect();
                BenchResult {
                    provider_model: row.provider_model().into(),
                    score: bench::score_text(row.score).into(),
                    secs: bench::secs_text(row.avg_secs).into(),
                    errors: row.errors as i32,
                    expanded: page.expanded == Some(index),
                    answers: ModelRc::new(VecModel::from(answers)),
                }
            })
            .collect();
        state.set_results(kept_by(
            state.get_results(),
            results,
            |result| result.provider_model.clone(),
            |old, new| new.answers = kept_list(old.answers, &new.answers),
        ));

        state.set_zoom_open(page.zoom.is_some());
        if let Some(image) = page.zoom_image.clone() {
            state.set_zoom_image(image);
        }
        state.set_truth_json(
            if page.truth.is_empty() {
                String::new()
            } else {
                page.truth.to_json()
            }
            .into(),
        );
    }

    /// Ask for the pictures of every card that has none yet.
    fn request_thumbs(&self) {
        let Some(engine) = &self.engine else {
            return;
        };
        let ids: Vec<i64> = self
            .page
            .borrow()
            .items
            .iter()
            .map(|item| item.image_id)
            .collect();
        for id in ids {
            if self.images.borrow().contains_key(&id) {
                continue;
            }
            if !self.asked.borrow_mut().insert(id) {
                continue;
            }
            let Some(path) = engine.thumb_path(id) else {
                continue;
            };
            self._thumbs.request(id, path, THUMB_PX, VISIBLE, 0);
        }
    }

    /// Ask each Ollama server for its installed vision models
    /// (`Benchmark.tsx:44-51`).
    fn resolve_ollama(&self) {
        let Some(exec) = &self.exec else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let services: Vec<(usize, String, String)> = self
            .page
            .borrow()
            .services
            .iter()
            .enumerate()
            .filter(|(_, service)| service.provider == "ollama")
            .map(|(at, service)| (at, service.id.clone(), service.host.clone()))
            .collect();
        for (at, _id, host) in services {
            exec.call(
                &app,
                "ollama_models",
                json!({ "host": host }),
                move |_app, reply| {
                    let Some(ctl) = installed() else {
                        return;
                    };
                    let names = reply
                        .ok()
                        .map(|value| bench::vision_models(&value))
                        .unwrap_or_default();
                    if let Some(slot) = ctl.page.borrow_mut().models.get_mut(at) {
                        *slot = names;
                    }
                    ctl.sync();
                },
            );
        }
    }

    fn start_timer(&self) {
        self.timer.start(slint::TimerMode::Repeated, TICK, move || {
            if let Some(ctl) = installed() {
                ctl.tick();
            }
        });
    }

    /// One tick: re-ask for thumbnails whose files have appeared, then the
    /// running run's progress line.
    fn tick(&self) {
        self.process_retries();
        self.tick_progress();
    }

    /// A thumbnail file was not there (yet): ask again shortly, a bounded
    /// number of times, as the grid does while the mock album paints.
    fn thumb_failed(&self, id: i64) {
        let tries = {
            let mut tries = self.tries.borrow_mut();
            let count = tries.entry(id).or_insert(0);
            *count += 1;
            *count
        };
        if tries < THUMB_TRIES {
            self.retry_at
                .borrow_mut()
                .insert(id, Instant::now() + THUMB_RETRY);
        } else {
            self.tries.borrow_mut().remove(&id);
        }
    }

    /// Re-ask for the thumbnails whose retry time has come.
    fn process_retries(&self) {
        let now = Instant::now();
        let due: Vec<i64> = self
            .retry_at
            .borrow()
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        if due.is_empty() {
            return;
        }
        for id in &due {
            self.retry_at.borrow_mut().remove(id);
            self.asked.borrow_mut().remove(id);
        }
        self.request_thumbs();
    }

    /// The running run's progress line (`Benchmark.tsx:206-211`): the engine's
    /// "Benchmarking models" task while it is running, `Starting…` before it.
    fn tick_progress(&self) {
        let running = self.page.borrow().running;
        if !running {
            return;
        }
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let status = app.global::<Status>();
        let tasks = status.get_tasks();
        let task = tasks.iter().find(|task| {
            task.label.as_str() == "Benchmarking models" && task.state.as_str() == "running"
        });
        let (done, total, detail) = task
            .map(|task| (task.done as i64, task.total as i64, task.detail.to_string()))
            .unwrap_or((0, 0, String::new()));
        let text = bench::progress_text(&detail);
        {
            let mut page = self.page.borrow_mut();
            page.progress = bench::progress_fraction(done, total);
            page.progress_text = text;
        }
        let state = app.global::<BenchmarkState>();
        state.set_progress(bench::progress_fraction(done, total));
        state.set_progress_text(bench::progress_text(&detail).into());
    }

    /// `bench_pick`: a new sample of sharp photos (`Benchmark.tsx:89-95`).
    fn pick(&self) {
        self.note("bench_pick");
        let Some(exec) = &self.exec else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        self.page.borrow_mut().picking = true;
        self.sync();
        exec.call(&app, "bench_pick", json!({}), move |_app, reply| {
            let Some(ctl) = installed() else {
                return;
            };
            let picked = reply
                .ok()
                .map(|value| bench::items_from_json(&value))
                .unwrap_or_default();
            {
                let mut page = ctl.page.borrow_mut();
                page.picking = false;
                // The browser mock answers null: a demo still shows its sample.
                if picked.is_empty() && ctl.sample {
                    page.items = sample_items();
                } else if !picked.is_empty() {
                    page.items = picked;
                }
                page.expanded = None;
            }
            ctl.sync();
            ctl.request_thumbs();
        });
    }

    /// `bench_pick` again, taking the first photo the page does not hold
    /// (`Benchmark.tsx:99-105`).
    fn repick(&self, index: usize) {
        self.note("bench_pick");
        let Some(exec) = &self.exec else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        if self.page.borrow().items.get(index).is_none() {
            return;
        }
        exec.call(&app, "bench_pick", json!({}), move |app, reply| {
            let Some(ctl) = installed() else {
                return;
            };
            let mut candidates = reply
                .ok()
                .map(|value| bench::items_from_json(&value))
                .unwrap_or_default();
            if candidates.is_empty() && ctl.sample {
                candidates = sample_items();
            }
            let fresh = bench::unused_pick(&candidates, &ctl.page.borrow().items);
            match fresh {
                Some(fresh) => {
                    if let Some(slot) = ctl.page.borrow_mut().items.get_mut(index) {
                        *slot = fresh;
                    }
                    ctl.sync();
                    ctl.request_thumbs();
                }
                None => crate::toast(&app, &bench::no_other_photo_toast(), true),
            }
        });
    }

    /// `describe_image` for one card's blanks (`Benchmark.tsx:108-121`).
    fn fill(&self, index: usize) {
        self.note("describe_image");
        let Some(exec) = &self.exec else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let Some(path) = self
            .page
            .borrow()
            .items
            .get(index)
            .map(|item| item.path.clone())
        else {
            return;
        };
        self.page.borrow_mut().asking = Some(path.clone());
        self.sync();
        exec.call(
            &app,
            "describe_image",
            json!({ "path": path }),
            move |_app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                {
                    let mut page = ctl.page.borrow_mut();
                    if page.asking.as_deref() == Some(path.as_str()) {
                        page.asking = None;
                    }
                    if let Ok(value) = reply {
                        let got = Truth::from_json(&value);
                        let filled = bench::fill_blanks(&page.truth.get(&path), &got);
                        page.truth.set(&path, filled);
                    }
                }
                ctl.sync();
            },
        );
    }

    /// One truth field typed in (`Benchmark.tsx:122-127`).
    fn truth_edited(&self, index: usize, field: &str, words: &str) {
        let path = {
            let page = self.page.borrow();
            let Some(item) = page.items.get(index) else {
                return;
            };
            item.path.clone()
        };
        self.page.borrow_mut().truth.set_field(&path, field, words);
        self.sync();
    }

    /// A model checkbox (`Benchmark.tsx:129-133`).
    fn model_toggled(&self, service_id: &str, model: &str) {
        bench::toggle_model(
            &mut self.page.borrow_mut().selected,
            ModelSpec::new(service_id, model),
        );
        self.sync();
    }

    /// `bench_run` (`Benchmark.tsx:138-153`).
    fn run(&self) {
        self.note("bench_run");
        let Some(exec) = &self.exec else {
            return;
        };
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let (payload_items, payload_models) = {
            let page = self.page.borrow();
            let has_truth = page.truth.has_truth(&page.items);
            if !bench::can_run(
                page.selected.len(),
                page.items.len(),
                has_truth,
                page.running,
            ) {
                return;
            }
            (
                bench::run_items(&page.items, &page.truth),
                bench::run_models(&page.selected),
            )
        };
        {
            let mut page = self.page.borrow_mut();
            page.running = true;
            page.error.clear();
            page.progress = 0.0;
            page.progress_text = bench::progress_text("");
        }
        self.sync();
        exec.call(
            &app,
            "bench_run",
            json!({ "items": payload_items, "models": payload_models }),
            move |app, reply| {
                let Some(ctl) = installed() else {
                    return;
                };
                {
                    let mut page = ctl.page.borrow_mut();
                    page.running = false;
                    match reply {
                        Ok(value) => {
                            page.rows = bench::rows_from_json(&value);
                            page.expanded = None;
                            page.error.clear();
                            crate::toast(&app, &bench::complete_toast(), false);
                        }
                        Err(error) => page.error = format!("{error}"),
                    }
                }
                ctl.sync();
            },
        );
    }

    /// A results row's click (`Benchmark.tsx:229`).
    fn expand(&self, index: usize) {
        {
            let mut page = self.page.borrow_mut();
            page.expanded = if page.expanded == Some(index) {
                None
            } else {
                Some(index)
            };
        }
        self.sync();
    }

    /// A thumbnail's click: the preview by image id (`Benchmark.tsx:175,271-283`).
    fn zoom(&self, index: usize) {
        let Some(id) = self
            .page
            .borrow()
            .items
            .get(index)
            .map(|item| item.image_id)
        else {
            return;
        };
        let thumb = self.images.borrow().get(&id).cloned().unwrap_or_default();
        let epoch = self.zoom_epoch.get() + 1;
        self.zoom_epoch.set(epoch);
        {
            let mut page = self.page.borrow_mut();
            page.zoom = Some(index);
            page.zoom_image = Some(thumb);
        }
        self.sync();
        let weak = self.app.clone();
        let open = move |image: slint::Image| {
            // The preview service already delivers on the event loop.
            if let Some(ctl) = installed() {
                // A picture from a zoom that has since closed or moved is
                // dropped, as the preview service's one open is.
                if ctl.zoom_epoch.get() != epoch {
                    return;
                }
                if let Some(app) = weak.upgrade() {
                    let state = app.global::<BenchmarkState>();
                    if state.get_zoom_open() {
                        state.set_zoom_image(image);
                    }
                }
            }
        };
        // The thumbnail is already on the zoom, so a failed preview
        // leaves that showing and the next zoom asks again.
        if let Some(image) = self.preview.open(id, open.clone(), open.clone(), || {}) {
            open(image);
        }
    }

    fn close_zoom(&self) {
        self.zoom_epoch.set(self.zoom_epoch.get() + 1);
        {
            let mut page = self.page.borrow_mut();
            page.zoom = None;
            page.zoom_image = None;
        }
        self.sync();
    }

    fn note(&self, command: &str) {
        if let Some(app) = self.app.upgrade() {
            app.global::<BenchmarkState>()
                .set_last_command(command.to_string().into());
        }
    }

    // ── wiring ─────────────────────────────────────────────────────

    fn wire(ctl: &Rc<BenchCtl>) {
        let app = ctl.app.upgrade().expect("the window is open");
        let state = app.global::<BenchmarkState>();

        {
            let ctl = ctl.clone();
            state.on_back(move || {
                if let Some(app) = ctl.app.upgrade() {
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
            state.on_repick(move |index| ctl.repick(index.max(0) as usize));
        }
        {
            let ctl = ctl.clone();
            state.on_fill(move |index| ctl.fill(index.max(0) as usize));
        }
        {
            let ctl = ctl.clone();
            state.on_truth_edited(move |index, field, words| {
                ctl.truth_edited(index.max(0) as usize, field.as_str(), words.as_str());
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
            state.on_expand(move |index| ctl.expand(index.max(0) as usize));
        }
        {
            let ctl = ctl.clone();
            state.on_zoom(move |index| ctl.zoom(index.max(0) as usize));
        }
        {
            let ctl = ctl.clone();
            state.on_close_zoom(move || ctl.close_zoom());
        }
    }
}

/// `--mock`'s four invented picks, one more than the page shows so a repick
/// finds a fresh photo. The frame ids are the mock album's own, so the
/// thumbnail service has files to decode.
fn sample_items() -> Vec<BenchItem> {
    (1000..1004)
    .map(|id| BenchItem {
        image_id: id,
        path: format!(
            "/home/photographer/Pictures/2026/10/{}/{}{}.CR3",
            crate::bridge::mock::FIXTURE_ALBUM_CHALLENGE,
            crate::bridge::mock::FIXTURE_FRAME_PREFIX,
            4200 + (id - 1000)
        ),
        thumb: String::new(),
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

/// A finished run for the demo snapshot: two models, one wrong field and one
/// image the second model could not read.
fn sample_rows(items: &[BenchItem]) -> Vec<ResultRow> {
    let truth = sample_truth(items);
    let answers = |wrong_model: &str| -> Vec<Answer> {
        items
            .iter()
            .enumerate()
            .map(|(at, item)| {
                let mut answer = truth.get(&item.path);
                if at == 1 {
                    answer.model = wrong_model.to_string();
                }
                Answer::Fields(answer)
            })
            .collect()
    };
    vec![
        ResultRow {
            service_id: "vlm-opencode".into(),
            provider: "opencode".into(),
            model: "glm-5.3-flash".into(),
            score: 0.75,
            sharp_score: 0.82,
            blurry_score: 0.31,
            avg_secs: 2.4,
            errors: 1,
            answers: answers("Camaro"),
        },
        ResultRow {
            service_id: "vlm-ollama".into(),
            provider: "ollama".into(),
            model: "qwen2.5vl:7b".into(),
            score: 0.58,
            sharp_score: 0.64,
            blurry_score: 0.22,
            avg_secs: 3.1,
            errors: 0,
            answers: answers("Camaro ZL1"),
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::window;
    use crate::AppState;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize, Model};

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

    /// Every control the page draws is named for a screen reader: the bar's
    /// back, the pick and the card's two overlay buttons, the truth fields,
    /// the model checkbox, the run and the results row.
    #[test]
    fn every_control_on_the_page_is_named() {
        let app = page(true);
        for label in [
            "← Back to settings",
            "Repick",
            "Repick this photo",
            "Fill blanks from the current model",
            "make",
            "model",
            "colour",
            "number",
            "glm-5.3-flash",
            "Run benchmark",
            "opencode/glm-5.3-flash 75%",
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
        assert!(state.get_has_items());
        assert_eq!(state.get_items().row_count(), 3);
        assert_eq!(state.get_pick_label(), "Repick");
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
        assert_eq!(group.title.as_str(), "opencode · glm-5.3-flash");
        assert_eq!(group.models.row_count(), 1);
        assert!(group.models.row_data(0).unwrap().checked);
        let local = state.get_groups().row_data(1).unwrap();
        assert_eq!(local.title.as_str(), "ollama · 127.0.0.1:11434");
        assert_eq!(local.models.row_count(), 0);

        assert_eq!(state.get_results().row_count(), 2);
        let row = state.get_results().row_data(0).unwrap();
        assert_eq!(row.provider_model.as_str(), "opencode/glm-5.3-flash");
        assert_eq!(row.score.as_str(), "75%");
        assert_eq!(row.secs.as_str(), "2.4");
        assert_eq!(row.errors, 1);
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
        click_label(&app, "make");
        for letter in "Alfa Romeo".chars() {
            let text = slint::SharedString::from(letter);
            app.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
            app.window().dispatch_event(WindowEvent::KeyReleased { text });
            settle(&app);
        }
        assert_eq!(state.get_items().row_data(0).unwrap().make, "Alfa Romeo");
    }

    /// `Benchmark.tsx:229,237-255`: a row click opens the per-image answers,
    /// and the wrong model is marked while the rest is not.
    #[test]
    fn a_result_row_expands_to_its_answers() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        assert!(!state.get_results().row_data(0).unwrap().expanded);
        state.invoke_expand(0);
        let row = state.get_results().row_data(0).unwrap();
        assert!(row.expanded);
        assert_eq!(row.answers.row_count(), 3);
        let second = row.answers.row_data(1).unwrap();
        assert_eq!(second.image.as_str(), "IMG_4201.CR3");
        assert_eq!(second.model.as_str(), "Camaro");
        assert!(second.model_bad);
        assert!(!second.make_bad);
        assert_eq!(row.answers.row_data(0).unwrap().make.as_str(), "Ford");

        state.invoke_expand(0);
        assert!(!state.get_results().row_data(0).unwrap().expanded);
    }

    /// `Benchmark.tsx:271-283`: a thumbnail opens the overlay and Esc or a
    /// second click closes it.
    #[test]
    fn a_thumbnail_opens_the_zoom_and_escape_closes_it() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        assert!(!state.get_zoom_open());
        state.invoke_zoom(0);
        assert!(state.get_zoom_open());
        state.invoke_close_zoom();
        assert!(!state.get_zoom_open());
    }

    /// `Benchmark.tsx:89-153`: the pick button, a card's repick, the fill and
    /// the run ask the bridge for their work.
    #[test]
    fn the_pick_and_fill_buttons_ask_the_bridge() {
        let app = page(true);
        let state = app.global::<BenchmarkState>();
        click_label(&app, "Repick");
        assert_eq!(state.get_last_command(), "bench_pick");
        click_label(&app, "Repick this photo");
        assert_eq!(state.get_last_command(), "bench_pick");
        click_label(&app, "Fill blanks from the current model");
        assert_eq!(state.get_last_command(), "describe_image");
        click_label(&app, "Run benchmark");
        assert_eq!(state.get_last_command(), "bench_run");
    }

    fn fill_button(app: &App) -> i_slint_backend_testing::ElementHandle {
        i_slint_backend_testing::ElementHandle::find_by_accessible_label(
            app,
            "Fill blanks from the current model",
        )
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

    /// Without picks the page is the intro and its `Pick images` button:
    /// the sample cards, model groups, run row and results are gone.
    #[test]
    fn an_empty_page_offers_only_the_intro() {
        let app = page(false);
        let state = app.global::<BenchmarkState>();
        assert!(!state.get_has_items());
        assert_eq!(state.get_pick_label(), "Pick images");
        assert!(!state.get_run_enabled());
        assert_eq!(state.get_results().row_count(), 0);
        assert!(at(&app, "Pick images").is_some());
        assert!(at(&app, "Run benchmark").is_none());
        assert!(at(&app, "Repick this photo").is_none());
    }
}
