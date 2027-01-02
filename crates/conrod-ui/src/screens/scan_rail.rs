//! The Scan page's list of steps (`ui/panel/scan-rail.slint`): where each of
//! the eight is, the one that is open with its model, speed and workers, what
//! the run has found so far, and the albums that wait.
//!
//! `conrod_view::scan_page` words all of it from the engine's snapshot; this
//! writes the rows that changed and carries the list's own controls out. A
//! press shows at once and gives way to the snapshot as soon as that agrees.

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::{json, Map, Value};
use slint::{ComponentHandle, ModelRc, VecModel};

use conrod_view::job_state::{JobState, JobStatus};
use conrod_view::progress_words::drive_note;
use conrod_view::scan_page::{
    crew, device_words, found_rows, model_words, off_words, pace_words, scan_workflow, skip_words,
    step_actions, step_purpose_for_workflow, step_rows, step_workers, suggestion, worker_rows,
    workers_note, workers_set, StepActions, StepState, WorkerRow,
};
use conrod_view::scan_wall::{kind_of, Kind};
use conrod_view::types::{Job, PipelineStage, ScanProgress, WorkerLimits};

use super::pictures::{Pic, Pictures};
use super::scan::{installed, send};
use crate::bridge::exec::Exec;
use crate::models::write_rows;
use crate::{App, ScanFigure, ScanNext, ScanRailState, ScanStep, ScanWorker};

/// How long a press counts before the engine's own word does.
const ASKED_FOR: Duration = Duration::from_secs(2);

/// What was just asked of a step.
#[derive(Clone)]
struct Asked {
    step: String,
    actions: StepActions,
    since: Instant,
}

pub struct Rail {
    exec: Rc<RefCell<Option<Exec>>>,
    pictures: Rc<Pictures>,
    /// The album the list is about.
    job: Cell<i64>,
    picked: RefCell<String>,
    asked: RefCell<Option<Asked>>,
    limits: RefCell<Option<WorkerLimits>>,
    /// The worker settings that were changed here during this run.
    changed: RefCell<HashSet<&'static str>>,
    in_hand: RefCell<HashSet<Pic>>,
    steps: Rc<VecModel<ScanStep>>,
    lanes: Rc<VecModel<ScanWorker>>,
    found: Rc<VecModel<ScanFigure>>,
    queue: Rc<VecModel<ScanNext>>,
}

/// The picture a worker's line shows: the subject in hand, else the photo.
fn source(row: &WorkerRow) -> Option<(Pic, &Path)> {
    let frame = row.frame.as_ref()?;
    let crop = frame
        .detection_id
        .zip(frame.crop_url.as_deref())
        .map(|(id, path)| (Pic::Crop(id), Path::new(path)));
    crop.or_else(|| {
        frame
            .thumb_url
            .as_deref()
            .filter(|path| !path.is_empty())
            .map(|path| (Pic::Photo(frame.image_id), Path::new(path)))
    })
}

impl Rail {
    pub fn new(app: &App, exec: Rc<RefCell<Option<Exec>>>, pictures: Rc<Pictures>) -> Rail {
        let rail = Rail {
            exec,
            pictures,
            job: Cell::new(-1),
            picked: RefCell::default(),
            asked: RefCell::default(),
            limits: RefCell::default(),
            changed: RefCell::default(),
            in_hand: RefCell::default(),
            steps: Rc::default(),
            lanes: Rc::default(),
            found: Rc::default(),
            queue: Rc::default(),
        };
        let state = app.global::<ScanRailState>();
        state.set_steps(ModelRc::from(rail.steps.clone()));
        state.set_lanes(ModelRc::from(rail.lanes.clone()));
        state.set_found(ModelRc::from(rail.found.clone()));
        state.set_queue(ModelRc::from(rail.queue.clone()));
        rail
    }

    /// What the wall is held to by the open step.
    pub fn kind(&self) -> Option<Kind> {
        kind_of(&self.picked.borrow())
    }

    /// Open a step, or close it when it is open.
    pub fn pick(&self, app: &App, step: &str) {
        let next = if *self.picked.borrow() == step {
            String::new()
        } else {
            step.to_string()
        };
        let state = app.global::<ScanRailState>();
        state.set_asking(false);
        state.set_picked(next.as_str().into());
        if !next.is_empty() {
            self.read_limits(app);
        }
        *self.picked.borrow_mut() = next;
    }

    /// Another album's run: nothing of the last one's is open or asked.
    fn follow(&self, app: &App, job: i64) {
        if self.job.replace(job) == job {
            return;
        }
        self.picked.borrow_mut().clear();
        *self.asked.borrow_mut() = None;
        self.changed.borrow_mut().clear();
        let state = app.global::<ScanRailState>();
        state.set_picked("".into());
        state.set_asking(false);
    }

    pub fn show(
        &self,
        app: &App,
        progress: &ScanProgress,
        album: Option<&Job>,
        states: &[JobState],
    ) {
        self.follow(app, progress.job_id);
        let rows = step_rows(progress, album);
        write_rows(
            &self.steps,
            rows.iter()
                .map(|row| ScanStep {
                    id: row.id.into(),
                    name: row.name.as_str().into(),
                    state: row.state.word().into(),
                    count: row.count.as_str().into(),
                    line: row.line.as_str().into(),
                    share: row.share.map_or(-1.0, |share| share as f32),
                    experimental: row.experimental,
                })
                .collect(),
        );
        let state = app.global::<ScanRailState>();
        let picked = self.picked.borrow().clone();
        if let Some(row) = rows.iter().find(|row| row.id == picked) {
            self.show_step(&state, row.id, !row.line.is_empty(), progress, album);
        } else {
            write_rows(&self.lanes, Vec::new());
            self.in_hand.borrow_mut().clear();
        }
        write_rows(
            &self.found,
            found_rows(progress, album)
                .into_iter()
                .map(|row| ScanFigure {
                    label: row.label.into(),
                    value: row.value.into(),
                    quiet: row.quiet,
                })
                .collect(),
        );
        state.set_drive(drive_note(progress.drive.as_deref()).into());
        state.set_suggestion(
            suggestion(album)
                .map(|(_, words)| words)
                .unwrap_or_default()
                .into(),
        );
        let mut waiting: Vec<&JobState> = states
            .iter()
            .filter(|album| album.status == JobStatus::Queued && album.id != progress.job_id)
            .collect();
        waiting.sort_by_key(|album| album.queue_position.unwrap_or(i64::MAX));
        write_rows(
            &self.queue,
            waiting
                .into_iter()
                .map(|album| ScanNext {
                    id: album.id as i32,
                    label: album.label.as_str().into(),
                })
                .collect(),
        );
    }

    /// The open step: what it is, on what, and who works on it.
    fn show_step(
        &self,
        state: &ScanRailState,
        id: &str,
        paced: bool,
        progress: &ScanProgress,
        album: Option<&Job>,
    ) {
        let empty = PipelineStage::default();
        let stage = progress
            .pipeline
            .stages
            .iter()
            .find(|stage| stage.id == id)
            .unwrap_or(&empty);
        let workflow = scan_workflow(progress, album);
        state.set_purpose(step_purpose_for_workflow(id, &workflow).into());
        let (off, there) = off_words(id, progress, album).unwrap_or_default();
        state.set_off_words(off.into());
        state.set_off_link(there);
        state.set_model(model_words(&stage.model).into());
        state.set_device(device_words(&stage.device).into());
        // The step's own line says how fast it goes while there is one.
        state.set_pace(
            if paced {
                String::new()
            } else {
                pace_words(stage.rate_per_s)
            }
            .into(),
        );

        let actions = self.actions(id, step_actions(id, progress, album));
        state.set_can_pause(actions.pause);
        state.set_can_resume(actions.resume);
        state.set_can_skip(actions.skip);
        state.set_can_undo(actions.undo_skip);
        if !actions.skip {
            state.set_asking(false);
        }
        state.set_skip_words(skip_words(id).unwrap_or_default().into());

        let limits = self.limits.borrow();
        let set = limits
            .as_ref()
            .filter(|_| conrod_view::scan_page::step_state(id, progress, album) != StepState::Off)
            .and_then(|limits| workers_set(id, limits));
        let (workers, fewer, more) = set.unwrap_or_default();
        state.set_workers(workers as i32);
        state.set_fewer_ok(fewer);
        state.set_more_ok(more);
        let touched = conrod_view::scan_page::worker_setting(id)
            .is_some_and(|setting| self.changed.borrow().contains(setting));
        state.set_workers_note(
            if touched {
                workers_note(workers, crew(id, progress).1)
            } else {
                String::new()
            }
            .into(),
        );

        let mut in_hand = HashSet::new();
        let lanes = worker_rows(id, progress)
            .into_iter()
            .map(|row| {
                let picture = source(&row).and_then(|(pic, path)| {
                    in_hand.insert(pic);
                    self.pictures.want(pic, path);
                    self.pictures.get(pic)
                });
                ScanWorker {
                    number: row.number.to_string().into(),
                    words: row.words.into(),
                    file: row.file.into(),
                    time: row.time.into(),
                    working: row.working,
                    has_picture: picture.is_some(),
                    picture: picture.unwrap_or_default(),
                }
            })
            .collect();
        write_rows(&self.lanes, lanes);
        *self.in_hand.borrow_mut() = in_hand;
    }

    /// What can be done now: what was just asked, until the engine agrees.
    fn actions(&self, id: &str, now: StepActions) -> StepActions {
        let mut asked = self.asked.borrow_mut();
        match asked.as_ref() {
            Some(ask) if ask.step == id => {
                if ask.actions == now || ask.since.elapsed() >= ASKED_FOR {
                    *asked = None;
                    now
                } else {
                    ask.actions
                }
            }
            _ => now,
        }
    }

    fn ask(&self, step: &str, actions: StepActions) {
        *self.asked.borrow_mut() = Some(Asked {
            step: step.to_string(),
            actions,
            since: Instant::now(),
        });
    }

    /// Pause one step, or let it go on.
    pub fn hold(&self, app: &App, step: &str, paused: bool) {
        self.ask(
            step,
            StepActions {
                pause: !paused,
                resume: paused,
                skip: skip_words(step).is_some(),
                undo_skip: false,
            },
        );
        self.command(
            app,
            "stage_pause",
            json!({ "jobId": self.job.get(), "stage": step, "paused": paused }),
        );
    }

    /// Leave a step out of this album's scans, or take it back in.
    pub fn skip(&self, app: &App, step: &str, skip: bool) {
        self.ask(
            step,
            StepActions {
                skip: !skip,
                undo_skip: skip,
                ..StepActions::default()
            },
        );
        self.command(
            app,
            "stage_skip",
            json!({ "jobId": self.job.get(), "stage": step, "skip": skip }),
        );
    }

    pub fn use_suggestion(&self, app: &App) {
        let job = self.job.get();
        let Some((shoot, _)) = suggestion(crate::job_board::job_of(job).as_ref()) else {
            return;
        };
        self.command(
            app,
            "accept_type_suggestion",
            json!({ "jobId": job, "type": shoot }),
        );
    }

    /// A command about the run's steps. The album's row says afterwards which
    /// are skipped, so it is read again.
    fn command(&self, app: &App, action: &'static str, args: Value) {
        send(app, &self.exec, action, args, |app, reply| {
            if let Some(page) = installed().filter(|_| reply.is_none()) {
                *page.rail.asked.borrow_mut() = None;
            }
            super::scan::read_albums(app);
        });
    }

    /// One worker more or fewer for the open step, from the next scan on.
    pub fn step_workers(&self, app: &App, by: i32) {
        let step = self.picked.borrow().clone();
        let change = {
            let mut limits = self.limits.borrow_mut();
            limits
                .as_mut()
                .and_then(|limits| step_workers(&step, limits, i64::from(by)))
        };
        let Some((setting, workers)) = change else {
            return;
        };
        self.changed.borrow_mut().insert(setting);
        let patch: Map<String, Value> = [(setting.to_string(), json!(workers))]
            .into_iter()
            .collect();
        send(
            app,
            &self.exec,
            "save_settings",
            Value::Object(patch),
            |app, reply| {
                if let Some(saved) = reply {
                    super::settings::saved(app, &saved);
                } else if let Some(page) = installed() {
                    page.rail.read_limits(app);
                }
            },
        );
    }

    /// What the settings give each step, and what this computer allows.
    fn read_limits(&self, app: &App) {
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else { return };
        exec.call(app, "worker_limits", json!({}), |app, reply| {
            let Some(page) = installed() else { return };
            if let Some(limits) = reply
                .ok()
                .and_then(|reply| serde_json::from_value(reply).ok())
            {
                *page.rail.limits.borrow_mut() = Some(limits);
                super::scan::refresh(app);
            }
        });
    }

    /// The pictures the workers' lines show.
    pub fn uses(&self, used: &mut HashSet<Pic>) {
        used.extend(self.in_hand.borrow().iter().copied());
    }
}

#[cfg(test)]
mod tests {
    use super::super::scan::kit::*;
    use super::*;
    use crate::{ScanWallState, Shell, Status};
    use conrod_view::types::WorkerLimit;
    use slint::Model;

    fn limit(current: i64, max: i64) -> WorkerLimit {
        WorkerLimit {
            current,
            min: 1,
            max,
            ..WorkerLimit::default()
        }
    }

    /// The settings' answer, which has no way into a window without a loop.
    fn know_limits(app: &App) {
        let page = installed().unwrap();
        *page.rail.limits.borrow_mut() = Some(WorkerLimits {
            cull: limit(4, 16),
            identify: limit(2, 3),
            ..WorkerLimits::default()
        });
        look(app);
    }

    #[test]
    fn a_step_opens_in_place_and_holds_the_wall_to_its_results() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        let rail = app.global::<ScanRailState>();
        let wall = app.global::<ScanWallState>();
        let (below, _) = at(&app, "Spotting moments").unwrap();
        click(&app, "Reading numbers");
        assert_eq!(rail.get_picked(), "identify:ocr");
        assert_eq!(rail.get_purpose(), "Reads the race numbers and plates.");
        assert_eq!(wall.get_only(), "Only numbers");
        assert!(
            at(&app, "Spotting moments").unwrap().0.y > below.y,
            "it opens in place"
        );

        click(&app, "Show everything");
        assert_eq!((rail.get_picked(), wall.get_only()), ("".into(), "".into()));
        assert_eq!(at(&app, "Spotting moments").unwrap().0.y, below.y);

        click(&app, "Picking keepers");
        assert_eq!(rail.get_picked(), "pick");
        assert_eq!(wall.get_only(), "", "it has no results of its own");
        click(&app, "Picking keepers");
        assert_eq!(rail.get_picked(), "", "a second click closes it");
    }

    #[test]
    fn a_step_that_ends_lights_up_for_a_moment() {
        use i_slint_backend_testing::{mock_elapsed_time, ElementHandle};
        let (app, _) = page(None, 1700.0);
        let lit = |app: &App| {
            ElementHandle::find_by_element_type_name(app, "DoneWash")
                .map(|wash| wash.computed_opacity())
                .fold(0.0, f32::max)
        };
        follow(&app, run());
        assert_eq!(lit(&app), 0.0, "what was done before is no news");
        let mut progress = run();
        let working = progress
            .pipeline
            .stages
            .iter_mut()
            .find(|stage| stage.status.as_deref() == Some("running"))
            .expect("one is being worked on");
        working.status = Some("done".into());
        follow(&app, progress);
        mock_elapsed_time(std::time::Duration::from_millis(160));
        app.window()
            .dispatch_event(slint::platform::WindowEvent::PointerExited);
        assert!(lit(&app) > 0.25, "{}", lit(&app));
        mock_elapsed_time(std::time::Duration::from_secs(3));
        assert!(lit(&app) < 0.01, "{}", lit(&app));
    }

    #[test]
    fn a_step_that_is_off_says_why_and_where_that_changes() {
        let (app, _) = page(None, 1700.0);
        let mut progress = run();
        progress.pipeline.stages[4].status = Some("skipped".into());
        progress.pipeline.stages[5].status = Some("skipped".into());
        follow(&app, progress);
        let mut wakefield = album(3, "Wakefield", "scanning", 60, 0);
        for (stage, why) in [
            ("identify:decision", "lanes"),
            ("identify:vision", "no_service"),
        ] {
            wakefield.identify_off.push(stage.into());
            wakefield.identify_why.insert(stage.into(), why.into());
        }
        crate::job_board::set_rows(vec![wakefield]);
        look(&app);
        let rail = app.global::<ScanRailState>();
        click(&app, "Spotting moments");
        assert_eq!(rail.get_off_words(), "This type of shoot does without it.");
        assert!(at(&app, "Open AI models").is_none());
        click(&app, "Naming subjects");
        assert!(rail.get_off_words().starts_with("There is no model"));
        let opened = Rc::new(RefCell::new(String::new()));
        let note = opened.clone();
        app.global::<Shell>()
            .on_set_page(move |page| *note.borrow_mut() = page.to_string());
        click(&app, "Open AI models");
        assert_eq!(*opened.borrow(), "settings");
        click(&app, "Reading numbers");
        assert_eq!(rail.get_off_words(), "");
    }

    #[test]
    fn another_albums_run_starts_with_every_step_closed() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        click(&app, "Reading numbers");
        crate::job_board::set_rows(vec![album(4, "Phillip Island", "scanning", 90, 0)]);
        crate::scan_live::set(ScanProgress { job_id: 4, ..run() });
        app.global::<Status>().set_active_job(4);
        app.global::<Shell>().set_job(4);
        look(&app);
        assert_eq!(app.global::<ScanRailState>().get_picked(), "");
        assert_eq!(app.global::<ScanWallState>().get_only(), "");
    }

    #[test]
    fn one_step_is_paused_and_skipped_on_its_own() {
        let (app, engine) = page(None, 1700.0);
        follow(&app, run());
        let rail = app.global::<ScanRailState>();
        click(&app, "Reading numbers");
        click(&app, "Pause this step");
        assert!(rail.get_can_resume(), "it shows before the engine says so");
        assert_eq!(
            engine.sent("stage_pause"),
            json!({ "jobId": 3, "stage": "identify:ocr", "paused": true })
        );

        click(&app, "Skip…");
        assert!(rail
            .get_skip_words()
            .starts_with("Numbers and plates are not read."));
        assert!(engine.all("stage_skip").is_empty(), "it asks first");
        click(&app, "Keep it");
        assert!(!rail.get_asking());
        click(&app, "Skip…");
        click(&app, "Skip it");
        assert_eq!(
            engine.sent("stage_skip"),
            json!({ "jobId": 3, "stage": "identify:ocr", "skip": true })
        );
        assert!(rail.get_can_undo());
        assert!(at(&app, "Don't skip it").is_some());
    }

    #[test]
    fn a_step_every_later_one_needs_cannot_be_skipped() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        click(&app, "Finding subjects");
        assert!(at(&app, "Pause this step").is_some());
        assert!(at(&app, "Skip…").is_none());
    }

    #[test]
    fn a_steps_workers_are_set_for_the_next_scan() {
        let (app, engine) = page(None, 1700.0);
        follow(&app, run());
        let rail = app.global::<ScanRailState>();
        click(&app, "Reading numbers");
        engine.sent("worker_limits");
        assert_eq!(rail.get_workers(), 0, "not known yet");
        know_limits(&app);
        assert_eq!(rail.get_workers(), 2);
        assert_eq!(rail.get_workers_note(), "", "nothing was changed");
        click(&app, "More workers");
        assert_eq!(
            engine.sent("save_settings"),
            json!({ "analysis_workers": 3 })
        );
        assert_eq!((rail.get_workers(), rail.get_more_ok()), (3, false));
        assert_eq!(
            rail.get_workers_note(),
            "This scan goes on with 1. The next one takes 3."
        );
        click(&app, "Picking keepers");
        assert_eq!(rail.get_workers(), 0, "it has none of its own");
    }

    #[test]
    fn a_worker_says_what_it_has_in_hand() {
        let (app, _) = page(None, 1700.0);
        let mut progress = run();
        progress
            .pipeline
            .workers
            .push(conrod_view::types::PipelineWorker {
                stage: "detect".into(),
                worker_index: 1,
                state: "idle".into(),
                ..Default::default()
            });
        follow(&app, progress.clone());
        click(&app, "Finding subjects");
        let lanes = app.global::<ScanRailState>().get_lanes();
        assert_eq!(lanes.row_count(), 2);
        let first = lanes.row_data(0).unwrap();
        assert_eq!(
            (
                first.words.as_str(),
                first.file.as_str(),
                first.time.as_str()
            ),
            ("Finding subjects", "DSC_36.NEF", "4.2 s")
        );
        assert_eq!(lanes.row_data(1).unwrap().words, "Ready");
        click(&app, "Finding subjects");
        assert_eq!(lanes.row_count(), 0);
    }

    #[test]
    fn what_was_found_is_told_and_what_nobody_looked_for_is_not() {
        let (app, _) = page(None, 1700.0);
        let mut progress = run();
        progress.found.cars = 41;
        follow(&app, progress);
        let found = app.global::<ScanRailState>().get_found();
        let value = |label: &str| {
            let row = found.iter().find(|row| row.label == label);
            row.map(|row| row.value.to_string())
        };
        let words = |text: &str| Some(text.to_string());
        assert_eq!(
            (value("Vehicles"), value("People")),
            (words("41"), words("0"))
        );
        assert_eq!(value("Bursts"), None, "nothing was grouped yet");
    }

    #[test]
    fn an_album_in_the_line_can_be_taken_out_of_it() {
        let (app, engine) = page(None, 1700.0);
        follow(&app, run());
        crate::job_board::set_rows(vec![
            album(3, "Wakefield", "scanning", 60, 0),
            album(5, "Eastern Creek", "queued", 80, 0),
            album(4, "Phillip Island", "queued", 90, 0),
        ]);
        app.global::<Status>().set_queue(model_of(vec![4, 5]));
        look(&app);
        let queue = app.global::<ScanRailState>().get_queue();
        let names: Vec<String> = queue.iter().map(|next| next.label.to_string()).collect();
        assert_eq!(
            names,
            ["Phillip Island", "Eastern Creek"],
            "in the line's order"
        );
        click(&app, "Remove Phillip Island from the line");
        assert_eq!(engine.sent("unqueue"), json!({ "jobId": 4 }));
    }

    #[test]
    fn the_shoot_type_it_looks_like_is_used_with_one_press() {
        let (app, engine) = page(None, 1700.0);
        follow(&app, run());
        crate::job_board::set_rows(vec![Job {
            scan_profile: Some("auto".into()),
            shoot_type_suggested: Some("motorsport".into()),
            shoot_type_confidence: Some(0.87),
            ..album(3, "Wakefield", "scanning", 60, 0)
        }]);
        look(&app);
        assert_eq!(
            app.global::<ScanRailState>().get_suggestion(),
            "Looks like motorsport (87%)"
        );
        click(&app, "Use it");
        assert_eq!(
            engine.sent("accept_type_suggestion"),
            json!({ "jobId": 3, "type": "motorsport" })
        );
    }

    #[test]
    fn dealership_rail_shows_six_dealership_steps_and_holds_wall_to_angles() {
        let (app, _) = page(None, 1700.0);
        let progress = ScanProgress {
            job_id: 3,
            workflow_id: Some("dealership".into()),
            state: "running".into(),
            stage: "tag_angles".into(),
            done: 8,
            total: 20,
            found: conrod_view::types::ScanFound {
                tagged_angles: 7,
                needs_check: 1,
                soft: 2,
                plates_visible: 3,
                ..Default::default()
            },
            pipeline: conrod_view::types::ScanPipeline {
                stages: vec![
                    stage("read", "done", 20, 20),
                    stage("sharpness", "done", 20, 20),
                    stage("tag_angles", "running", 8, 20),
                    stage("read_plates", "pending", 0, 0),
                    stage("group", "pending", 0, 20),
                    stage("pick", "pending", 0, 20),
                ],
                workers: vec![worker("tag_angles", "tag_angles", 0, 8)],
            },
            ..ScanProgress::default()
        };
        let mut dealer = album(3, "Stock 101", "scanning", 20, 0);
        dealer.scan_profile = Some("auto-dealer".into());
        crate::job_board::set_rows(vec![dealer]);
        crate::scan_live::set(progress);
        app.global::<Status>().set_active_job(3);
        app.global::<Shell>().set_job(3);
        look(&app);

        let rail = app.global::<ScanRailState>();
        let steps: Vec<String> = rail
            .get_steps()
            .iter()
            .map(|s| s.name.to_string())
            .collect();
        assert_eq!(
            steps,
            [
                "Reading photos",
                "Checking sharpness",
                "Tagging angles & sides",
                "Reading plates",
                "Grouping angles",
                "Picking keepers",
            ]
        );
        assert!(rail.get_steps().row_data(2).unwrap().experimental);
        let found: Vec<String> = rail
            .get_found()
            .iter()
            .map(|f| f.label.to_string())
            .collect();
        assert_eq!(
            found,
            [
                "Tagged angles",
                "Needs check",
                "Soft photos",
                "Plates visible"
            ]
        );

        click(&app, "Tagging angles & sides");
        assert_eq!(rail.get_picked(), "tag_angles");
        assert!(rail.get_purpose().contains("Experimental"));
        assert_eq!(app.global::<ScanWallState>().get_only(), "Only angles");
    }
}
