//! The Scan page's live feed: the running step's newest results as tiles or
//! cards, so the middle of the page shows what the step is finding instead of
//! waiting for a worker card to catch one.
//!
//! It follows the rail: a step picked there is the feed, else the step that is
//! running, else the last feed-capable step that finished. The engine's
//! `scan_feed` command answers from the album's tables on the command pool
//! about once a second, and only while a scan of the shown album is running
//! and the Scan page is up. Crops and frame thumbnails decode on the image
//! services' threads and are cached by id, so a poll that brings one new row
//! costs one decode.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use conrod_view::i18n::t;
use conrod_view::ingest::{stars_text, verdict_text};

use crate::bridge::exec::Exec;
use crate::images::crops::{CropEvent, CropService, CropSettings};
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};
use crate::screens::scan::scan_step_label;
use crate::{
    App, AppState, ScanFeedItem, ScanFeedState, ScanFeedWord, ScanFlowState, ScanState, Shell,
};

/// How often the feed asks the engine for news.
const POLL_EVERY: Duration = Duration::from_secs(1);
/// How often the controller looks at the page: pictures land between polls.
const TICK: Duration = Duration::from_millis(250);
/// The most entries kept, as the engine's own cap.
const KEEP: usize = 60;
/// The long edge asked of a subject crop.
const CROP_PX: u32 = 320;
/// The long edge asked of a frame thumbnail.
const FRAME_PX: u32 = 480;

thread_local! {
    /// The one feed a window has, for the command pool's reply that lands on
    /// the loop with no `Rc` of its own to use.
    static INSTALLED: RefCell<Option<Rc<Ctl>>> = const { RefCell::new(None) };
}

fn installed() -> Option<Rc<Ctl>> {
    INSTALLED.with(|slot| slot.borrow().clone())
}

/// What the page shows for a step: the engine's feed name and the layout.
fn feed_of(step: &str) -> Option<(&'static str, &'static str)> {
    Some(match step {
        "detect" => ("detect", "tiles"),
        "sharpness" => ("sharpness", "tiles"),
        "identify:ocr" => ("ocr", "tiles"),
        "identify:decision" => ("moments", "cards-frame"),
        "identify:vision" => ("vision", "cards"),
        _ => return None,
    })
}

/// One entry as the engine sent it, with the paths its pictures come from.
#[derive(Clone)]
struct Row {
    id: i64,
    image_id: i64,
    raw: Value,
    crop: Option<PathBuf>,
    thumb: Option<PathBuf>,
}

impl Row {
    fn parse(raw: &Value) -> Option<Row> {
        let path = |key: &str| {
            raw[key]
                .as_str()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
        };
        Some(Row {
            id: raw["id"].as_i64()?,
            image_id: raw["imageId"].as_i64().unwrap_or_default(),
            crop: path("cropPath"),
            thumb: path("thumbPath"),
            raw: raw.clone(),
        })
    }

    fn boxed(&self) -> Option<[f32; 4]> {
        let corners = self.raw["box"].as_array()?;
        let at = |i: usize| corners.get(i).and_then(Value::as_f64).map(|v| v as f32);
        Some([at(0)?, at(1)?, at(2)?, at(3)?])
    }
}

/// What the feed is showing and where its next poll stands.
#[derive(Default)]
struct Feed {
    job: i64,
    kind: &'static str,
    rows: Vec<Row>,
    max_id: i64,
    polled: Option<Instant>,
    in_flight: bool,
    /// Bumped by every poll and every reset, so a late reply is dropped.
    serial: u64,
}

pub struct Ctl {
    app: slint::Weak<App>,
    exec: Rc<RefCell<Option<Exec>>>,
    thumbs: Arc<ThumbService>,
    crops: Arc<CropService>,
    thumb_events: crossbeam_channel::Receiver<ThumbEvent>,
    crop_events: crossbeam_channel::Receiver<CropEvent>,
    feed: RefCell<Feed>,
    frames: RefCell<HashMap<i64, Image>>,
    cut: RefCell<HashMap<i64, Image>>,
    asked_frames: RefCell<HashSet<i64>>,
    asked_crops: RefCell<HashSet<i64>>,
    failed_crops: RefCell<HashSet<i64>>,
    /// Whether the page's models hold a feed, so an idle page clears them once.
    shown: Cell<bool>,
    timer: slint::Timer,
}

/// Wire the feed. The timer only looks at the page; it asks the engine for
/// nothing unless a scan of the shown album is running.
pub fn install(app: &App, exec: Rc<RefCell<Option<Exec>>>) -> Rc<Ctl> {
    let (thumb_send, thumb_events) = crossbeam_channel::unbounded();
    let (crop_send, crop_events) = crossbeam_channel::unbounded();
    let colors = Arc::new(crate::color::ColorState::new(
        crate::color::monitor::MonitorProfile::srgb(),
    ));
    let thumbs = ThumbService::new(ThumbSettings::default(), colors.clone(), move |event| {
        let _ = thumb_send.send(event);
    });
    let crops = CropService::new(CropSettings::default(), colors, move |event| {
        let _ = crop_send.send(event);
    });
    let ctl = Rc::new(Ctl {
        app: app.as_weak(),
        exec,
        thumbs,
        crops,
        thumb_events,
        crop_events,
        feed: RefCell::new(Feed::default()),
        frames: RefCell::new(HashMap::new()),
        cut: RefCell::new(HashMap::new()),
        asked_frames: RefCell::new(HashSet::new()),
        asked_crops: RefCell::new(HashSet::new()),
        failed_crops: RefCell::new(HashSet::new()),
        shown: Cell::new(false),
        timer: slint::Timer::default(),
    });
    INSTALLED.with(|slot| *slot.borrow_mut() = Some(ctl.clone()));
    let weak = Rc::downgrade(&ctl);
    ctl.timer.start(slint::TimerMode::Repeated, TICK, move || {
        let Some(ctl) = weak.upgrade() else { return };
        let Some(app) = ctl.app.upgrade() else { return };
        ctl.tick(&app);
    });
    ctl
}

fn on_scan(app: &App) -> bool {
    app.global::<AppState>().get_page() == "scan"
}

/// The running album's id when the Scan page is up on a live run of the shown
/// album; nothing otherwise, which is how an idle page costs no work.
fn live_job(app: &App) -> Option<i64> {
    if !on_scan(app) || app.global::<ScanState>().get_mode() != "live" {
        return None;
    }
    if !crate::job_board::live_for_page(app) {
        return None;
    }
    let live = app.global::<crate::ScanLive>();
    let job = live.get_job_id() as i64;
    (job > 0).then_some(job)
}

/// The step the feed follows and whether it is still running. A step picked in
/// the rail wins; otherwise the latest running step that has a feed, then the
/// latest finished one.
fn followed_step(app: &App) -> Option<(String, bool)> {
    let filter = app.global::<ScanFlowState>().get_filter().to_string();
    let steps = app.global::<ScanState>().get_steps();
    let state_of = |key: &str| {
        steps
            .iter()
            .find(|row| row.key == key)
            .map(|row| row.state.to_string())
    };
    if !filter.is_empty() {
        feed_of(&filter)?;
        let running = state_of(&filter).is_some_and(|state| state == "active");
        return Some((filter, running));
    }
    let with_state = |wanted: &str| {
        steps
            .iter()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .find(|row| feed_of(&row.key).is_some() && row.state == wanted)
            .map(|row| row.key.to_string())
    };
    if let Some(key) = with_state("active") {
        return Some((key, true));
    }
    with_state("done").map(|key| (key, false))
}

fn percent(p: f64) -> String {
    format!("{:.0}%", p.clamp(0.0, 1.0) * 100.0)
}

fn capitalised(word: &str) -> String {
    let mut chars = word.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

fn plain_word(word: &str) -> ScanFeedWord {
    ScanFeedWord {
        text: word.into(),
        percent: "".into(),
        strong: false,
    }
}

fn strings(raw: &Value, key: &str) -> Vec<String> {
    raw[key]
        .as_array()
        .map(|list| {
            list.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// The lines of one entry, from the engine's fields. A field it does not have
/// is left out, never filled in.
struct Words {
    title: String,
    sub: String,
    badge: String,
    tone: &'static str,
    detail: String,
    words: Vec<ScanFeedWord>,
}

fn wording(kind: &str, raw: &Value) -> Words {
    let file = raw["file"].as_str().unwrap_or_default().to_string();
    let class = raw["cls"].as_str().map(capitalised).unwrap_or_default();
    let conf = raw["conf"].as_f64().map(percent).unwrap_or_default();
    let mut out = Words {
        title: class.clone(),
        sub: String::new(),
        badge: String::new(),
        tone: "accent",
        detail: file.clone(),
        words: Vec::new(),
    };
    match kind {
        "detect" => out.sub = conf,
        "sharpness" => {
            let verdict = raw["verdict"].as_str();
            out.badge = verdict_text(verdict, raw["panning"].as_bool().unwrap_or(false));
            out.tone = match verdict {
                Some("sharp") => "ok",
                Some("soft") => "warn",
                Some("blurred") => "bad",
                _ => "muted",
            };
            out.sub = stars_text(raw["stars"].as_f64());
        }
        "ocr" => {
            let number = raw["number"].as_str();
            let plate = raw["plate"].as_str();
            match (number, plate) {
                (Some(number), plate) => {
                    out.badge = number.to_string();
                    out.sub = raw["numberConf"].as_f64().map(percent).unwrap_or_default();
                    if let Some(plate) = plate {
                        out.detail = format!(
                            "{} · {file}",
                            t("Plate {plate}", Some(&[("plate", plate.to_string())]), None)
                        );
                    }
                }
                (None, Some(plate)) => {
                    out.badge = plate.to_string();
                    out.sub = raw["plateConf"].as_f64().map(percent).unwrap_or_default();
                    out.detail = format!("{} · {file}", t("Plate", None, None));
                }
                (None, None) => {
                    out.badge = t("No number", None, None);
                    out.tone = "muted";
                }
            }
        }
        "vision" => {
            let name = raw["title"].as_str().map(str::to_owned);
            let description = raw["description"].as_str().map(str::to_owned);
            out.title = name
                .clone()
                .or_else(|| description.clone())
                .unwrap_or_else(|| class.clone());
            let mut facts: Vec<String> = Vec::new();
            facts.extend(raw["colour"].as_str().map(capitalised));
            facts.extend(raw["team"].as_str().map(str::to_owned));
            facts.extend(raw["number"].as_str().map(|n| format!("#{n}")));
            facts.extend(raw["plate"].as_str().map(str::to_owned));
            facts.extend(strings(raw, "action").iter().map(|a| capitalised(&a.replace('_', " "))));
            out.detail = if facts.is_empty() && name.is_none() && description.is_none() {
                t("No details read", None, None)
            } else {
                facts.join(" · ")
            };
            if name.is_some() {
                out.words.extend(description.as_deref().map(plain_word));
            }
            let seen = strings(raw, "text");
            if !seen.is_empty() {
                out.words.push(plain_word(&format!(
                    "{} {}",
                    t("Reads", None, None),
                    seen.join(", ")
                )));
            }
            out.sub = file;
        }
        "moments" => {
            out.title = String::new();
            let readings = raw["readings"].as_array().cloned().unwrap_or_default();
            out.words = readings
                .iter()
                .map(|reading| ScanFeedWord {
                    text: reading["label"].as_str().unwrap_or_default().into(),
                    percent: reading["p"].as_f64().map(percent).unwrap_or_default().into(),
                    strong: reading["confident"].as_bool().unwrap_or(false),
                })
                .collect();
            if out.words.is_empty() {
                out.words.push(plain_word(&t("No moment above 50%", None, None)));
            }
            let mut notes: Vec<String> = Vec::new();
            if let Some(peak) = raw["peak"].as_f64() {
                notes.push(t(
                    "Burst peak {percent}",
                    Some(&[("percent", percent(peak))]),
                    None,
                ));
            }
            if let Some(strength) = raw["strength"].as_f64() {
                notes.push(t(
                    "Strength {percent}",
                    Some(&[("percent", percent(strength))]),
                    None,
                ));
            }
            out.detail = notes.join(" · ");
            out.sub = file;
        }
        _ => {}
    }
    out
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

impl Ctl {
    fn tick(&self, app: &App) {
        let Some(job) = live_job(app) else {
            self.idle(app);
            return;
        };
        let Some((step, running)) = followed_step(app) else {
            self.idle(app);
            return;
        };
        let Some((kind, layout)) = feed_of(&step) else {
            self.idle(app);
            return;
        };
        let changed = {
            let feed = self.feed.borrow();
            feed.job != job || feed.kind != kind
        };
        if changed {
            self.reset(app, job, kind);
        }
        self.set_header(app, &step, layout, kind, running);
        self.drain(app);
        self.poll(app, job, kind);
    }

    /// Nothing to feed: clear what was shown, once, and cost nothing after.
    fn idle(&self, app: &App) {
        if !self.shown.replace(false) {
            return;
        }
        self.reset(app, 0, "");
        let state = app.global::<ScanFeedState>();
        state.set_layout("".into());
        state.set_title("".into());
        state.set_note("".into());
        state.set_empty_note("".into());
    }

    fn reset(&self, app: &App, job: i64, kind: &'static str) {
        {
            let mut feed = self.feed.borrow_mut();
            *feed = Feed {
                job,
                kind,
                serial: feed.serial + 1,
                ..Feed::default()
            };
        }
        self.frames.borrow_mut().clear();
        self.cut.borrow_mut().clear();
        self.asked_frames.borrow_mut().clear();
        self.asked_crops.borrow_mut().clear();
        self.failed_crops.borrow_mut().clear();
        app.global::<ScanFeedState>().set_items(model(Vec::new()));
    }

    fn set_header(&self, app: &App, step: &str, layout: &str, kind: &str, running: bool) {
        let state = app.global::<ScanFeedState>();
        self.shown.set(true);
        state.set_layout(layout.into());
        state.set_title(t(scan_step_label(step), None, None).into());
        state.set_note(
            if running {
                t("Live · newest first", None, None)
            } else {
                t("Last output · newest first", None, None)
            }
            .into(),
        );
        let waiting = match kind {
            "detect" => "Waiting for the first subject…",
            "sharpness" => "Waiting for the first sharpness result…",
            "ocr" => "Waiting for the first number…",
            "moments" => "Waiting for the first moment…",
            _ => "Waiting for the first name…",
        };
        state.set_empty_note(t(waiting, None, None).into());
    }

    fn poll(&self, app: &App, job: i64, kind: &'static str) {
        let (since, serial) = {
            let mut feed = self.feed.borrow_mut();
            let due = feed.polled.is_none_or(|at| at.elapsed() >= POLL_EVERY);
            if feed.in_flight || !due {
                return;
            }
            feed.in_flight = true;
            feed.polled = Some(Instant::now());
            feed.serial += 1;
            // Subjects are stored in id order as they are found, so detect can
            // ask for only what is new; the other steps finish out of order.
            (
                if kind == "detect" { feed.max_id } else { 0 },
                feed.serial,
            )
        };
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            self.feed.borrow_mut().in_flight = false;
            return;
        };
        let args = json!({"jobId": job, "kind": kind, "sinceId": since, "limit": KEEP});
        exec.run_or(
            app,
            move |engine| engine.call("scan_feed", args),
            move |app, reply| {
                if let Some(ctl) = installed() {
                    ctl.landed(app, serial, job, kind, since, reply);
                }
            },
            move |_app| {
                if let Some(ctl) = installed() {
                    let mut feed = ctl.feed.borrow_mut();
                    if feed.serial == serial {
                        feed.in_flight = false;
                    }
                }
            },
        );
    }

    /// An engine answer: fold it into the rows and draw them. An answer for a
    /// step or album the page has left is dropped.
    fn landed(
        &self,
        app: &App,
        serial: u64,
        job: i64,
        kind: &'static str,
        since: i64,
        reply: anyhow::Result<Value>,
    ) {
        {
            let mut feed = self.feed.borrow_mut();
            if feed.serial != serial || feed.job != job || feed.kind != kind {
                return;
            }
            feed.in_flight = false;
        }
        let Ok(reply) = reply else { return };
        let fresh: Vec<Row> = reply["items"]
            .as_array()
            .map(|items| items.iter().filter_map(Row::parse).collect())
            .unwrap_or_default();
        {
            let mut feed = self.feed.borrow_mut();
            if kind == "detect" && since > 0 {
                let mut rows = fresh;
                rows.extend(std::mem::take(&mut feed.rows));
                rows.truncate(KEEP);
                feed.rows = rows;
            } else {
                feed.rows = fresh;
            }
            feed.max_id = feed
                .rows
                .iter()
                .map(|row| row.id)
                .max()
                .unwrap_or(feed.max_id);
        }
        self.prune();
        self.request_pictures();
        self.render(app);
    }

    /// Forget pictures for rows the feed no longer lists.
    fn prune(&self) {
        let feed = self.feed.borrow();
        let ids: HashSet<i64> = feed.rows.iter().map(|row| row.id).collect();
        let frames: HashSet<i64> = feed.rows.iter().map(|row| row.image_id).collect();
        self.cut.borrow_mut().retain(|id, _| ids.contains(id));
        self.frames.borrow_mut().retain(|id, _| frames.contains(id));
        self.asked_crops.borrow_mut().retain(|id| ids.contains(id));
        self.asked_frames.borrow_mut().retain(|id| frames.contains(id));
    }

    /// Ask the services for what the visible rows still lack: the crop where
    /// the engine has one, else the frame the subject is clipped from.
    fn request_pictures(&self) {
        let feed = self.feed.borrow();
        let whole_frame = feed.kind == "moments";
        for row in &feed.rows {
            let crop_ok = !whole_frame
                && row.crop.is_some()
                && !self.failed_crops.borrow().contains(&row.id);
            if crop_ok {
                if let Some(path) = &row.crop {
                    if self.asked_crops.borrow_mut().insert(row.id) {
                        self.crops.request(row.id, path.clone(), CROP_PX);
                    }
                }
                continue;
            }
            if !whole_frame && row.boxed().is_none() {
                continue;
            }
            if let Some(path) = &row.thumb {
                if row.image_id > 0 && self.asked_frames.borrow_mut().insert(row.image_id) {
                    self.thumbs
                        .request(row.image_id, path.clone(), FRAME_PX, VISIBLE, 0);
                }
            }
        }
    }

    /// Take the decoded pictures that landed since the last tick.
    fn drain(&self, app: &App) {
        let mut landed = false;
        while let Ok(event) = self.thumb_events.try_recv() {
            if let ThumbEvent::Ready { id, picture, pending, .. } = event {
                drop(pending);
                self.frames.borrow_mut().insert(id, picture.to_image());
                landed = true;
            }
        }
        let mut crop_failed = false;
        while let Ok(event) = self.crop_events.try_recv() {
            match event {
                CropEvent::Ready { det_id, picture, pending, .. } => {
                    drop(pending);
                    self.cut.borrow_mut().insert(det_id, picture.to_image());
                    landed = true;
                }
                CropEvent::Failed { det_id, pending, .. } => {
                    drop(pending);
                    self.failed_crops.borrow_mut().insert(det_id);
                    crop_failed = true;
                }
            }
        }
        if crop_failed {
            self.request_pictures();
        }
        if landed {
            self.render(app);
        }
    }

    fn render(&self, app: &App) {
        let feed = self.feed.borrow();
        let frames = self.frames.borrow();
        let cut = self.cut.borrow();
        let rows: Vec<ScanFeedItem> = feed
            .rows
            .iter()
            .map(|row| item_for(feed.kind, row, &frames, &cut))
            .collect();
        let state = app.global::<ScanFeedState>();
        super::scan_workers::update_rows(state.get_items(), rows, |rows| state.set_items(rows));
    }
}

fn item_for(
    kind: &str,
    row: &Row,
    frames: &HashMap<i64, Image>,
    cut: &HashMap<i64, Image>,
) -> ScanFeedItem {
    let words = wording(kind, &row.raw);
    let crop = cut.get(&row.id).filter(|_| kind != "moments");
    let frame = frames.get(&row.image_id);
    let [x1, y1, x2, y2] = row.boxed().unwrap_or([0.0; 4]);
    let aria = [&words.title, &words.badge, &words.detail]
        .iter()
        .filter(|part| !part.is_empty())
        .map(|part| part.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    ScanFeedItem {
        id: row.id as i32,
        crop: crop.cloned().unwrap_or_default(),
        has_crop: crop.is_some(),
        frame: frame.cloned().unwrap_or_default(),
        has_frame: frame.is_some(),
        x1,
        y1,
        x2,
        y2,
        has_box: row.boxed().is_some(),
        title: words.title.into(),
        sub: words.sub.into(),
        badge: words.badge.into(),
        badge_tone: words.tone.into(),
        detail: words.detail.into(),
        words: model(words.words),
        aria: aria.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bridge::mock::Mock;
    use crate::testing::window;

    fn app_on_scan() -> App {
        let app = window();
        app.global::<AppState>().set_page("scan".into());
        app
    }

    fn step_rows(rows: &[(&str, &str)]) -> ModelRc<crate::ScanStepRow> {
        model(
            rows.iter()
                .map(|(key, state)| crate::ScanStepRow {
                    key: (*key).into(),
                    state: (*state).into(),
                    ..Default::default()
                })
                .collect(),
        )
    }

    #[test]
    fn the_feed_follows_the_running_step_then_the_rail_pick_then_the_last_finished() {
        let app = app_on_scan();
        let scan = app.global::<ScanState>();
        scan.set_steps(step_rows(&[
            ("read", "done"),
            ("detect", "done"),
            ("identify:ocr", "active"),
            ("identify:decision", "pending"),
        ]));
        assert_eq!(followed_step(&app), Some(("identify:ocr".into(), true)));
        scan.set_steps(step_rows(&[
            ("read", "done"),
            ("detect", "done"),
            ("identify:ocr", "done"),
            ("group", "active"),
        ]));
        assert_eq!(
            followed_step(&app),
            Some(("identify:ocr".into(), false)),
            "grouping has no feed: the last finished step with one stays up"
        );
        app.global::<ScanFlowState>().set_filter("detect".into());
        assert_eq!(followed_step(&app), Some(("detect".into(), false)));
        app.global::<ScanFlowState>().set_filter("pick".into());
        assert_eq!(followed_step(&app), None, "a step with no feed shows none");
    }

    #[test]
    fn nothing_is_polled_unless_a_scan_of_the_shown_album_runs_on_the_scan_page() {
        let app = app_on_scan();
        assert_eq!(live_job(&app), None, "no run, no poll");
        let live = app.global::<crate::ScanLive>();
        live.set_job_id(4);
        live.set_state("running".into());
        assert_eq!(live_job(&app), None, "the page is not in its live mode");
        app.global::<ScanState>().set_mode("live".into());
        assert_eq!(live_job(&app), Some(4));
        app.global::<Shell>().set_job(9);
        assert_eq!(live_job(&app), None, "another album's run is not this page's");
        app.global::<Shell>().set_job(4);
        app.global::<AppState>().set_page("library".into());
        assert_eq!(live_job(&app), None, "a hidden page does no work");
    }

    #[test]
    fn each_step_words_its_entries_from_what_the_engine_stored() {
        let number = wording(
            "ocr",
            &json!({"cls": "car", "number": "42", "numberConf": 0.913, "plate": "ABC123", "file": "a.jpg"}),
        );
        assert_eq!(number.badge, "42");
        assert_eq!(number.sub, "91%");
        assert!(number.detail.contains("ABC123") && number.detail.contains("a.jpg"));
        let none = wording("ocr", &json!({"cls": "person", "file": "b.jpg"}));
        assert_eq!(none.badge, "No number");
        assert_eq!(none.tone, "muted");
        assert_eq!(none.title, "Person");

        let sharp = wording(
            "sharpness",
            &json!({"cls": "car", "verdict": "soft", "stars": 2, "panning": true}),
        );
        assert_eq!(sharp.badge, "Soft · pan");
        assert_eq!(sharp.tone, "warn");
        assert_eq!(sharp.sub, "★★☆☆☆");

        let name = wording(
            "vision",
            &json!({"cls": "car", "title": "Ford Falcon", "colour": "red", "team": "Shell",
                    "number": "7", "description": "A red sedan", "text": ["Shell", "Castrol"], "file": "c.jpg"}),
        );
        assert_eq!(name.title, "Ford Falcon");
        assert_eq!(name.detail, "Red · Shell · #7");
        assert_eq!(name.words.len(), 2);
        assert_eq!(name.words[0].text, "A red sedan");
        assert_eq!(name.words[1].text, "Reads Shell, Castrol");
        let bare = wording("vision", &json!({"cls": "person", "file": "d.jpg"}));
        assert_eq!(bare.title, "Person");
        assert_eq!(bare.detail, "No details read");

        let said = wording(
            "moments",
            &json!({"file": "e.jpg", "peak": 0.9, "strength": 0.7, "readings": [
                {"label": "Airborne", "p": 0.93, "confident": true},
                {"label": "Dust", "p": 0.6, "confident": false}]}),
        );
        assert_eq!(said.words.len(), 2);
        assert_eq!(said.words[0].text, "Airborne");
        assert_eq!(said.words[0].percent, "93%");
        assert!(said.words[0].strong && !said.words[1].strong);
        assert_eq!(said.detail, "Burst peak 90% · Strength 70%");
        let quiet = wording("moments", &json!({"file": "f.jpg", "readings": []}));
        assert_eq!(quiet.words.len(), 1);
        assert_eq!(quiet.words[0].text, "No moment above 50%");
    }

    #[test]
    fn replies_fold_in_newest_first_and_a_stale_reply_is_dropped() {
        let app = app_on_scan();
        let ctl = install(&app, Rc::new(RefCell::new(None)));
        ctl.reset(&app, 5, "detect");
        let serial = ctl.feed.borrow().serial;
        let first = json!({"items": [
            {"id": 3, "imageId": 1, "cls": "car", "conf": 0.9, "file": "a.jpg", "box": [0.1, 0.1, 0.5, 0.5]},
            {"id": 2, "imageId": 1, "cls": "person", "conf": 0.8, "file": "a.jpg", "box": null},
        ]});
        ctl.landed(&app, serial, 5, "detect", 0, Ok(first));
        let items = app.global::<ScanFeedState>().get_items();
        assert_eq!(items.row_count(), 2);
        assert_eq!(items.row_data(0).unwrap().title, "Car");
        assert!(items.row_data(0).unwrap().has_box);
        assert!(!items.row_data(1).unwrap().has_box, "no box, nothing to clip");
        assert_eq!(ctl.feed.borrow().max_id, 3);

        let second = json!({"items": [{"id": 4, "imageId": 2, "cls": "truck", "file": "b.jpg"}]});
        let serial = ctl.feed.borrow().serial;
        ctl.landed(&app, serial, 5, "detect", 3, Ok(second));
        let items = app.global::<ScanFeedState>().get_items();
        assert_eq!(items.row_count(), 3, "new rows go in front of the old");
        assert_eq!(items.row_data(0).unwrap().title, "Truck");
        assert_eq!(items.row_data(2).unwrap().title, "Person");

        let late = json!({"items": [{"id": 9, "imageId": 9, "cls": "bus", "file": "z.jpg"}]});
        ctl.landed(&app, serial.wrapping_sub(1), 5, "detect", 0, Ok(late.clone()));
        ctl.landed(&app, serial, 6, "detect", 0, Ok(late));
        assert_eq!(
            app.global::<ScanFeedState>().get_items().row_count(),
            3,
            "an answer for another poll or album changes nothing"
        );
    }

    #[test]
    fn a_page_that_stops_being_live_clears_the_feed_once() {
        let app = app_on_scan();
        let ctl = install(&app, Rc::new(RefCell::new(None)));
        ctl.reset(&app, 5, "detect");
        ctl.set_header(&app, "detect", "tiles", "detect", true);
        let serial = ctl.feed.borrow().serial;
        ctl.landed(
            &app,
            serial,
            5,
            "detect",
            0,
            Ok(json!({"items": [{"id": 1, "imageId": 1, "cls": "car", "file": "a.jpg"}]})),
        );
        assert_eq!(app.global::<ScanFeedState>().get_layout(), "tiles");
        assert_eq!(app.global::<ScanFeedState>().get_items().row_count(), 1);
        ctl.tick(&app);
        assert_eq!(app.global::<ScanFeedState>().get_layout(), "");
        assert_eq!(app.global::<ScanFeedState>().get_items().row_count(), 0);
        assert!(ctl.feed.borrow().rows.is_empty());
    }

    #[test]
    fn the_mock_engine_is_not_asked_when_no_run_is_live() {
        let app = app_on_scan();
        let exec = Rc::new(RefCell::new(Some(Exec::new(Mock::new(Some(8), "library")))));
        let ctl = install(&app, exec);
        ctl.tick(&app);
        assert!(ctl.feed.borrow().polled.is_none());
    }
}
