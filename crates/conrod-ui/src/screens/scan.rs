//! The Scan page (`--page scan`): what an album goes through before its Review
//! opens.
//!
//! One look at the engine every quarter of a second, and only while the page is
//! up, decides which of four things it is: the run of the shown album with its
//! wall of results ([`super::scan_wall`]) and its steps ([`super::scan_rail`]),
//! a scan's or that of an album that is only read, an album that is measured
//! again (the wall and a share, no steps), an album
//! that is not running (a notice with what can be done), or no album at all.
//!
//! The words are `conrod_view::scan_page`'s. A press on Pause, Resume or Stop
//! shows at once and gives way to the engine's snapshot when that agrees.

use std::cell::{Cell, RefCell};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel};

use conrod_view::album::album_workflow;
use conrod_view::engine_text::engine_text_str;
use conrod_view::i18n::t;
use conrod_view::job_state::{primary, Activity, JobState, JobStatus};
use conrod_view::scan_error::scan_failure_for;
use conrod_view::scan_page::{
    again_header, failed_lines, header, notice, scan_workflow, waiting_header, Act, Header, Notice,
};
use conrod_view::types::{Job, ScanProgress, ScanStatus, Status, Task};

use super::pictures::Pictures;
use super::scan_rail::Rail;
use super::scan_wall::{Wall, Watch};
use crate::bridge::exec::Exec;
use crate::models::write_rows;
use crate::scan_live::going;
use crate::{
    App, AppState, ScanAct, ScanRailState, ScanState, ScanWallState, SettingsState, Shell,
};

const TICK: Duration = Duration::from_millis(250);
/// How long a press on Pause or Resume counts before the snapshot does.
const ASKED_FOR: Duration = Duration::from_secs(2);
/// How often pictures nothing shows any more are let go.
const TIDY_EVERY: Duration = Duration::from_secs(5);

thread_local! {
    /// The window's one Scan page, for the replies that land on the loop.
    static PAGE: RefCell<Option<Rc<Page>>> = const { RefCell::new(None) };
}

pub(super) fn installed() -> Option<Rc<Page>> {
    PAGE.with(|slot| slot.borrow().clone())
}

/// `scan_status`'s last answer per album, with what the album looked like when
/// it was asked, so a changed album is asked again and a still one is not.
#[derive(Default)]
struct Statuses {
    known: HashMap<i64, (u64, ScanStatus)>,
    asking: HashMap<i64, u64>,
}

pub struct Page {
    app: slint::Weak<App>,
    exec: Rc<RefCell<Option<Exec>>>,
    pictures: Rc<Pictures>,
    pub(super) wall: Wall,
    pub(super) rail: Rail,
    /// A still notice (`--state`): nothing is followed.
    still: Cell<bool>,
    up: Cell<bool>,
    /// Pause (true) or Resume was pressed, and when.
    asked: Cell<Option<(bool, Instant)>>,
    /// Stop was pressed on this album's run.
    stopping: Cell<Option<i64>>,
    /// The step that alone holds the run up.
    held_step: RefCell<Option<String>>,
    statuses: RefCell<Statuses>,
    /// The other album that is running, for the notice's way there.
    banner: Cell<i64>,
    tidied: Cell<Option<Instant>>,
    acts: Rc<VecModel<ScanAct>>,
    failed: Rc<VecModel<SharedString>>,
    timer: slint::Timer,
}

/// Send one command. `done` gets the engine's answer, or nothing when it
/// refused, which is said in a note as well. False when there is no engine yet.
pub(super) fn send(
    app: &App,
    exec: &Rc<RefCell<Option<Exec>>>,
    action: &'static str,
    args: Value,
    done: impl FnOnce(&App, Option<Value>) + Send + 'static,
) -> bool {
    let exec = exec.borrow();
    let Some(exec) = exec.as_ref() else {
        return false;
    };
    exec.call(app, action, args, move |app, reply| {
        if let Err(error) = &reply {
            crate::toast(app, &engine_text_str(&error.to_string()), true);
        }
        done(app, reply.ok());
    });
    true
}

/// The albums' rows again: a command changed what they say.
pub(super) fn read_albums(app: &App) {
    let Some(page) = installed() else { return };
    let exec = page.exec.borrow();
    let Some(exec) = exec.as_ref() else { return };
    exec.call(app, "jobs", json!({}), |app, reply| {
        if let Ok(reply) = reply {
            crate::job_board::apply_reply(app, &reply);
            refresh(app);
        }
    });
}

/// Fill the page and wire its controls. `state` is `--state`: a still notice
/// for a snapshot (`idle`, `queued`, `stopped`, `done` or `error`). Without one
/// the page follows the engine, the mock one as much as the real one.
pub fn install(app: &App, state: Option<&str>, exec: Rc<RefCell<Option<Exec>>>) {
    let pictures = Rc::new(Pictures::default());
    let page = Rc::new(Page {
        app: app.as_weak(),
        exec: exec.clone(),
        wall: Wall::new(app, exec.clone(), pictures.clone()),
        rail: Rail::new(app, exec, pictures.clone()),
        pictures,
        still: Cell::new(false),
        up: Cell::new(false),
        asked: Cell::new(None),
        stopping: Cell::new(None),
        held_step: RefCell::default(),
        statuses: RefCell::default(),
        banner: Cell::new(-1),
        tidied: Cell::new(None),
        acts: Rc::default(),
        failed: Rc::default(),
        timer: slint::Timer::default(),
    });
    let scan = app.global::<ScanState>();
    scan.set_notice_acts(ModelRc::from(page.acts.clone()));
    scan.set_failed(ModelRc::from(page.failed.clone()));
    wire(app, &page);
    page.show_idle(app);
    if let Some((album, job, failure)) = state.and_then(still_album) {
        page.still.set(true);
        page.show_notice(app, &album, Some(&job), None, &failure);
    } else if state == Some("idle") {
        page.still.set(true);
    }
    let weak = Rc::downgrade(&page);
    page.timer.start(slint::TimerMode::Repeated, TICK, move || {
        let Some(page) = weak.upgrade() else { return };
        let Some(app) = page.app.upgrade() else {
            return;
        };
        page.tick(&app);
    });
    PAGE.with(|slot| *slot.borrow_mut() = Some(page));
}

/// Look at the engine now rather than on the next tick: the page was opened, or
/// something on it was pressed.
pub fn refresh(app: &App) {
    if let Some(page) = installed() {
        page.tick(app);
    }
}

/// Scan an album, or go on where its scan stopped, and show how it goes.
pub fn start(app: &App, job: i64) {
    app.global::<Shell>().invoke_open_scan(job as i32);
    if let Some(page) = installed() {
        page.scan(app, job);
    }
}

/// The album of a still notice, its row, and what went wrong with it.
fn still_album(state: &str) -> Option<(JobState, Job, Vec<Task>)> {
    use crate::bridge::mock::{
        FIXTURE_ALBUM_CHALLENGE, FIXTURE_ALBUM_HILLCLIMB, FIXTURE_ALBUM_SUMMER,
    };
    let full = "There is not enough space on the disk. (os error 112)";
    let (id, label, status, done, total) = match state {
        "queued" => (4, FIXTURE_ALBUM_SUMMER, "queued", 0, 340),
        "stopped" => (4, FIXTURE_ALBUM_SUMMER, "stopped", 119, 340),
        "done" => (1, FIXTURE_ALBUM_CHALLENGE, "done", 1284, 1284),
        "error" => (3, FIXTURE_ALBUM_HILLCLIMB, "error", 62, 120),
        _ => return None,
    };
    let job = Job {
        id,
        label: label.into(),
        root: format!("D:\\Photos\\{label}"),
        status: status.into(),
        total,
        done,
        ..Job::default()
    };
    let context = conrod_view::job_state::JobContext {
        queue: if state == "queued" {
            vec![9, id]
        } else {
            Vec::new()
        },
        ..Default::default()
    };
    let album = conrod_view::job_state::derive(&job, &context);
    let failure = (state == "error").then(|| Task {
        id: 9,
        state: "failed".into(),
        error: Some(full.into()),
        ..Task::default()
    });
    Some((album, job, failure.into_iter().collect()))
}

/// What `scan_status` is asked under: anything about the album that makes the
/// answer worth asking for again.
fn signature(album: &JobState) -> u64 {
    let mut hasher = DefaultHasher::new();
    album.word().hash(&mut hasher);
    album.done.hash(&mut hasher);
    album.total.hash(&mut hasher);
    album.queue_position.hash(&mut hasher);
    album.errors.hash(&mut hasher);
    hasher.finish()
}

fn act_row(act: Act) -> ScanAct {
    ScanAct {
        id: act.id.into(),
        label: act.label.into(),
        main: act.main,
    }
}

impl Page {
    fn tick(&self, app: &App) {
        if self.still.get() {
            return;
        }
        if app.global::<AppState>().get_page() != "scan" {
            self.up.set(false);
            return;
        }
        if !self.up.replace(true) {
            self.wall.woken();
            self.statuses.borrow_mut().known.clear();
        }
        self.pictures.drain();
        let live = crate::scan_live::get();
        let states = crate::job_board::states(app);
        let shown = i64::from(app.global::<Shell>().get_job());
        let shown = if shown >= 0 {
            shown
        } else if !live.state.is_empty() {
            live.job_id
        } else {
            primary(&states).map_or(-1, |album| album.id)
        };
        let album = states.iter().find(|album| album.id == shown);
        let row = crate::job_board::job_of(shown);
        let mine = !live.state.is_empty() && live.job_id == shown;
        // The engine's last steps come after the run's own last word.
        let to_its_end = |live: &ScanProgress| {
            let mut progress = live.clone();
            progress.finishing |= !going(live);
            progress
        };
        let scanning = album.is_some_and(|album| {
            matches!(album.status, JobStatus::Running | JobStatus::Paused)
                && album.activity == Some(Activity::Scan)
        });
        if mine && (going(&live) || scanning) {
            self.show_run(app, to_its_end(&live), row.as_ref(), &states);
        } else if scanning {
            // Started a moment ago: the first snapshot is on its way.
            let progress = ScanProgress {
                job_id: shown,
                state: "starting".into(),
                ..ScanProgress::default()
            };
            self.show_run(app, progress, row.as_ref(), &states);
        } else if album.is_some_and(JobState::reads) {
            let progress = crate::scan_live::reading(shown).map_or_else(
                || ScanProgress {
                    job_id: shown,
                    state: "starting".into(),
                    reading: true,
                    ..ScanProgress::default()
                },
                |reading| to_its_end(&reading),
            );
            self.show_run(app, progress, row.as_ref(), &states);
        } else if let Some(album) = album {
            if matches!(album.status, JobStatus::Running | JobStatus::Paused) {
                self.show_again(app, album);
            } else {
                self.show_album(app, album, row.as_ref(), &states);
            }
        } else {
            self.show_idle(app);
        }
        self.tidy();
    }

    /// Let go of the pictures nothing shows any more.
    fn tidy(&self) {
        if self
            .tidied
            .get()
            .is_some_and(|at| at.elapsed() < TIDY_EVERY)
        {
            return;
        }
        self.tidied.set(Some(Instant::now()));
        let mut used = HashSet::new();
        self.wall.uses(&mut used);
        self.rail.uses(&mut used);
        self.pictures.keep(&used);
    }

    fn put_header(&self, scan: &ScanState, head: Header) {
        scan.set_line(head.line.into());
        scan.set_left(head.left.into());
        scan.set_waiting(head.waiting.into());
        scan.set_percent(
            head.percent
                .map(|percent| format!("{percent}%"))
                .unwrap_or_default()
                .into(),
        );
        scan.set_held(head.held);
        *self.held_step.borrow_mut() = head.held_step;
    }

    /// The shown album's own run.
    fn show_run(
        &self,
        app: &App,
        mut progress: ScanProgress,
        album: Option<&Job>,
        states: &[JobState],
    ) {
        // A second identify can finish with exactly the same photo counts.
        self.statuses.borrow_mut().known.remove(&progress.job_id);
        if let Some((paused, at)) = self.asked.get() {
            if progress.paused == paused || at.elapsed() >= ASKED_FOR {
                self.asked.set(None);
            } else {
                progress.paused = paused;
            }
        }
        let stopping = self.stopping.get() == Some(progress.job_id);
        // An album is read once no other is measured.
        let ahead = states
            .iter()
            .filter(|_| progress.reading && progress.state == "starting")
            .find(|state| state.id != progress.job_id && state.activity == Some(Activity::Scan));
        let mut head = match ahead {
            Some(ahead) => waiting_header(&ahead.label),
            None => header(&progress, album),
        };
        if stopping {
            head.line = t("Stopping…", None, None);
            head.left.clear();
            head.waiting.clear();
        }
        let scan = app.global::<ScanState>();
        scan.set_mode("live".into());
        scan.set_reading(progress.reading);
        scan.set_stopping(stopping);
        scan.set_album(self.label(progress.job_id, album, states));
        scan.set_share(progress.overall.fraction as f32);
        self.put_header(&scan, head);
        write_rows(
            &self.failed,
            failed_lines(&progress)
                .into_iter()
                .map(Into::into)
                .collect(),
        );
        self.rail.show(app, &progress, album, states);
        let watch = Watch {
            job: progress.job_id,
            only: self.rail.kind(),
            earlier: true,
            wall_mode: scan_workflow(&progress, album).wall_mode,
        };
        self.wall.tick(app, watch, &progress, "");
    }

    /// An album that is measured again: its photos and how far it is.
    fn show_again(&self, app: &App, album: &JobState) {
        self.stopping.set(None);
        let scan = app.global::<ScanState>();
        scan.set_mode("rescan".into());
        scan.set_reading(false);
        scan.set_stopping(false);
        scan.set_album(album.label.as_str().into());
        scan.set_share(if album.total > 0 {
            album.done as f32 / album.total as f32
        } else {
            0.0
        });
        self.put_header(&scan, again_header(album));
        write_rows(&self.failed, Vec::new());
        let row = crate::job_board::job_of(album.id);
        let watch = Watch {
            job: album.id,
            only: None,
            earlier: false,
            wall_mode: album_workflow(row.as_ref(), None).wall_mode,
        };
        self.wall.tick(
            app,
            watch,
            &ScanProgress::default(),
            "Review opens when this is done.",
        );
    }

    fn label(&self, id: i64, album: Option<&Job>, states: &[JobState]) -> SharedString {
        album
            .map(|album| album.label.as_str())
            .or_else(|| {
                states
                    .iter()
                    .find(|album| album.id == id)
                    .map(|album| album.label.as_str())
            })
            .unwrap_or_default()
            .into()
    }

    /// An album that is not running, with the engine's own word on it.
    fn show_album(&self, app: &App, album: &JobState, row: Option<&Job>, states: &[JobState]) {
        self.ask_status(app, album);
        let status = self
            .statuses
            .borrow()
            .known
            .get(&album.id)
            .map(|(_, status)| status.clone());
        let tasks = crate::job_board::status_tasks(app);
        self.show_notice(app, album, row, status.as_ref(), &tasks);

        let other = primary(states).filter(|lead| lead.id != album.id);
        self.banner.set(other.map_or(-1, |lead| lead.id));
        let words = other.map(|lead| {
            t(
                if lead.reads() {
                    "{album} is being read right now."
                } else {
                    "{album} is being scanned right now."
                },
                Some(&[("album", lead.label.clone())]),
                None,
            )
        });
        app.global::<ScanState>()
            .set_banner(words.unwrap_or_default().into());
    }

    fn show_notice(
        &self,
        app: &App,
        album: &JobState,
        row: Option<&Job>,
        status: Option<&ScanStatus>,
        tasks: &[Task],
    ) {
        self.at_rest(app);
        let failure = scan_failure_for(
            row,
            None,
            Some(&Status {
                tasks: tasks.to_vec(),
                ..Status::default()
            }),
            None,
        );
        let said = notice(album, row, status, failure.as_ref());
        app.global::<ScanState>()
            .set_album(album.label.as_str().into());
        self.put_notice(app, "notice", said);
    }

    /// No album to show at all.
    fn show_idle(&self, app: &App) {
        self.at_rest(app);
        let scan = app.global::<ScanState>();
        scan.set_album("".into());
        scan.set_banner("".into());
        self.put_notice(
            app,
            "idle",
            Notice {
                title: t("No scan is running", None, None),
                note: t("Import a folder to scan it, or open an album.", None, None),
                acts: vec![Act {
                    id: "library",
                    label: t("Go to the Library", None, None),
                    main: true,
                }],
                ..Notice::default()
            },
        );
    }

    fn put_notice(&self, app: &App, mode: &str, said: Notice) {
        let scan = app.global::<ScanState>();
        scan.set_mode(mode.into());
        scan.set_line(said.line.into());
        scan.set_notice_kind(said.kind.into());
        scan.set_notice_title(said.title.into());
        scan.set_notice_note(said.note.into());
        write_rows(&self.acts, said.acts.into_iter().map(act_row).collect());
    }

    /// Nothing runs on the page: whatever a run left on it goes.
    fn at_rest(&self, app: &App) {
        self.wall.clear(app);
        self.asked.set(None);
        self.stopping.set(None);
        *self.held_step.borrow_mut() = None;
        let scan = app.global::<ScanState>();
        scan.set_reading(false);
        scan.set_stopping(false);
        scan.set_held(false);
        scan.set_steps_out(false);
        write_rows(&self.failed, Vec::new());
    }

    /// Ask the engine where this album's scan stands, once per state it is in.
    fn ask_status(&self, app: &App, album: &JobState) {
        let (id, now) = (album.id, signature(album));
        {
            let statuses = self.statuses.borrow();
            let known = statuses.known.get(&id).is_some_and(|(at, _)| *at == now);
            if known || statuses.asking.get(&id) == Some(&now) {
                return;
            }
        }
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else { return };
        self.statuses.borrow_mut().asking.insert(id, now);
        exec.call(
            app,
            "scan_status",
            json!({ "jobId": id }),
            move |app, reply| {
                let Some(page) = installed() else { return };
                page.statuses.borrow_mut().asking.remove(&id);
                let status = reply
                    .ok()
                    .and_then(|reply| serde_json::from_value(reply).ok());
                if let Some(status) = status {
                    page.statuses.borrow_mut().known.insert(id, (now, status));
                    page.tick(app);
                }
            },
        );
    }

    /// The album the page's own controls are about.
    fn job(&self, app: &App) -> i64 {
        let shown = i64::from(app.global::<Shell>().get_job());
        if shown >= 0 {
            shown
        } else {
            crate::scan_live::get().job_id
        }
    }

    fn hold(&self, app: &App, paused: bool) {
        // A step that is paused on its own is what holds the run up.
        if let Some(step) = self.held_step.borrow().clone().filter(|_| !paused) {
            self.rail.hold(app, &step, false);
            return;
        }
        let action = if paused { "pause" } else { "resume_scan" };
        let args = if app.global::<ScanState>().get_reading() {
            json!({ "jobId": self.job(app) })
        } else {
            json!({})
        };
        let sent = send(app, &self.exec, action, args, |_, reply| {
            if let Some(page) = installed().filter(|_| reply.is_none()) {
                page.asked.set(None);
            }
        });
        if sent {
            self.asked.set(Some((paused, Instant::now())));
            self.tick(app);
        }
    }

    fn stop(&self, app: &App) {
        if app.global::<ScanState>().get_reading() {
            self.stopping.set(Some(self.job(app)));
            self.cancel(app);
            return self.tick(app);
        }
        let sent = send(app, &self.exec, "stop", json!({}), |_, reply| {
            if let Some(page) = installed().filter(|_| reply.is_none()) {
                page.stopping.set(None);
            }
        });
        if sent {
            self.stopping.set(Some(crate::scan_live::get().job_id));
            self.tick(app);
        }
    }

    /// End a rescan, or the reading of an album. What was done so far stays.
    fn cancel(&self, app: &App) {
        let job = self.job(app).to_string();
        let key = app
            .global::<crate::Status>()
            .get_operations()
            .iter()
            .find(|key| key.rsplit_once(':').is_some_and(|(_, id)| id.trim() == job));
        if let Some(key) = key {
            app.global::<Shell>().invoke_activity_cancel(key);
        }
    }

    /// Do what a notice offers.
    fn act(&self, app: &App, act: &str) {
        let job = self.job(app);
        match act {
            // An album whose scan failed opens here; its Review is asked for
            // by name.
            "review" => {
                let shell = app.global::<Shell>();
                if i64::from(shell.get_job()) == job {
                    shell.invoke_set_page("review".into());
                } else {
                    shell.invoke_open_job(job as i32);
                }
            }
            "library" => app.global::<Shell>().invoke_set_page("library".into()),
            "scan" => self.scan(app, job),
            "unqueue" => self.unqueue(app, job),
            _ => {}
        }
    }

    fn scan(&self, app: &App, job: i64) {
        let sent = send(
            app,
            &self.exec,
            "scan",
            json!({ "jobId": job }),
            move |app, reply| {
                if reply.is_none() {
                    crate::job_board::clear_starting(job);
                    refresh(app);
                }
            },
        );
        if sent {
            crate::job_board::note_starting(job);
            self.tick(app);
        }
    }

    fn unqueue(&self, app: &App, job: i64) {
        send(
            app,
            &self.exec,
            "unqueue",
            json!({ "jobId": job }),
            |app, _| {
                read_albums(app);
            },
        );
    }
}

fn wire(app: &App, page: &Rc<Page>) {
    // The page's callbacks hold it weakly: the window owns them, and the page
    // owns nothing that must outlive the window.
    macro_rules! on {
        ($global:ty, $set:ident, |$app:ident, $page:ident $(, $arg:ident)*| $body:expr) => {{
            let weak = Rc::downgrade(page);
            app.global::<$global>().$set(move |$($arg),*| {
                let Some($page) = weak.upgrade() else { return };
                let Some($app) = $page.app.upgrade() else { return };
                let $app = &$app;
                $body;
            });
        }};
    }
    on!(ScanState, on_pause, |app, page| page.hold(app, true));
    on!(ScanState, on_resume, |app, page| page.hold(app, false));
    on!(ScanState, on_stop, |app, page| page.stop(app));
    on!(ScanState, on_cancel, |app, page| page.cancel(app));
    on!(ScanState, on_act, |app, page, act| page.act(app, &act));
    on!(ScanState, on_open_banner, |app, page| {
        let job = page.banner.get();
        if job >= 0 {
            app.global::<Shell>().invoke_open_job(job as i32);
        }
    });
    on!(ScanWallState, on_resized, |app, page, width, height| page
        .wall
        .resized(app, width, height));
    on!(ScanWallState, on_show_all, |app, page| {
        page.rail.pick(app, "");
        page.tick(app);
    });
    on!(ScanRailState, on_pick, |app, page, step| {
        page.rail.pick(app, &step);
        page.tick(app);
    });
    on!(ScanRailState, on_hold, |app, page, step, paused| {
        page.rail.hold(app, &step, paused);
        page.tick(app);
    });
    on!(ScanRailState, on_skip, |app, page, step, skip| {
        page.rail.skip(app, &step, skip);
        page.tick(app);
    });
    on!(ScanRailState, on_step_workers, |app, page, by| {
        page.rail.step_workers(app, by);
        page.tick(app);
    });
    on!(ScanRailState, on_open_models, |app, _page| {
        app.global::<Shell>().invoke_set_page("settings".into());
        app.global::<SettingsState>()
            .invoke_pick("photo-reading".into());
    });
    on!(ScanRailState, on_use_suggestion, |app, page| page
        .rail
        .use_suggestion(app));
    on!(ScanRailState, on_unqueue, |app, page, job| page
        .unqueue(app, i64::from(job)));
}

/// The page over an engine that only listens, for its three parts' tests.
#[cfg(test)]
pub(super) mod kit {
    use super::*;
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use conrod_view::review_types::ReviewPayload;
    use conrod_view::types::{LaneFrame, PipelineStage, PipelineWorker, ScanOverall, ScanPipeline};
    use i_slint_backend_testing::ElementHandle;
    use slint::platform::{PointerEventButton, WindowEvent};
    use slint::{LogicalPosition, LogicalSize};

    use crate::bridge::{EngineApi, Snapshots};
    pub(crate) use crate::job_board::tests::{album, model_of};

    /// Takes every command and has nothing to say to any.
    #[derive(Default)]
    pub struct Recorder {
        calls: Mutex<Vec<(String, Value)>>,
    }

    impl Recorder {
        pub fn all(&self, action: &str) -> Vec<Value> {
            let calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
            calls
                .iter()
                .filter(|(sent, _)| sent == action)
                .map(|(_, args)| args.clone())
                .collect()
        }

        /// What the last `action` was sent with, once one was.
        pub fn sent(&self, action: &str) -> Value {
            let limit = Instant::now() + Duration::from_secs(20);
            loop {
                if let Some(args) = self.all(action).pop() {
                    return args;
                }
                assert!(Instant::now() < limit, "no {action} reached the engine");
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    impl EngineApi for Recorder {
        fn call(&self, action: &str, args: Value) -> anyhow::Result<Value> {
            let mut calls = self.calls.lock().unwrap_or_else(|e| e.into_inner());
            calls.push((action.to_string(), args));
            Ok(Value::Null)
        }
        fn thumb_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn preview_path(&self, _image: i64) -> Option<PathBuf> {
            None
        }
        fn crop_path(&self, _detection: i64) -> Option<PathBuf> {
            None
        }
        fn cover_path(&self, _job: i64, _full: bool) -> Option<PathBuf> {
            None
        }
        fn review(&self, _job: i64) -> anyhow::Result<ReviewPayload> {
            Ok(ReviewPayload::default())
        }
        fn snapshots(&self) -> Snapshots {
            Snapshots::default()
        }
    }

    /// The window on the Scan page, `width` wide.
    pub fn page(state: Option<&str>, width: f32) -> (App, Arc<Recorder>) {
        let app = crate::testing::window();
        app.window().set_size(LogicalSize::new(width, 1000.0));
        app.global::<AppState>().set_page("scan".into());
        let engine = Arc::new(Recorder::default());
        let exec = Rc::new(RefCell::new(Some(Exec::new(engine.clone()))));
        install(&app, state, exec);
        settle(&app);
        (app, engine)
    }

    pub fn settle(app: &App) {
        app.window().dispatch_event(WindowEvent::PointerMoved {
            position: LogicalPosition::new(0.0, 0.0),
        });
    }

    /// Where the element named `name` is, if the window has one.
    pub fn at(app: &App, name: &str) -> Option<(LogicalPosition, LogicalSize)> {
        let found = ElementHandle::find_by_accessible_label(app, name).next()?;
        Some((found.absolute_position(), found.size()))
    }

    pub fn click(app: &App, name: &str) {
        let (at, size) = at(app, name).unwrap_or_else(|| panic!("nothing is named {name}"));
        let position = LogicalPosition::new(at.x + size.width / 2.0, at.y + size.height / 2.0);
        let button = PointerEventButton::Left;
        for event in [
            WindowEvent::PointerMoved { position },
            WindowEvent::PointerPressed { position, button },
            WindowEvent::PointerReleased { position, button },
        ] {
            app.window().dispatch_event(event);
        }
        settle(app);
    }

    pub fn stage(id: &str, status: &str, done: i64, total: i64) -> PipelineStage {
        PipelineStage {
            id: id.into(),
            status: Some(status.into()),
            done,
            total,
            ..PipelineStage::default()
        }
    }

    /// A worker of `stage` with the photo `image` in hand.
    pub fn worker(stage: &str, step: &str, index: i64, image: i64) -> PipelineWorker {
        PipelineWorker {
            stage: stage.into(),
            worker_index: index,
            state: "working".into(),
            step: Some(step.into()),
            file: Some(format!("DSC_{image}.NEF")),
            ms_in_step: 4_200.0,
            current: Some(LaneFrame {
                image_id: image,
                file: format!("DSC_{image}.NEF"),
                ..LaneFrame::default()
            }),
            ..PipelineWorker::default()
        }
    }

    /// Album 3 with 35 of its 60 photos searched.
    pub fn run() -> ScanProgress {
        ScanProgress {
            job_id: 3,
            state: "running".into(),
            stage: "detect".into(),
            done: 35,
            total: 60,
            overall: ScanOverall {
                fraction: 0.42,
                eta_s: Some(240.0),
                eta_confident: true,
                ..ScanOverall::default()
            },
            pipeline: ScanPipeline {
                stages: vec![
                    stage("read", "done", 60, 60),
                    stage("detect", "running", 35, 60),
                    stage("sharpness", "running", 33, 60),
                    stage("identify:ocr", "running", 12, 40),
                    stage("identify:decision", "pending", 0, 0),
                    stage("identify:vision", "pending", 0, 0),
                    stage("group", "pending", 0, 60),
                    stage("pick", "pending", 0, 60),
                ],
                workers: vec![
                    worker("detect", "detect", 0, 36),
                    worker("identify:ocr", "ocr", 0, 12),
                ],
            },
            ..ScanProgress::default()
        }
    }

    /// The engine runs album 3, the one the page shows, and says `progress`.
    pub fn follow(app: &App, progress: ScanProgress) {
        crate::job_board::set_rows(vec![album(3, "Wakefield", "scanning", 60, 0)]);
        crate::scan_live::set(progress);
        app.global::<crate::Status>().set_active_job(3);
        app.global::<Shell>().set_job(3);
        look(app);
    }

    /// Album 3 was scanned before and is read now: `progress` is what the
    /// engine says of it, if it says something yet.
    pub fn read(app: &App, progress: Option<ScanProgress>) {
        crate::job_board::set_rows(vec![album(3, "Wakefield", "done", 60, 60)]);
        crate::scan_live::set_readings(progress.into_iter().collect());
        let status = app.global::<crate::Status>();
        status.set_operations(model_of(vec!["Identifying:3".into()]));
        app.global::<Shell>().set_job(3);
        look(app);
    }

    /// The first of three steps, with 12 of its 40 subjects read.
    pub fn reading() -> ScanProgress {
        let mut progress = run();
        progress.reading = true;
        progress.stage = "identify:ocr".into();
        (progress.done, progress.total) = (12, 40);
        progress.pipeline.workers.remove(0);
        for stage in &mut progress.pipeline.stages {
            if !stage.id.starts_with("identify:") {
                stage.status = Some("skipped".into());
            }
        }
        progress
    }

    /// Nothing runs any more, and album 3 is left like this.
    pub fn rest(app: &App, row: Job) {
        app.global::<crate::Status>().set_active_job(-1);
        crate::job_board::set_rows(vec![row]);
        look(app);
    }

    /// One look at the engine, and one more: the first may be what opens the
    /// wall, which says only then how much room it has.
    pub fn look(app: &App) {
        for _ in 0..2 {
            refresh(app);
            settle(app);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::kit::*;
    use super::*;
    use i_slint_backend_testing::{AccessibleRole, ElementRoot};
    use std::ops::ControlFlow;

    /// The page's controls that a screen reader could not name.
    fn unnamed(app: &App) -> (usize, Vec<String>) {
        let controls = [
            AccessibleRole::Button,
            AccessibleRole::Checkbox,
            AccessibleRole::Combobox,
            AccessibleRole::RadioButton,
            AccessibleRole::Slider,
            AccessibleRole::Switch,
            AccessibleRole::Tab,
            AccessibleRole::TextInput,
        ];
        let (mut all, mut without) = (0, Vec::new());
        app.root_element().visit_descendants(|element| {
            let role = element.accessible_role();
            if role.is_some_and(|role| controls.contains(&role)) {
                all += 1;
                let named = element
                    .accessible_label()
                    .is_some_and(|name| !name.trim().is_empty());
                if !named {
                    let at = element.absolute_position();
                    without.push(format!("{role:?} at {:.0},{:.0}", at.x, at.y));
                }
            }
            ControlFlow::<()>::Continue(())
        });
        (all, without)
    }

    #[test]
    fn every_control_has_a_name_in_every_state() {
        for state in ["idle", "queued", "stopped", "done", "error"] {
            let (app, _) = page(Some(state), 1700.0);
            let (all, without) = unnamed(&app);
            assert!(all > 0, "{state}: no controls");
            assert!(without.is_empty(), "{state}: {without:?}");
        }
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        for step in ["read", "identify:ocr", "identify:vision", "pick"] {
            app.global::<ScanRailState>().invoke_pick(step.into());
            look(&app);
            let (all, without) = unnamed(&app);
            assert!(all > 10, "{step}: {all} controls");
            assert!(without.is_empty(), "{step}: {without:?}");
        }
    }

    #[test]
    fn a_run_says_what_it_does_how_far_it_is_and_how_long_it_takes() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "live");
        assert_eq!(scan.get_album(), "Wakefield");
        assert_eq!(scan.get_line(), "Finding subjects · 35 of 60 photos");
        assert_eq!(scan.get_percent(), "42%");
        assert_eq!(scan.get_left(), "about 4 min left");
        assert!(at(&app, "Pause").is_some());
        assert!(at(&app, "Stop").is_some());
        assert_eq!(app.global::<ScanRailState>().get_steps().row_count(), 8);
        let last = app.global::<ScanRailState>().get_steps().row_data(7);
        assert_eq!(last.unwrap().name, "Naming subjects");
    }

    const WAITS: &str =
        "Waiting for OpenCode: it asked Conrod to slow down. Trying again at 08:54.";

    fn waits() -> ScanProgress {
        ScanProgress {
            waiting: Some(conrod_view::types::ScanWaiting {
                service: "OpenCode".into(),
                reason: "slow_down".into(),
                until: 1_760_000_000.0,
            }),
            ..run()
        }
    }

    #[test]
    fn a_run_that_waits_says_for_whom_and_until_when_instead_of_a_time_left() {
        for width in [1440.0, 1040.0, 760.0] {
            let (app, _) = page(None, width);
            follow(&app, run());
            let scan = app.global::<ScanState>();
            assert_eq!(scan.get_left(), "about 4 min left");
            assert_eq!(scan.get_waiting(), "");
            assert!(at(&app, WAITS).is_none());
            let before = at(&app, "Scan").unwrap().0.y;

            follow(&app, waits());
            assert_eq!(
                scan.get_line(),
                "Finding subjects · 35 of 60 photos",
                "the step and the count stay"
            );
            assert_eq!(scan.get_left(), "", "a time left is false while it waits");
            assert_eq!(scan.get_waiting(), WAITS);
            assert_eq!(scan.get_percent(), "42%");
            // The sentence is drawn whole, inside the window, under the
            // controls and over the page's own bar.
            let (place, size) = at(&app, WAITS).expect("the sentence is on the page");
            assert!(
                place.x >= 0.0 && place.x + size.width <= width,
                "{width}: {place:?} {size:?}"
            );
            let (stop, stop_size) = at(&app, "Stop").unwrap();
            assert!(
                place.y >= stop.y + stop_size.height,
                "under the controls: {place:?}"
            );
            let bar = at(&app, "Scan").unwrap().0.y;
            assert!(
                place.y + size.height <= bar,
                "over the bar: {place:?} {size:?} {bar}"
            );
            assert!(bar > before, "the page makes room for it");

            // Back to normal once the wait is over.
            follow(&app, run());
            assert_eq!(scan.get_left(), "about 4 min left");
            assert_eq!(scan.get_waiting(), "");
            assert!(at(&app, WAITS).is_none());
            assert_eq!(at(&app, "Scan").unwrap().0.y, before);
        }
    }

    #[test]
    fn a_run_that_is_stopped_or_held_does_not_go_on_saying_it_waits() {
        let (app, _) = page(None, 1440.0);
        follow(&app, waits());
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_waiting(), WAITS);
        let mut held = waits();
        held.paused = true;
        follow(&app, held);
        assert_eq!(scan.get_waiting(), "");
        follow(&app, waits());
        click(&app, "Stop");
        assert_eq!(scan.get_line(), "Stopping…");
        assert_eq!(scan.get_waiting(), "");
    }

    #[test]
    fn a_run_that_was_only_just_started_is_getting_ready() {
        let (app, _) = page(None, 1700.0);
        crate::job_board::set_rows(vec![album(3, "Wakefield", "stopped", 60, 0)]);
        app.global::<Shell>().set_job(3);
        look(&app);
        assert_eq!(app.global::<ScanState>().get_mode(), "notice");
        click(&app, "Resume");
        assert_eq!(app.global::<ScanState>().get_mode(), "live");
        assert_eq!(app.global::<ScanState>().get_line(), "Getting ready");
    }

    #[test]
    fn pause_and_resume_show_at_once_and_give_way_to_the_engine() {
        let (app, engine) = page(None, 1700.0);
        let mut progress = run();
        follow(&app, progress.clone());
        let scan = app.global::<ScanState>();
        click(&app, "Pause");
        assert!(scan.get_held(), "it shows before the engine says so");
        assert_eq!(scan.get_line(), "Pausing after what is in hand");
        assert_eq!(scan.get_left(), "", "nobody knows how long a pause is");
        engine.sent("pause");

        progress.paused = true;
        progress.pipeline.workers.clear();
        follow(&app, progress.clone());
        assert_eq!(scan.get_line(), "Paused · 35 of 60 photos");
        click(&app, "Resume");
        assert!(!scan.get_held(), "the snapshot is still the paused one");
        engine.sent("resume_scan");
        follow(&app, progress.clone());
        assert!(!scan.get_held());

        progress.paused = false;
        follow(&app, progress.clone());
        progress.paused = true;
        follow(&app, progress);
        assert!(scan.get_held(), "a pause from elsewhere counts too");
    }

    #[test]
    fn resume_lets_the_one_step_go_on_that_holds_the_run_up() {
        let (app, engine) = page(None, 1700.0);
        let mut progress = run();
        progress.stage = "identify:ocr".into();
        progress.pipeline.workers.clear();
        for stage in &mut progress.pipeline.stages {
            let status = match stage.id.as_str() {
                "identify:ocr" => "paused",
                "detect" | "sharpness" => "done",
                _ => continue,
            };
            stage.status = Some(status.into());
        }
        follow(&app, progress);
        assert_eq!(
            app.global::<ScanState>().get_line(),
            "Reading numbers is paused"
        );
        click(&app, "Resume");
        let sent = engine.sent("stage_pause");
        assert_eq!(
            sent,
            json!({ "jobId": 3, "stage": "identify:ocr", "paused": false })
        );
        assert!(engine.all("resume_scan").is_empty());
    }

    #[test]
    fn stop_says_so_until_the_run_is_over_and_keeps_what_was_found() {
        let (app, engine) = page(None, 1700.0);
        follow(&app, run());
        let scan = app.global::<ScanState>();
        click(&app, "Stop");
        engine.sent("stop");
        assert!(scan.get_stopping());
        assert_eq!(scan.get_line(), "Stopping…");
        click(&app, "Pause");
        assert!(engine.all("pause").is_empty(), "nothing to pause any more");

        let mut over = run();
        over.state = "stopped".into();
        crate::scan_live::set(over);
        rest(&app, album(3, "Wakefield", "stopped", 60, 35));
        assert_eq!(scan.get_mode(), "notice");
        assert!(!scan.get_stopping());
        assert_eq!(scan.get_line(), "Stopped · 35 of 60 photos");
        assert!(at(&app, "Open Review").is_some());
        click(&app, "Resume");
        assert_eq!(engine.sent("scan"), json!({ "jobId": 3 }));
        assert_eq!(scan.get_mode(), "live");
    }

    #[test]
    fn a_notice_offers_what_its_state_needs() {
        for (state, title, acts) in [
            ("queued", "Number 2 in line", vec!["Remove from queue"]),
            (
                "stopped",
                "This scan was stopped",
                vec!["Resume", "Open Review"],
            ),
            ("done", "Ready to review", vec!["Open Review"]),
            ("error", "The disk is full", vec!["Resume", "Open Review"]),
        ] {
            let (app, _) = page(Some(state), 1700.0);
            let scan = app.global::<ScanState>();
            assert_eq!(scan.get_mode(), "notice", "{state}");
            assert_eq!(scan.get_notice_title(), title, "{state}");
            for act in acts {
                assert!(at(&app, act).is_some(), "{state}: no {act}");
            }
        }
    }

    #[test]
    fn an_album_that_waits_can_be_taken_out_of_the_line() {
        let (app, engine) = page(None, 1700.0);
        crate::job_board::set_rows(vec![album(3, "Wakefield", "queued", 60, 0)]);
        app.global::<crate::Status>()
            .set_queue(model_of(vec![9, 3]));
        app.global::<Shell>().set_job(3);
        look(&app);
        assert_eq!(
            app.global::<ScanState>().get_notice_title(),
            "Number 2 in line"
        );
        click(&app, "Remove from queue");
        assert_eq!(engine.sent("unqueue"), json!({ "jobId": 3 }));
    }

    #[test]
    fn a_failed_album_opens_its_review_by_name() {
        let (app, _) = page(None, 1700.0);
        app.global::<Shell>().set_job(3);
        rest(&app, album(3, "Wakefield", "error", 60, 35));
        let opened = Rc::new(RefCell::new(Vec::new()));
        let note = opened.clone();
        app.global::<Shell>()
            .on_set_page(move |page| note.borrow_mut().push(page.to_string()));
        click(&app, "Open Review");
        assert_eq!(*opened.borrow(), ["review"]);
    }

    #[test]
    fn another_albums_run_is_a_line_on_the_notice_and_never_this_albums() {
        let (app, _) = page(None, 1700.0);
        crate::job_board::set_rows(vec![
            album(3, "Wakefield", "scanning", 60, 0),
            album(4, "Phillip Island", "done", 210, 210),
        ]);
        crate::scan_live::set(run());
        app.global::<crate::Status>().set_active_job(3);
        app.global::<Shell>().set_job(4);
        look(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "notice");
        assert_eq!(scan.get_album(), "Phillip Island");
        assert_eq!(scan.get_notice_title(), "Ready to review");
        assert_eq!(scan.get_banner(), "Wakefield is being scanned right now.");
        let opened = Rc::new(Cell::new(-1));
        let note = opened.clone();
        app.global::<Shell>().on_open_job(move |job| note.set(job));
        click(&app, "Show it");
        assert_eq!(opened.get(), 3);
    }

    #[test]
    fn an_album_measured_again_has_a_share_and_a_way_out_but_no_steps() {
        let (app, _) = page(None, 1700.0);
        app.global::<Shell>().set_job(7);
        let status = app.global::<crate::Status>();
        status.set_operations(model_of(vec!["Rescanning:7".into()]));
        status.set_tasks(model_of(vec![crate::job_board::tests::rescan_task(
            150, 600,
        )]));
        rest(&app, album(7, "Wakefield", "done", 600, 600));
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_mode(), "rescan");
        assert_eq!(
            scan.get_line(),
            "Checking every photo again · 150 of 600 photos"
        );
        assert_eq!(scan.get_percent(), "25%");
        assert_eq!(scan.get_left(), "about 4 min left");
        assert!(at(&app, "Reading numbers").is_none(), "it has no steps");
        let ended = Rc::new(RefCell::new(String::new()));
        let note = ended.clone();
        app.global::<Shell>()
            .on_activity_cancel(move |key| *note.borrow_mut() = key.to_string());
        click(&app, "Cancel");
        assert_eq!(*ended.borrow(), "Rescanning:7");
    }

    #[test]
    fn an_album_that_is_read_shows_the_steps_that_name_and_a_way_to_review() {
        let (app, engine) = page(None, 1700.0);
        read(&app, None);
        let scan = app.global::<ScanState>();
        assert_eq!(
            (scan.get_mode(), scan.get_line()),
            ("live".into(), "Getting ready".into())
        );
        read(&app, Some(reading()));
        assert_eq!(scan.get_line(), "Reading numbers · 12 of 40 subjects");
        assert_eq!(
            (scan.get_percent(), scan.get_left()),
            ("42%".into(), "about 4 min left".into())
        );
        let steps = app.global::<ScanRailState>().get_steps();
        assert_eq!(steps.row_count(), 3);
        assert_eq!(steps.row_data(0).unwrap().name, "Reading numbers");
        // Its controls are about this album and not about a scan elsewhere.
        click(&app, "Pause");
        assert!(scan.get_held());
        assert_eq!(engine.sent("pause"), json!({ "jobId": 3 }));
        let ended = Rc::new(RefCell::new(String::new()));
        let note = ended.clone();
        app.global::<Shell>()
            .on_activity_cancel(move |key| *note.borrow_mut() = key.to_string());
        let opened = Rc::new(RefCell::new(String::new()));
        let note = opened.clone();
        app.global::<Shell>()
            .on_set_page(move |page| *note.borrow_mut() = page.to_string());
        click(&app, "Open Review");
        assert_eq!(*opened.borrow(), "review");
        click(&app, "Stop");
        assert_eq!(*ended.borrow(), "Identifying:3");
        assert_eq!(scan.get_line(), "Stopping…");
        assert!(engine.all("stop").is_empty());
        // The operation outlives the run's last word by a moment.
        read(
            &app,
            Some(ScanProgress {
                state: "done".into(),
                ..reading()
            }),
        );
        assert_eq!(scan.get_mode(), "live");
        app.global::<crate::Status>()
            .set_operations(model_of(Vec::new()));
        look(&app);
        assert_eq!(
            (scan.get_mode(), scan.get_reading()),
            ("notice".into(), false)
        );
        assert_eq!(scan.get_notice_title(), "Ready to review");
    }

    #[test]
    fn an_album_waits_to_be_read_while_another_is_measured() {
        let (app, _) = page(None, 1700.0);
        read(&app, None);
        let waits = ScanProgress {
            state: "starting".into(),
            ..reading()
        };
        crate::scan_live::set_readings(vec![waits]);
        crate::scan_live::set(ScanProgress { job_id: 4, ..run() });
        crate::job_board::set_rows(vec![
            album(3, "Wakefield", "done", 60, 60),
            album(4, "Phillip Island", "scanning", 210, 0),
        ]);
        app.global::<crate::Status>().set_active_job(4);
        look(&app);
        let scan = app.global::<ScanState>();
        assert_eq!(scan.get_album(), "Wakefield");
        assert_eq!(scan.get_line(), "Waiting for Phillip Island to be scanned");
        assert_eq!(
            (scan.get_percent(), scan.get_left()),
            ("".into(), "".into())
        );
    }

    #[test]
    fn a_step_that_failed_is_said_over_the_wall() {
        let (app, _) = page(None, 1700.0);
        let mut progress = run();
        let naming = &mut progress.pipeline.stages[5];
        naming.status = Some("failed".into());
        naming.error = Some("The model could not be loaded.".into());
        follow(&app, progress);
        let failed = app.global::<ScanState>().get_failed();
        assert_eq!(failed.row_count(), 1);
        let line = failed.row_data(0).unwrap();
        assert!(line.starts_with("Naming subjects stopped"), "{line}");
    }

    #[test]
    fn nothing_is_followed_while_another_page_is_up() {
        let (app, engine) = page(None, 1700.0);
        app.global::<AppState>().set_page("library".into());
        follow(&app, run());
        assert_eq!(app.global::<ScanState>().get_mode(), "idle");
        assert!(engine.all("scan_feed").is_empty());
        app.global::<AppState>().set_page("scan".into());
        look(&app);
        assert_eq!(app.global::<ScanState>().get_mode(), "live");
        engine.sent("scan_feed");
    }

    #[test]
    fn a_narrow_window_keeps_the_steps_behind_a_button() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        let (steps, _) = at(&app, "Reading numbers").unwrap();
        assert!(
            steps.x + 300.0 > 1400.0 && steps.x < 1700.0,
            "beside the wall: {}",
            steps.x
        );

        let (app, _) = page(None, 820.0);
        follow(&app, run());
        assert!(at(&app, "Reading numbers").is_none(), "out of the window");
        click(&app, "Steps");
        assert!(app.global::<ScanState>().get_steps_out());
        i_slint_backend_testing::mock_elapsed_time(Duration::from_millis(400));
        settle(&app);
        let (steps, size) = at(&app, "Reading numbers").unwrap();
        assert!(steps.x + size.width <= 820.0, "in the window: {}", steps.x);
        click(&app, "Steps");
        assert!(!app.global::<ScanState>().get_steps_out());
    }
}
