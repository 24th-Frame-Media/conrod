//! The Scan page's wall (`ui/panel/scan-wall.slint`): what the run finishes,
//! as it finishes.
//!
//! While the page is up the engine is asked twice a second for what came after
//! the last answer. A result goes up when its picture is decoded, a few at a
//! time, into the tile [`conrod_view::scan_wall::Ring`] gives it; a photo that
//! is being judged and a subject that is being named have their tile while the
//! model looks. Only a tile that changed is written, so the rest of the wall is
//! not drawn again.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::rc::Rc;
use std::time::{Duration, Instant};

use serde_json::json;
use slint::{ComponentHandle, Image, Model, ModelRc, VecModel};

use conrod_core::workflow::WallMode;
use conrod_view::i18n::t;
use conrod_view::scan_wall::{
    close_up, next_up, questions, subject_words, words_for_mode, Feed, Grid, Item, Key, Kind, Part,
    Question, Ring, WHOLE,
};
use conrod_view::types::ScanProgress;

use super::pictures::{Pic, Pictures};
use crate::bridge::exec::Exec;
use crate::{App, ScanBar, ScanBox, ScanCut, ScanShot, ScanTile, ScanWallState};

/// How often the engine is asked for news.
const POLL_EVERY: Duration = Duration::from_millis(500);
/// How long a result or a question waits for its picture before it goes up
/// without one.
const LATE: Duration = Duration::from_millis(1_500);
/// How long the wall may stand empty before it says why.
const EMPTY_AFTER: Duration = Duration::from_millis(1_200);
/// The most results kept waiting.
const WAITING: usize = 60;
/// A photo at least this wide fills its frame; a squarer or upright one is
/// shown whole.
const LANDSCAPE: f64 = 1.2;
/// The shapes of a tile's picture and of the close-ups under it.
const FRAME: f64 = conrod_view::scan_wall::PICTURE;
const CUT_FRAME: f64 = 1.55;
/// The least part of a photo a subject is cut out to, in widths of the photo.
const LEAST_CUT: f64 = 0.22;
const LEAST_FRAME: f64 = 0.3;
/// The close-ups a photo's tile has room for.
const CUTS: usize = 2;

/// Whose results the wall shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watch {
    pub job: i64,
    /// Only this kind: a step is picked in the list.
    pub only: Option<Kind>,
    /// What the album had before may fill the wall until the run brings more.
    /// Not while its photos are measured again: that would pass old results
    /// off as new ones.
    pub earlier: bool,
    /// Wall layout mode driven by the album's [`conrod_core::workflow::WorkflowSpec`].
    pub wall_mode: WallMode,
}

/// What a tile is about, kept while its picture may still come.
#[derive(Clone)]
enum About {
    Nothing,
    Result(Rc<Item>),
    Question(Rc<Question>),
}

/// A finished result on its way to the wall.
struct Waiting {
    item: Rc<Item>,
    since: Instant,
}

#[derive(Default)]
struct State {
    watch: Option<Watch>,
    grid: Option<Grid>,
    ring: Ring,
    about: Vec<About>,
    waiting: Vec<Waiting>,
    /// When each question was first seen that has no tile yet.
    asked: HashMap<Key, Instant>,
    /// What the next poll asks after.
    last: u64,
    polled: Option<Instant>,
    in_flight: bool,
    /// Goes up when the wall starts over, so a late answer is dropped.
    round: u64,
    /// The first answer after a start goes up at once, not a few at a time.
    filling: Option<Instant>,
    empty_since: Option<Instant>,
}

pub struct Wall {
    exec: Rc<RefCell<Option<Exec>>>,
    pictures: Rc<Pictures>,
    state: RefCell<State>,
    tiles: Rc<VecModel<ScanTile>>,
    began: Instant,
}

fn model<T: Clone + 'static>(items: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(items))
}

fn shape_of(image: &Image) -> f64 {
    let size = image.size();
    size.width.max(1) as f64 / size.height.max(1) as f64
}

fn shot(image: &Image, part: Part, fill: bool) -> ScanShot {
    ScanShot {
        picture: image.clone(),
        ready: true,
        shape: shape_of(image) as f32,
        x: part.x as f32,
        y: part.y as f32,
        w: part.w as f32,
        h: part.h as f32,
        fill,
    }
}

fn part_of([x1, y1, x2, y2]: [f64; 4]) -> Part {
    Part {
        x: x1,
        y: y1,
        w: (x2 - x1).max(0.0),
        h: (y2 - y1).max(0.0),
    }
}

/// A whole photo with its main subject in view.
fn photo_shot(image: &Image, main: Option<[f64; 4]>) -> ScanShot {
    if shape_of(image) >= LANDSCAPE {
        shot(image, main.map_or(WHOLE, part_of), true)
    } else {
        shot(image, WHOLE, false)
    }
}

/// The pictures a tile can be shown by, the best one first: a subject's own
/// close-up before the photo it is on.
fn sources(about: &About) -> Vec<(Pic, &Path)> {
    let (subject, crop, photo, thumb) = match about {
        About::Nothing => return Vec::new(),
        About::Result(item) => (
            item.id.unwrap_or_default(),
            &item.crop_path,
            item.image_id,
            &item.thumb_path,
        ),
        About::Question(question) => (
            question.key.id,
            &question.crop,
            question.image_id,
            &question.thumb,
        ),
    };
    let crop = crop
        .as_deref()
        .map(|path| (Pic::Crop(subject), Path::new(path)));
    let whole = thumb
        .as_deref()
        .map(|path| (Pic::Photo(photo), Path::new(path)));
    crop.into_iter().chain(whole).collect()
}

/// Put the picture on a tile, and for a subject-mode photo what was found on it.
fn frame(tile: &mut ScanTile, about: &About, pic: Pic, image: &Image, wall_mode: WallMode) {
    let shape = shape_of(image);
    if let Pic::Crop(_) = pic {
        tile.shot = shot(image, WHOLE, false);
        return;
    }
    let About::Result(item) = about else {
        tile.shot = photo_shot(image, None);
        return;
    };
    match item.kind {
        Kind::Number | Kind::Name => {
            let part = item
                .box_
                .map_or(WHOLE, |box_| close_up(box_, shape, FRAME, LEAST_FRAME));
            tile.shot = shot(image, part, false);
        }
        Kind::Photo | Kind::Moment | Kind::Angle => {
            let main = (wall_mode == WallMode::Subjects)
                .then(|| item.subjects.iter().find_map(|subject| subject.box_))
                .flatten();
            tile.shot = photo_shot(image, main);
        }
    }
    if item.kind == Kind::Photo && wall_mode == WallMode::Subjects {
        let found = || {
            item.subjects
                .iter()
                .filter_map(|subject| subject.box_.map(|box_| (subject, box_)))
        };
        tile.boxes = model(
            found()
                .map(|(_, box_)| {
                    let part = part_of(box_);
                    ScanBox {
                        x: part.x as f32,
                        y: part.y as f32,
                        w: part.w as f32,
                        h: part.h as f32,
                    }
                })
                .collect(),
        );
        tile.cuts = model(
            found()
                .take(CUTS)
                .map(|(subject, box_)| {
                    let part = close_up(box_, shape, CUT_FRAME, LEAST_CUT);
                    ScanCut {
                        x: part.x as f32,
                        y: part.y as f32,
                        w: part.w as f32,
                        h: part.h as f32,
                        words: subject_words(subject).into(),
                    }
                })
                .collect(),
        );
    }
}

/// The words of a tile; its picture comes from [`frame`].
fn tile_of(about: &About, wall_mode: WallMode) -> ScanTile {
    match about {
        About::Nothing => ScanTile::default(),
        About::Result(item) => {
            let said = words_for_mode(item, wall_mode);
            ScanTile {
                kind: item.kind.word().into(),
                file: item.file.as_str().into(),
                spoken: said.spoken(&item.file).into(),
                title: said.title.into(),
                quiet: said.quiet,
                lines: model(said.lines.into_iter().map(Into::into).collect()),
                bars: model(
                    said.bars
                        .into_iter()
                        .map(|bar| ScanBar {
                            words: bar.label.into(),
                            percent: bar.percent.into(),
                            share: bar.share as f32,
                            strong: bar.strong,
                        })
                        .collect(),
                ),
                corner: said.corner.into(),
                tone: said.tone.into(),
                stars: said.stars,
                ..ScanTile::default()
            }
        }
        About::Question(question) => ScanTile {
            kind: question.key.kind.word().into(),
            asking: true,
            file: question.file.as_str().into(),
            title: question.words.as_str().into(),
            corner: question.time.as_str().into(),
            spoken: format!("{}, {}", question.file, question.words).into(),
            ..ScanTile::default()
        },
    }
}

/// "Only photos", for a wall held to one kind.
fn only_words(only: Option<Kind>) -> String {
    let words = match only {
        None => return String::new(),
        Some(Kind::Photo) => "Only photos",
        Some(Kind::Number) => "Only numbers",
        Some(Kind::Moment) => "Only moments",
        Some(Kind::Name) => "Only names",
        Some(Kind::Angle) => "Only angles",
    };
    t(words, None, None)
}

/// Why nothing is on a wall held to one kind.
fn none_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Photo => "No photo has come through yet.",
        Kind::Number => "No number has been read yet.",
        Kind::Moment => "No photo has been looked at for moments yet.",
        Kind::Name => "No subject has been named yet.",
        Kind::Angle => "No angle has been tagged yet.",
    }
}

impl Wall {
    pub fn new(app: &App, exec: Rc<RefCell<Option<Exec>>>, pictures: Rc<Pictures>) -> Wall {
        let tiles = Rc::new(VecModel::default());
        app.global::<ScanWallState>()
            .set_tiles(ModelRc::from(tiles.clone()));
        Wall {
            exec,
            pictures,
            state: RefCell::new(State::default()),
            tiles,
            began: Instant::now(),
        }
    }

    fn clock(&self) -> u64 {
        self.began.elapsed().as_millis() as u64
    }

    /// The room for tiles changed: another grid where that suits it better.
    /// What is up stays where it is as far as it can.
    pub fn resized(&self, app: &App, width: f32, height: f32) {
        let grid = Grid::fitting(f64::from(width), f64::from(height));
        let mut state = self.state.borrow_mut();
        if state.grid == Some(grid) {
            return;
        }
        state.grid = Some(grid);
        let wall = app.global::<ScanWallState>();
        wall.set_columns(grid.columns as i32);
        wall.set_rows(grid.rows as i32);
        let from = state.ring.resize(grid.tiles());
        let about = std::mem::take(&mut state.about);
        state.about = from
            .iter()
            .map(|at| {
                at.and_then(|at| about.get(at).cloned())
                    .unwrap_or(About::Nothing)
            })
            .collect();
        let old: Vec<ScanTile> = self.tiles.iter().collect();
        for (at, from) in from.iter().enumerate() {
            let tile = from
                .and_then(|from| old.get(from).cloned())
                .unwrap_or_default();
            if at >= old.len() {
                self.tiles.push(tile);
            } else if *from != Some(at) {
                self.tiles.set_row_data(at, tile);
            }
        }
        for at in (from.len()..old.len()).rev() {
            self.tiles.remove(at);
        }
        // A larger wall has room for more of what there is already.
        if from.iter().any(Option::is_none) {
            state.last = 0;
            state.filling = None;
            state.polled = None;
        }
    }

    /// One look at the run: ask for news, and put up what is ready.
    /// `empty` is what the wall says while the run has brought nothing yet.
    pub fn tick(&self, app: &App, watch: Watch, progress: &ScanProgress, empty: &'static str) {
        self.follow(app, watch);
        self.ask(app);
        self.put_questions(progress, watch.only);
        self.put_results();
        self.add_pictures();
        self.take_down();
        self.say_empty(app, watch.only, empty);
    }

    /// Start over when the wall is to show something else.
    fn follow(&self, app: &App, watch: Watch) {
        if self.state.borrow().watch == Some(watch) {
            return;
        }
        self.clear(app);
        self.state.borrow_mut().watch = Some(watch);
        app.global::<ScanWallState>()
            .set_only(only_words(watch.only).into());
    }

    /// Nothing runs that the wall could show.
    pub fn clear(&self, app: &App) {
        let tiles = {
            let mut state = self.state.borrow_mut();
            if state.watch.is_none() {
                return;
            }
            let mut ring = std::mem::take(&mut state.ring);
            ring.clear();
            *state = State {
                grid: state.grid,
                about: vec![About::Nothing; ring.len()],
                ring,
                round: state.round + 1,
                ..State::default()
            };
            state.about.len()
        };
        for at in 0..tiles {
            self.write(at, ScanTile::default(), true);
        }
        let wall = app.global::<ScanWallState>();
        wall.set_only("".into());
        wall.set_empty("".into());
    }

    /// Write one tile. What comes new fades in over the picture before it.
    fn write(&self, at: usize, mut tile: ScanTile, fresh: bool) {
        let Some(before) = self.tiles.row_data(at) else {
            return;
        };
        if fresh {
            tile.serial = before.serial.wrapping_add(1);
            tile.was = before.shot;
        } else {
            tile.serial = before.serial;
            tile.was = before.was;
        }
        self.tiles.set_row_data(at, tile);
    }

    /// The best picture of `about` that is here. `None` while one is on its
    /// way; `Some(None)` when none will come.
    fn picture(&self, about: &About) -> Option<Option<(Pic, Image)>> {
        for (pic, path) in sources(about) {
            if let Some(image) = self.pictures.get(pic) {
                return Some(Some((pic, image)));
            }
            if !self.pictures.given_up(pic) {
                self.pictures.want(pic, path);
                return None;
            }
        }
        Some(None)
    }

    fn wall_mode(&self) -> WallMode {
        self.state
            .borrow()
            .watch
            .map_or(WallMode::Subjects, |watch| watch.wall_mode)
    }

    fn put(&self, at: usize, about: About) {
        let wall_mode = self.wall_mode();
        let mut tile = tile_of(&about, wall_mode);
        if let Some(Some((pic, image))) = self.picture(&about) {
            frame(&mut tile, &about, pic, &image, wall_mode);
        }
        self.write(at, tile, true);
        if let Some(slot) = self.state.borrow_mut().about.get_mut(at) {
            *slot = about;
        }
    }

    /// Ask the engine what came after the last answer.
    fn ask(&self, app: &App) {
        let (args, round) = {
            let mut state = self.state.borrow_mut();
            let (Some(watch), Some(grid)) = (state.watch, state.grid) else {
                return;
            };
            if state.in_flight || state.polled.is_some_and(|at| at.elapsed() < POLL_EVERY) {
                return;
            }
            state.in_flight = true;
            state.polled = Some(Instant::now());
            let kinds: Vec<&str> = watch.only.iter().map(|kind| kind.word()).collect();
            (
                json!({
                    "jobId": watch.job,
                    "kinds": kinds,
                    "after": state.last,
                    "limit": grid.tiles().clamp(4, WAITING),
                    "earlier": watch.earlier,
                }),
                state.round,
            )
        };
        let exec = self.exec.borrow();
        let Some(exec) = exec.as_ref() else {
            self.state.borrow_mut().in_flight = false;
            return;
        };
        exec.run_or(
            app,
            move |engine| {
                engine
                    .call("scan_feed", args)
                    .ok()
                    .and_then(|reply| serde_json::from_value::<Feed>(reply).ok())
            },
            move |_, feed| {
                if let Some(page) = super::scan::installed() {
                    page.wall.landed(round, feed);
                }
            },
            move |_| {
                if let Some(page) = super::scan::installed() {
                    page.wall.landed(round, None);
                }
            },
        );
    }

    fn landed(&self, round: u64, feed: Option<Feed>) {
        let mut state = self.state.borrow_mut();
        if state.round != round {
            return;
        }
        state.in_flight = false;
        let Some(feed) = feed else { return };
        state.last = feed.last.max(state.last);
        let now = Instant::now();
        if state.filling.is_none() && !feed.items.is_empty() {
            state.filling = Some(now);
        }
        for item in feed.items {
            // A wall that grew is filled again: what is up already stays as
            // it is.
            let same = |have: &Item| {
                *have
                    == Item {
                        seq: have.seq,
                        ..item.clone()
                    }
            };
            if state
                .about
                .iter()
                .any(|about| matches!(about, About::Result(have) if same(have)))
            {
                continue;
            }
            state
                .waiting
                .retain(|waiting| waiting.item.key() != item.key());
            state.waiting.push(Waiting {
                item: Rc::new(item),
                since: now,
            });
        }
        let over = state.waiting.len().saturating_sub(WAITING);
        state.waiting.drain(..over);
    }

    /// The photos that are judged and the subjects that are named right now.
    fn put_questions(&self, progress: &ScanProgress, only: Option<Kind>) {
        let out: Vec<Rc<Question>> = questions(progress, only).into_iter().map(Rc::new).collect();
        let now = Instant::now();
        let mut keys = Vec::new();
        for question in &out {
            let has_tile = self.state.borrow().ring.question(question.key).is_some();
            let ready = has_tile || self.picture(&About::Question(question.clone())).is_some() || {
                let mut state = self.state.borrow_mut();
                state.asked.entry(question.key).or_insert(now).elapsed() >= LATE
            };
            if ready {
                keys.push(question.key);
            }
        }
        let given = {
            let mut state = self.state.borrow_mut();
            state
                .asked
                .retain(|key, _| out.iter().any(|question| question.key == *key));
            state.ring.working(&keys, self.clock())
        };
        for (at, key) in given {
            if let Some(question) = out.iter().find(|question| question.key == key) {
                self.put(at, About::Question(question.clone()));
            }
        }
        for question in &out {
            let Some(at) = self.state.borrow().ring.question(question.key) else {
                continue;
            };
            let Some(mut tile) = self.tiles.row_data(at) else {
                continue;
            };
            if tile.corner != question.time.as_str() {
                tile.corner = question.time.as_str().into();
                self.tiles.set_row_data(at, tile);
            }
        }
    }

    /// The finished results whose picture is here, a few on every look.
    fn put_results(&self) {
        let up = {
            let mut state = self.state.borrow_mut();
            let ready: Vec<usize> = (0..state.waiting.len())
                .filter(|&at| {
                    let waiting = &state.waiting[at];
                    self.picture(&About::Result(waiting.item.clone())).is_some()
                        || waiting.since.elapsed() >= LATE
                })
                .collect();
            let tiles = state.ring.len();
            let filling = state.filling.is_some_and(|since| since.elapsed() < LATE);
            let (go, dropped) = if filling {
                (ready.len().min(tiles), ready.len().saturating_sub(tiles))
            } else {
                next_up(ready.len(), tiles.max(1))
            };
            let leave: Vec<usize> = ready.iter().copied().take(dropped + go).collect();
            let mut up = Vec::with_capacity(go);
            for (nth, at) in leave.iter().enumerate().rev() {
                let waiting = state.waiting.remove(*at);
                if nth >= dropped {
                    up.push(waiting.item);
                }
            }
            up.reverse();
            up
        };
        for item in up {
            let at = self.state.borrow_mut().ring.place(item.key());
            if let Some(at) = at {
                self.put(at, About::Result(item));
            }
        }
    }

    /// Pictures that came after their tile went up.
    fn add_pictures(&self) {
        let wall_mode = self.wall_mode();
        let about = self.state.borrow().about.clone();
        for (at, about) in about.iter().enumerate() {
            if matches!(about, About::Nothing) {
                continue;
            }
            let Some(mut tile) = self.tiles.row_data(at).filter(|tile| !tile.shot.ready) else {
                continue;
            };
            if let Some(Some((pic, image))) = self.picture(about) {
                frame(&mut tile, about, pic, &image, wall_mode);
                self.write(at, tile, false);
            }
        }
    }

    /// Questions that came to nothing leave their tile.
    fn take_down(&self) {
        let gone = {
            let now = self.clock();
            self.state.borrow_mut().ring.expire(now)
        };
        for at in gone {
            self.put(at, About::Nothing);
        }
    }

    fn say_empty(&self, app: &App, only: Option<Kind>, empty: &'static str) {
        let words = {
            let mut state = self.state.borrow_mut();
            let nothing = state
                .about
                .iter()
                .all(|about| matches!(about, About::Nothing));
            if !nothing || !state.waiting.is_empty() {
                state.empty_since = None;
                String::new()
            } else if state.empty_since.get_or_insert_with(Instant::now).elapsed() < EMPTY_AFTER {
                String::new()
            } else {
                match only.map_or(empty, none_words) {
                    "" => String::new(),
                    words => t(words, None, None),
                }
            }
        };
        app.global::<ScanWallState>().set_empty(words.into());
    }

    /// Every picture the wall shows or waits for.
    pub fn uses(&self, used: &mut HashSet<Pic>) {
        let state = self.state.borrow();
        let waiting = state
            .waiting
            .iter()
            .map(|waiting| About::Result(waiting.item.clone()));
        for about in state.about.iter().cloned().chain(waiting) {
            used.extend(sources(&about).into_iter().map(|(pic, _)| pic));
        }
    }

    /// The page is up again: what finished meanwhile fills the wall at once.
    pub fn woken(&self) {
        let mut state = self.state.borrow_mut();
        state.filling = None;
        state.polled = None;
    }
}

#[cfg(test)]
mod tests {
    use super::super::scan::installed;
    use super::super::scan::kit::*;
    use super::*;
    use conrod_view::scan_wall::{Reading, Subject};
    use slint::{Rgba8Pixel, SharedPixelBuffer};

    fn item(seq: u64, kind: &str, id: i64, more: serde_json::Value) -> Item {
        let mut item = json!({
            "seq": seq, "kind": kind, "imageId": id, "file": format!("DSC_{id}.NEF"),
        });
        for (key, value) in more.as_object().unwrap() {
            item[key] = value.clone();
        }
        serde_json::from_value(item).unwrap()
    }

    /// The engine's answer to the last question for news.
    fn news(app: &App, items: Vec<Item>) {
        let page = installed().unwrap();
        let round = page.wall.state.borrow().round;
        let last = items.iter().map(|item| item.seq).max().unwrap_or(0);
        page.wall.landed(
            round,
            Some(Feed {
                job_id: 3,
                items,
                last,
            }),
        );
        look(app);
    }

    fn up(app: &App) -> Vec<ScanTile> {
        let tiles = app.global::<ScanWallState>().get_tiles();
        tiles.iter().filter(|tile| !tile.kind.is_empty()).collect()
    }

    fn picture(width: u32, height: u32) -> Image {
        Image::from_rgba8(SharedPixelBuffer::<Rgba8Pixel>::new(width, height))
    }

    #[test]
    fn a_result_says_what_was_found_and_takes_a_tile_of_its_own() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        let number = json!({ "id": 9, "number": "27", "numberConf": 0.94 });
        let moment = json!({ "readings": [{ "label": "Close racing", "p": 0.81 }] });
        news(
            &app,
            vec![item(1, "number", 5, number), item(2, "moment", 6, moment)],
        );
        let tiles = up(&app);
        assert_eq!(tiles.len(), 2);
        assert_eq!(
            (tiles[0].title.as_str(), tiles[0].corner.as_str()),
            ("27", "Number")
        );
        let bar = tiles[1].bars.row_data(0).unwrap();
        assert_eq!(
            (bar.words.as_str(), bar.percent.as_str(), bar.strong),
            ("Close racing", "81%", true)
        );
        assert!(
            at(&app, "DSC_5.NEF, 27, 94% sure, Number").is_some(),
            "it can be read out"
        );
    }

    #[test]
    fn the_wall_stays_still_and_the_oldest_result_makes_room() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        let page = installed().unwrap();
        let tiles = page.wall.state.borrow().ring.len();
        assert!(tiles >= 6, "{tiles} tiles");
        let full = (1..=tiles as i64).map(|id| item(id as u64, "photo", id, json!({})));
        news(&app, full.collect());
        let before: Vec<String> = up(&app).iter().map(|tile| tile.file.to_string()).collect();
        assert_eq!(before.len(), tiles);
        page.wall.state.borrow_mut().filling = Some(Instant::now() - LATE);
        news(&app, vec![item(900, "photo", 900, json!({}))]);
        let after: Vec<String> = up(&app).iter().map(|tile| tile.file.to_string()).collect();
        let changed: Vec<usize> = (0..tiles).filter(|&at| before[at] != after[at]).collect();
        assert_eq!(
            changed.len(),
            1,
            "one tile changes, the rest stay where they are"
        );
        assert_eq!(before[changed[0]], "DSC_1.NEF");
        assert_eq!(after[changed[0]], "DSC_900.NEF");
    }

    #[test]
    fn a_question_has_its_tile_until_its_answer_stands_there() {
        let (app, _) = page(None, 1700.0);
        let mut progress = run();
        progress.stage = "identify:decision".into();
        progress.pipeline.workers = vec![worker("identify:decision", "judge", 0, 21)];
        follow(&app, progress.clone());
        let asked = up(&app);
        assert_eq!(asked.len(), 1);
        assert!(asked[0].asking);
        assert_eq!(
            (asked[0].title.as_str(), asked[0].corner.as_str()),
            ("Looking", "4 s")
        );
        progress.pipeline.workers[0].ms_in_step = 9_900.0;
        follow(&app, progress.clone());
        let still = up(&app);
        assert_eq!(still[0].corner, "9 s");
        assert_eq!(
            still[0].serial, asked[0].serial,
            "its seconds do not fade in"
        );

        progress.pipeline.workers.clear();
        follow(&app, progress);
        let readings = json!({ "readings": [{ "label": "Overtake", "p": 0.6 }] });
        news(&app, vec![item(1, "moment", 21, readings)]);
        let answered = up(&app);
        assert_eq!(answered.len(), 1);
        assert!(!answered[0].asking);
        assert_eq!(answered[0].bars.row_count(), 1);
    }

    #[test]
    fn a_wall_held_to_one_step_asks_for_that_kind_and_drops_late_answers() {
        let (app, engine) = page(None, 1700.0);
        follow(&app, run());
        assert_eq!(engine.sent("scan_feed")["kinds"], json!([]));
        assert_eq!(engine.sent("scan_feed")["earlier"], true);
        let page = installed().unwrap();
        let before = page.wall.state.borrow().round;
        click(&app, "Reading numbers");
        let limit = Instant::now() + Duration::from_secs(20);
        while engine.sent("scan_feed")["kinds"] != json!(["number"]) {
            assert!(Instant::now() < limit, "nobody asked for the numbers");
            std::thread::sleep(Duration::from_millis(5));
        }
        let late = item(1, "photo", 5, json!({}));
        page.wall.landed(
            before,
            Some(Feed {
                job_id: 3,
                items: vec![late],
                last: 1,
            }),
        );
        look(&app);
        assert!(up(&app).is_empty(), "an answer to the question before");
    }

    #[test]
    fn a_measured_again_album_shows_only_what_is_new() {
        let (app, engine) = page(None, 1700.0);
        app.global::<crate::Shell>().set_job(7);
        let status = app.global::<crate::Status>();
        status.set_operations(model_of(vec!["Rescanning:7".into()]));
        status.set_tasks(model_of(vec![crate::job_board::tests::rescan_task(
            150, 600,
        )]));
        rest(&app, album(7, "Wakefield", "done", 600, 600));
        assert_eq!(engine.sent("scan_feed")["earlier"], false);
    }

    #[test]
    fn an_empty_wall_says_why_after_a_moment() {
        let (app, _) = page(None, 1700.0);
        follow(&app, run());
        let wall = app.global::<ScanWallState>();
        assert_eq!(
            wall.get_empty(),
            "",
            "the first results may be on their way"
        );
        let page = installed().unwrap();
        app.global::<crate::ScanRailState>()
            .invoke_pick("identify:ocr".into());
        page.wall.state.borrow_mut().empty_since = Some(Instant::now() - EMPTY_AFTER);
        look(&app);
        assert_eq!(wall.get_empty(), "No number has been read yet.");
        news(&app, vec![item(1, "number", 5, json!({}))]);
        assert_eq!(wall.get_empty(), "");
    }

    #[test]
    fn a_smaller_window_keeps_the_newest_results() {
        let (app, engine) = page(None, 1700.0);
        follow(&app, run());
        let page = installed().unwrap();
        let tiles = page.wall.state.borrow().ring.len() as i64;
        news(
            &app,
            (1..=tiles)
                .map(|id| item(id as u64, "photo", id, json!({})))
                .collect(),
        );
        page.wall.resized(&app, 700.0, 500.0);
        let kept = up(&app);
        assert!(
            !kept.is_empty() && (kept.len() as i64) < tiles,
            "{}",
            kept.len()
        );
        assert!(kept
            .iter()
            .any(|tile| tile.file == format!("DSC_{tiles}.NEF")));
        assert!(kept.iter().all(|tile| tile.file != "DSC_1.NEF"));
        let asked = engine.all("scan_feed").len();
        page.wall.resized(&app, 1_600.0, 1_200.0);
        look(&app);
        let limit = Instant::now() + Duration::from_secs(20);
        while engine.all("scan_feed").len() == asked {
            assert!(Instant::now() < limit, "a larger wall is filled again");
            page.wall.state.borrow_mut().in_flight = false;
            look(&app);
            std::thread::sleep(Duration::from_millis(5));
        }
        assert_eq!(engine.sent("scan_feed")["after"], 0);
    }

    #[test]
    fn tiles_stand_in_the_room_side_by_side() {
        for width in [820.0, 1700.0] {
            let (app, _) = page(None, width);
            follow(&app, run());
            let tiles = installed().unwrap().wall.state.borrow().ring.len() as i64;
            news(
                &app,
                (1..=tiles)
                    .map(|id| item(id as u64, "number", id, json!({ "number": id.to_string() })))
                    .collect(),
            );
            let found: Vec<_> = (1..=tiles)
                .map(|id| at(&app, &format!("DSC_{id}.NEF, {id}, Number")).unwrap())
                .collect();
            for (nth, (place, size)) in found.iter().enumerate() {
                assert!(size.width >= 240.0 && size.height >= 120.0, "{size:?}");
                assert!(place.x + size.width <= width && place.y + size.height <= 1000.0);
                for (other, room) in &found[nth + 1..] {
                    let apart = place.x + size.width <= other.x
                        || other.x + room.width <= place.x
                        || place.y + size.height <= other.y
                        || other.y + room.height <= place.y;
                    assert!(apart, "{place:?} and {other:?} overlap");
                }
            }
        }
    }

    #[test]
    fn a_photo_shows_its_subjects_and_two_of_them_closer() {
        let subject = |id: i64| Subject {
            id,
            cls: Some("car".into()),
            conf: Some(0.9),
            box_: Some([0.1 * id as f64, 0.4, 0.1 * id as f64 + 0.2, 0.6]),
            ..Subject::default()
        };
        let mut found = item(1, "photo", 5, json!({}));
        found.subjects = (1..=3).map(subject).collect();
        let about = About::Result(Rc::new(found));
        let mut tile = tile_of(&about, WallMode::Subjects);
        frame(
            &mut tile,
            &about,
            Pic::Photo(5),
            &picture(420, 280),
            WallMode::Subjects,
        );
        assert_eq!(tile.boxes.row_count(), 3);
        assert_eq!(tile.cuts.row_count(), 2);
        assert_eq!(tile.cuts.row_data(0).unwrap().words, "Car 90%");
        assert!(tile.shot.fill, "a photograph fills its frame");
        frame(
            &mut tile,
            &about,
            Pic::Photo(5),
            &picture(280, 420),
            WallMode::Subjects,
        );
        assert!(!tile.shot.fill, "an upright one is shown whole");

        // Dealership wall mode never draws detection boxes or subject cuts.
        let mut dealer_tile = tile_of(&about, WallMode::DealershipAngles);
        frame(
            &mut dealer_tile,
            &about,
            Pic::Photo(5),
            &picture(420, 280),
            WallMode::DealershipAngles,
        );
        assert_eq!(dealer_tile.boxes.row_count(), 0);
        assert_eq!(dealer_tile.cuts.row_count(), 0);
    }

    #[test]
    fn a_subject_without_a_close_up_is_cut_out_of_its_photo() {
        let subject = json!({ "id": 9, "box": [0.4, 0.4, 0.6, 0.6], "number": "27" });
        let about = About::Result(Rc::new(item(1, "number", 5, subject)));
        let mut tile = tile_of(&about, WallMode::Subjects);
        frame(
            &mut tile,
            &about,
            Pic::Crop(9),
            &picture(600, 220),
            WallMode::Subjects,
        );
        assert!(
            tile.shot.w == 1.0 && !tile.shot.fill,
            "all of the close-up shows"
        );
        frame(
            &mut tile,
            &about,
            Pic::Photo(5),
            &picture(420, 280),
            WallMode::Subjects,
        );
        assert!(
            tile.shot.w < 0.5 && tile.shot.x > 0.2,
            "only the subject: {}",
            tile.shot.w
        );
    }

    #[test]
    fn a_moment_with_no_reading_says_so_quietly() {
        let mut nothing = item(1, "moment", 5, json!({}));
        assert!(tile_of(&About::Result(Rc::new(nothing.clone())), WallMode::Subjects).quiet);
        nothing.readings = vec![Reading {
            label: "Cornering".into(),
            p: 0.4,
        }];
        let tile = tile_of(&About::Result(Rc::new(nothing)), WallMode::Subjects);
        assert!(!tile.quiet && !tile.bars.row_data(0).unwrap().strong);
    }

    #[test]
    fn dealership_wall_renders_angle_cards_and_clean_photo_sharpness() {
        let (app, _) = page(None, 1700.0);
        let mut progress = ScanProgress {
            job_id: 3,
            workflow_id: Some("dealership".into()),
            state: "running".into(),
            stage: "tag_angles".into(),
            done: 2,
            total: 10,
            pipeline: conrod_view::types::ScanPipeline {
                stages: vec![
                    stage("read", "done", 10, 10),
                    stage("sharpness", "done", 10, 10),
                    stage("tag_angles", "running", 2, 10),
                    stage("read_plates", "pending", 0, 0),
                    stage("group", "pending", 0, 10),
                    stage("pick", "pending", 0, 10),
                ],
                workers: Vec::new(),
            },
            ..ScanProgress::default()
        };
        let mut dealer = album(3, "Stock Car", "scanning", 10, 0);
        dealer.scan_profile = Some("auto-dealer".into());
        crate::job_board::set_rows(vec![dealer]);
        progress.found.tagged_angles = 2;
        crate::scan_live::set(progress);
        app.global::<crate::Status>().set_active_job(3);
        app.global::<crate::Shell>().set_job(3);
        look(&app);

        news(
            &app,
            vec![
                item(
                    1,
                    "photo",
                    10,
                    json!({ "verdict": "sharp", "stars": 4, "subjects": [] }),
                ),
                item(
                    2,
                    "angle",
                    11,
                    json!({
                        "title": "Front 3/4 · Driver",
                        "side": "R",
                        "sideRole": "Driver",
                        "prob": 0.96,
                        "band": "high",
                        "plateVisible": true,
                        "plate": "ABC123",
                        "verdict": "sharp",
                        "stars": 4
                    }),
                ),
            ],
        );
        let tiles = up(&app);
        assert_eq!(tiles.len(), 2);
        assert_eq!(tiles[0].title.as_str(), "");
        assert_eq!(tiles[0].corner.as_str(), "Sharp");
        assert_eq!(tiles[1].kind.as_str(), "angle");
        assert_eq!(tiles[1].title.as_str(), "Front 3/4 · Driver");
        assert_eq!(tiles[1].lines.row_data(0).unwrap().as_str(), "96% sure");
        assert_eq!(tiles[1].lines.row_data(1).unwrap().as_str(), "Plate ABC123");
    }
}
