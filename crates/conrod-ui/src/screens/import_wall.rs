//! The photos of the Import sheet: the wall of them, the folders beside it, and
//! the one photo that is looked at large.
//!
//! `conrod_view::import_wall` knows which photos there are, which of them are
//! ticked and where their tiles stand. This module draws the tiles that are on
//! screen, and reads their pictures out of the files: the library does not have
//! these photos yet, so nothing is made of them.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use slint::{ComponentHandle, Image, Model, SharedString, VecModel};

use conrod_io::drive;
use conrod_view::grid;
use conrod_view::i18n::{fmt_number, t};
use conrod_view::import_wall::{folder_list, wall_line, ListLine, Mark, Place, Plan, Tick, Wall};
use conrod_view::layout::{cell_index, cell_steps, default_cell};

use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::prepare_look;
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, MARGIN, PREFETCH, VISIBLE};
use crate::models::kept;
use crate::prefs::Prefs;
use crate::{App, ImportFolderRow, ImportTile, ImportWallState};

/// The long edges a tile's picture is made at: a wall that is made a little
/// wider goes on with the pictures it has.
const SIZES: [u32; 4] = [256, 384, 512, 768];
/// The long edge of the photo that fills the wall: all a CR3's small preview has.
const LARGE: u32 = 1620;
/// How many photos ahead are made ready while one is looked at.
const AHEAD: i64 = 2;
const THREADS: usize = 4;
const BUDGET: usize = 160 << 20;

/// What reads the pictures while the sheet is up.
struct Reader {
    service: Arc<ThumbService>,
    landed: crossbeam_channel::Receiver<ThumbEvent>,
    /// Reads from a slow drive go one at a time.
    _turns: Option<drive::Gentle>,
}

impl Reader {
    fn new(root: &Path, slow: bool) -> Reader {
        let (send, landed) = crossbeam_channel::unbounded();
        let called = Arc::new(AtomicBool::new(false));
        let settings = ThumbSettings {
            threads: THREADS,
            budget: BUDGET,
            make: prepare_look,
            ..ThumbSettings::default()
        };
        let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
        let service = ThumbService::new(settings, colors, move |event| {
            let _ = send.send(event);
            if !called.swap(true, Ordering::AcqRel) {
                let called = called.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    called.store(false, Ordering::Release);
                    super::import::pictures_landed();
                });
            }
        });
        Reader {
            service,
            landed,
            _turns: slow.then(|| drive::gentle(root)),
        }
    }
}

/// A tile's picture.
#[derive(Default)]
struct Held {
    /// The size it was last asked for at.
    px: u32,
    image: Option<Image>,
    failed: bool,
}

pub struct ImportWall {
    app: slint::Weak<App>,
    prefs: Option<Rc<RefCell<Prefs>>>,
    wall: RefCell<Wall>,
    /// The chosen folder, as the engine opened it, and whether its drive is one
    /// that is read a file at a time.
    root: RefCell<PathBuf>,
    slow: Cell<bool>,
    /// The folders beside the library's albums.
    places: RefCell<Vec<Place>>,
    /// The folder list as it is drawn, and the line the keys are on.
    lines: RefCell<Vec<ListLine>>,
    line: Cell<usize>,
    /// The sheet is up.
    shown: Cell<bool>,
    /// The wall's width and height, and the step of its size slider.
    room: Cell<(f32, f32)>,
    step: Cell<usize>,
    plan: Cell<Plan>,
    tiles: Rc<VecModel<ImportTile>>,
    /// The photo in each tile, and the pictures of all of them.
    photos: RefCell<Vec<Option<usize>>>,
    held: RefCell<HashMap<usize, Held>>,
    /// The rows and the picture size the tiles stand for. `None` has every tile
    /// looked at again.
    filled: RefCell<Option<(Range<usize>, u32)>>,
    cursor: Cell<Option<usize>>,
    look: Cell<Option<usize>>,
    /// Requests from before the wall last moved are let go of.
    epoch: Cell<u64>,
    reader: RefCell<Option<Reader>>,
}

impl ImportWall {
    pub fn new(app: &App, prefs: Option<Rc<RefCell<Prefs>>>) -> Rc<ImportWall> {
        let width = prefs.as_ref().map_or(default_cell("import"), |prefs| {
            prefs.borrow().cell("import")
        });
        Rc::new(ImportWall {
            app: app.as_weak(),
            prefs,
            wall: RefCell::default(),
            root: RefCell::default(),
            slow: Cell::new(false),
            places: RefCell::default(),
            lines: RefCell::default(),
            line: Cell::new(0),
            shown: Cell::new(false),
            room: Cell::new((0.0, 0.0)),
            step: Cell::new(cell_index("import", width)),
            plan: Cell::default(),
            tiles: Rc::new(VecModel::default()),
            photos: RefCell::default(),
            held: RefCell::default(),
            filled: RefCell::new(None),
            cursor: Cell::new(None),
            look: Cell::new(None),
            epoch: Cell::new(0),
            reader: RefCell::new(None),
        })
    }

    pub fn wire(self: &Rc<Self>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportWallState>();
        state.set_tiles(self.tiles.clone().into());
        // Each callback is one method of the wall's.
        macro_rules! on {
            ($signal:ident, |$wall:ident $(, $arg:ident)*| $body:expr) => {{
                let wall = self.clone();
                state.$signal(move |$($arg),*| {
                    let $wall = &wall;
                    $body;
                });
            }};
        }
        on!(on_resized, |wall, wide, high| wall.resized(wide, high));
        on!(on_scrolled, |wall| wall.fill());
        on!(on_tile_pointed, |wall, row| wall.point_at(row as i64));
        on!(on_tile_ticked, |wall, row, run| wall.tick(row, run));
        on!(on_tile_opened, |wall, row| wall
            .look_at(usize::try_from(row).ok(), 1));
        on!(on_look_stepped, |wall, by| wall.look_on(by as i64));
        on!(on_look_ended, |wall| wall.look_at(None, 0));
        on!(on_all_toggled, |wall| {
            wall.wall.borrow_mut().toggle_shown();
            wall.ticks_changed();
        });
        on!(on_filter_picked, |wall, which| {
            wall.wall.borrow_mut().show_new_only(which == "new");
            wall.other_photos();
        });
        on!(on_size_changed, |wall, value| wall.resize(value));
        on!(on_folder_picked, |wall, line| wall.pick_line(line as usize));
        on!(on_folder_ticked, |wall, line| wall.tick_line(line as usize));
        on!(on_folder_stepped, |wall, by| wall.step_line(by));
        on!(on_folder_named, |wall, at| {
            let line = wall.named_lines().get(at as usize).copied();
            if let Some(line) = line {
                wall.pick_line(line);
            }
        });
        on!(on_moved, |wall, along, down| wall.move_by(along, down));
        on!(on_jumped, |wall, end| {
            let count = wall.wall.borrow().count();
            wall.point_at(if end { count as i64 - 1 } else { 0 });
        });
        on!(on_paged, |wall, way| {
            let lines = wall.plan.get().page(wall.room.get().1);
            wall.move_by(0, way * lines);
        });
    }

    /// The photos an import would take, once it is known which there are.
    pub fn ticked(&self) -> Option<usize> {
        let wall = self.wall.borrow();
        (!wall.is_empty()).then(|| wall.ticked())
    }

    /// The new photos that stay out, as the engine names them.
    pub fn left_out(&self) -> Vec<String> {
        self.wall.borrow().left_out()
    }

    /// Whether there are folders inside the chosen one.
    pub fn has_subfolders(&self) -> bool {
        self.wall.borrow().folders().len() > 1
    }

    /// Put the photos of another folder on the wall, or none.
    pub fn show(&self, wall: Wall, root: PathBuf, slow: bool) {
        self.rest();
        self.wall.replace(wall);
        self.root.replace(root);
        self.slow.set(slow);
        self.other_photos();
    }

    pub fn set_places(&self, places: Vec<Place>) {
        self.places.replace(places);
        self.list();
    }

    /// The sheet came up or went down. Down, it holds no pictures and reads none.
    pub fn set_shown(&self, on: bool) {
        if self.shown.replace(on) == on {
            return;
        }
        if on {
            self.lay_out(self.top());
        } else {
            if self.look.get().is_some() {
                self.look_at(None, 0);
            }
            self.rest();
        }
    }

    /// Stop reading, and let go of every picture.
    pub fn rest(&self) {
        self.held.borrow_mut().clear();
        self.photos.borrow_mut().clear();
        self.tiles.set_vec(Vec::new());
        self.filled.replace(None);
        if let Some(reader) = self.reader.take() {
            // A decoder may be waiting for the drive; the window does not.
            std::thread::spawn(move || drop(reader));
        }
    }

    /// The wall has other photos on it than it had: start at its top.
    fn other_photos(&self) {
        self.cursor.set(None);
        if self.look.get().is_some() {
            self.look_at(None, 0);
        }
        self.lay_out(0);
        self.push();
    }

    // ---- where the tiles stand -------------------------------------------

    fn down(&self) -> f32 {
        self.app
            .upgrade()
            .map_or(0.0, |app| -app.global::<ImportWallState>().get_at())
    }

    /// The first row that is all on screen.
    fn top(&self) -> usize {
        self.plan.get().first(self.down())
    }

    fn resized(&self, wide: f32, high: f32) {
        let had = self.room.replace((wide, high));
        if had.0 != wide {
            self.lay_out(self.top());
        } else if had.1 != high {
            self.fill();
        }
    }

    fn resize(&self, value: f32) {
        let steps = cell_steps("import");
        let step = (value.round().max(0.0) as usize).min(steps.len() - 1);
        if self.step.replace(step) == step {
            return;
        }
        if let Some(prefs) = &self.prefs {
            let mut prefs = prefs.borrow_mut();
            prefs.set_cell("import", steps[step]);
            if let Err(error) = prefs.flush() {
                eprintln!("Conrod: saving the size of the import's photos: {error}");
            }
        }
        self.lay_out(self.top());
        self.push();
    }

    /// Work out where the tiles stand, with the one in row `top` in the first
    /// line on screen.
    fn lay_out(&self, top: usize) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportWallState>();
        let (wide, high) = self.room.get();
        let plan = Plan::new(wide, cell_steps("import")[self.step.get()] as f32);
        self.plan.set(plan);
        let long = plan.long(self.wall.borrow().count());
        state.set_tile_width(plan.width);
        state.set_tile_height(plan.height);
        state.set_picture_height(plan.picture);
        state.set_long(long);
        let down = if top == 0 {
            0.0
        } else {
            plan.place(top).1 - grid::GAP
        };
        state.set_at(-down.min(long - high).max(0.0));
        self.filled.replace(None);
        self.fill();
    }

    /// Give every row on screen its tile, and ask for the pictures they lack.
    fn fill(&self) {
        let Some(app) = self.app.upgrade().filter(|_| self.shown.get()) else {
            return;
        };
        let (plan, down, high) = (self.plan.get(), self.down(), self.room.get().1);
        let count = self.wall.borrow().count();
        let rows = plan.window(down, high, count);
        let wide = (plan.width * app.window().scale_factor()).ceil() as u32;
        let px = SIZES.into_iter().find(|px| *px >= wide).unwrap_or(SIZES[3]);
        let now = Some((rows.clone(), px));
        if *self.filled.borrow() == now {
            return;
        }
        self.filled.replace(now);

        // A row always has the tile its number falls on, so one that stays on
        // screen keeps its own.
        let slots = plan.slots(high).min(count);
        let mut row_of = vec![None; slots];
        for row in rows.clone() {
            row_of[row % slots] = Some(row);
        }
        let photo_of: Vec<Option<usize>> = {
            let wall = self.wall.borrow();
            row_of
                .iter()
                .map(|row| row.and_then(|row| wall.tile(row)).map(|tile| tile.photo))
                .collect()
        };
        self.held
            .borrow_mut()
            .retain(|photo, _| photo_of.contains(&Some(*photo)));
        if self.look.get().is_none() {
            let on_screen = |row: usize| {
                let y = plan.place(row).1;
                y + plan.height > down && y < down + high
            };
            self.epoch.set(self.epoch.get() + 1);
            for (row, photo) in row_of.iter().zip(&photo_of) {
                if let (Some(row), Some(photo)) = (row, photo) {
                    self.want(*photo, px, if on_screen(*row) { VISIBLE } else { MARGIN });
                }
            }
            self.forget_older();
        }
        let had = self.photos.replace(photo_of.clone());
        if had.len() != slots {
            let tiles = row_of.iter().map(|row| self.tile(*row)).collect::<Vec<_>>();
            self.tiles.set_vec(tiles);
            return;
        }
        for (slot, row) in row_of.into_iter().enumerate() {
            let tile = self.tile(row);
            if had[slot] != photo_of[slot] {
                // A tile made anew: nothing of the photo it was is left on it.
                self.tiles.remove(slot);
                self.tiles.insert(slot, tile);
            } else if self.tiles.row_data(slot).as_ref() != Some(&tile) {
                self.tiles.set_row_data(slot, tile);
            }
        }
    }

    fn tile(&self, row: Option<usize>) -> ImportTile {
        let wall = self.wall.borrow();
        let Some((row, tile)) = row.and_then(|row| Some((row, wall.tile(row)?))) else {
            return ImportTile {
                row: -1,
                ..ImportTile::default()
            };
        };
        let (x, y) = self.plan.get().place(row);
        let held = self.held.borrow();
        let held = held.get(&tile.photo);
        let picture = held.and_then(|held| held.image.clone());
        ImportTile {
            row: row as i32,
            x,
            y,
            name: tile.name.into(),
            landed: picture.is_some(),
            picture: picture.unwrap_or_default(),
            failed: held.is_some_and(|held| held.failed),
            ticked: tile.mark == Mark::On,
            known: tile.mark == Mark::Known,
        }
    }

    // ---- the pictures ----------------------------------------------------

    /// Ask for a photo's picture, unless it is here.
    fn want(&self, photo: usize, px: u32, priority: u8) {
        {
            let mut held = self.held.borrow_mut();
            let held = held.entry(photo).or_default();
            if held.failed || (held.px == px && held.image.is_some()) {
                return;
            }
            held.px = px;
        }
        self.request(photo, px, priority);
    }

    fn request(&self, photo: usize, px: u32, priority: u8) {
        let Some(path) = self.wall.borrow().path(photo) else {
            return;
        };
        let root = self.root.borrow();
        let path = path
            .split('/')
            .fold(root.clone(), |path, part| path.join(part));
        let mut reader = self.reader.borrow_mut();
        reader
            .get_or_insert_with(|| Reader::new(&root, self.slow.get()))
            .service
            .request(photo as i64, path, px, priority, self.epoch.get());
    }

    fn forget_older(&self) {
        if let Some(reader) = &*self.reader.borrow() {
            reader.service.cancel_below(self.epoch.get());
        }
    }

    /// Take in the pictures that are ready.
    pub fn drain(&self) {
        let events: Vec<ThumbEvent> = match &*self.reader.borrow() {
            Some(reader) => reader.landed.try_iter().collect(),
            None => return,
        };
        for event in events {
            let (photo, px, picture, pending) = match event {
                ThumbEvent::Ready {
                    id,
                    px,
                    picture,
                    pending,
                    ..
                } => (id as usize, px, Some(picture), pending),
                ThumbEvent::Failed {
                    id, px, pending, ..
                } => (id as usize, px, None, pending),
            };
            let image = picture.map(|picture| picture.to_image());
            if px == LARGE {
                self.show_large(photo, image);
            } else {
                self.show_small(photo, px, image);
            }
            drop(pending);
        }
    }

    fn show_small(&self, photo: usize, px: u32, image: Option<Image>) {
        {
            let mut held = self.held.borrow_mut();
            // One the wall has moved on from, or a size it no longer wants.
            let Some(held) = held.get_mut(&photo).filter(|held| held.px == px) else {
                return;
            };
            held.failed = image.is_none() && held.image.is_none();
            held.image = image.or(held.image.take());
        }
        let slot = self
            .photos
            .borrow()
            .iter()
            .position(|in_it| *in_it == Some(photo));
        let Some(slot) = slot else { return };
        let row = self.tiles.row_data(slot).map(|tile| tile.row as usize);
        self.tiles.set_row_data(slot, self.tile(row));
    }

    // ---- the keys and the pointer ----------------------------------------

    /// Take the keys to a row, and bring it on screen.
    fn point_at(&self, row: i64) {
        let count = self.wall.borrow().count() as i64;
        let Some(app) = self.app.upgrade().filter(|_| count > 0) else {
            return;
        };
        let row = row.clamp(0, count - 1) as usize;
        self.cursor.set(Some(row));
        let state = app.global::<ImportWallState>();
        state.set_cursor(row as i32);
        let down = self.down();
        let to = self.plan.get().reveal(row, down, self.room.get().1);
        if to != down {
            state.set_at(-to);
            self.fill();
        }
    }

    fn move_by(&self, along: i32, down: i32) {
        let count = self.wall.borrow().count() as i32;
        let to = match self.cursor.get() {
            Some(row) => {
                let columns = self.plan.get().columns as i32;
                grid::step(row as i32, along, down, columns, count)
            }
            None => self.top() as i32,
        };
        self.point_at(to as i64);
    }

    fn tick(&self, row: i32, run: bool) {
        let Ok(row) = usize::try_from(row) else {
            return;
        };
        self.wall.borrow_mut().toggle(row, run);
        if self.look.get().is_none() {
            self.point_at(row as i64);
        }
        self.ticks_changed();
    }

    /// Ticks have changed: on the tiles, in the list, and in what the rest of
    /// the sheet says of them.
    fn ticks_changed(&self) {
        self.filled.replace(None);
        self.fill();
        self.push();
        super::import::ticks_changed();
    }

    // ---- one photo, large ------------------------------------------------

    fn look_on(&self, by: i64) {
        let count = self.wall.borrow().count() as i64;
        let to = self.look.get().map_or(0, |row| row as i64) + by;
        if (0..count).contains(&to) {
            self.look_at(Some(to as usize), by);
        }
    }

    /// Show the photo in `row` as large as the wall allows, or go back to the
    /// wall. `way` is where the next ones are likely to be.
    fn look_at(&self, row: Option<usize>, way: i64) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportWallState>();
        let photo_at = |row: i64| {
            let wall = self.wall.borrow();
            let tile = wall.tile(usize::try_from(row).ok()?)?;
            Some(tile.photo)
        };
        let Some((row, photo)) = row.and_then(|row| Some((row, photo_at(row as i64)?))) else {
            self.look.set(None);
            state.set_look(-1);
            state.set_look_picture(Image::default());
            self.filled.replace(None);
            self.fill();
            return;
        };
        self.look.set(Some(row));
        self.point_at(row as i64);
        let small = self
            .held
            .borrow()
            .get(&photo)
            .and_then(|held| held.image.clone());
        state.set_look_picture(small.unwrap_or_default());
        self.epoch.set(self.epoch.get() + 1);
        self.request(photo, LARGE, VISIBLE);
        for next in 1..=AHEAD {
            if let Some(next) = photo_at(row as i64 + next * way) {
                self.request(next, LARGE, PREFETCH);
            }
        }
        self.forget_older();
        self.push();
        // One made ready ahead is here already.
        self.drain();
    }

    fn show_large(&self, photo: usize, image: Option<Image>) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let at = self.look.get();
        let shown = at.and_then(|row| self.wall.borrow().tile(row).map(|tile| tile.photo));
        if let Some(image) = image.filter(|_| shown == Some(photo)) {
            app.global::<ImportWallState>().set_look_picture(image);
        }
    }

    // ---- the folders -----------------------------------------------------

    /// The chosen folder among the places, by its number.
    fn chosen(&self) -> Option<usize> {
        let root = self.root.borrow();
        let places = self.places.borrow();
        places
            .iter()
            .position(|place| Path::new(&place.path) == *root)
    }

    fn pick_line(&self, line: usize) {
        let picked = self.lines.borrow().get(line).cloned();
        self.line.set(line);
        match picked {
            Some(ListLine::Place(at)) => {
                let path = self.places.borrow().get(at).map(|place| place.path.clone());
                if let Some(path) = path {
                    super::import::choose(&path);
                }
            }
            Some(ListLine::Folder(at)) => {
                self.wall.borrow_mut().show_folder(at);
                self.other_photos();
            }
            _ => {}
        }
    }

    fn tick_line(&self, line: usize) {
        let picked = self.lines.borrow().get(line).cloned();
        self.line.set(line);
        if let Some(ListLine::Folder(at)) = picked {
            self.wall.borrow_mut().toggle_folder(at);
            self.ticks_changed();
        }
    }

    /// Take the keys to the next folder of the list, past the headings.
    fn step_line(&self, by: i32) {
        let lines = self.lines.borrow();
        let mut to = self.line.get() as i64;
        loop {
            to += by.signum() as i64;
            match usize::try_from(to).ok().and_then(|to| lines.get(to)) {
                Some(ListLine::Heading(_)) => {}
                Some(_) => break,
                None => return,
            }
        }
        self.line.set(to as usize);
        if let Some(app) = self.app.upgrade() {
            app.global::<ImportWallState>().set_folder_line(to as i32);
        }
    }

    /// The lines that are folders: what a sheet without the list offers.
    fn named_lines(&self) -> Vec<usize> {
        let lines = self.lines.borrow();
        (0..lines.len())
            .filter(|at| !matches!(lines[*at], ListLine::Heading(_)))
            .collect()
    }

    fn list(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportWallState>();
        let chosen = self.chosen();
        let rows: Vec<ImportFolderRow> = {
            let (wall, places) = (self.wall.borrow(), self.places.borrow());
            let folders = wall.folders();
            let lines = folder_list(&wall, &self.root.borrow(), &places);
            let row = |line: &ListLine| match line {
                ListLine::Heading(words) => ImportFolderRow {
                    heading: true,
                    name: words.into(),
                    ..ImportFolderRow::default()
                },
                ListLine::Place(at) => {
                    let source = match places[*at].source.as_str() {
                        "lightroom" => "Lightroom",
                        "greycard" => "Greycard",
                        "darktable" => "darktable",
                        _ => "",
                    };
                    ImportFolderRow {
                        name: (&places[*at].name).into(),
                        source: source.into(),
                        current: chosen == Some(*at),
                        ..ImportFolderRow::default()
                    }
                }
                ListLine::Folder(at) => {
                    let folder = &folders[*at];
                    ImportFolderRow {
                        heading: false,
                        name: (&folder.name).into(),
                        depth: folder.depth as i32,
                        photos: fmt_number(folder.photos as f64).into(),
                        boxed: true,
                        ticked: folder.tick == Tick::All,
                        partly: folder.tick == Tick::Some,
                        open: folder.open,
                        source: "".into(),
                        current: folder.current,
                    }
                }
            };
            let rows = lines.iter().map(row).collect();
            self.lines.replace(lines);
            rows
        };
        let folders = self.named_lines();
        let names: Vec<SharedString> = folders.iter().map(|at| rows[*at].name.clone()).collect();
        let current = folders.iter().position(|at| rows[*at].current);
        // The keys start on the folder the wall shows.
        if !folders.contains(&self.line.get()) {
            self.line.set(
                current
                    .or(Some(0))
                    .and_then(|at| folders.get(at).copied())
                    .unwrap_or(0),
            );
        }
        state.set_folder_line(self.line.get() as i32);
        state.set_folders(kept(state.get_folders(), rows));
        state.set_folder_names(kept(state.get_folder_names(), names));
        state.set_folder(current.map_or(-1, |at| at as i32));
    }

    /// Everything about the wall that is not a tile.
    fn push(&self) {
        let Some(app) = self.app.upgrade() else {
            return;
        };
        let state = app.global::<ImportWallState>();
        {
            let wall = self.wall.borrow();
            let (new, on) = wall.shown_ticks();
            state.set_count(wall.count() as i32);
            state.set_line(wall_line(&wall).into());
            state.set_can_tick(new > 0);
            state.set_all_ticked(on == new);
            state.set_some_ticked(on > 0 && on < new);
            let (here, known) = wall.in_folder();
            state.set_has_known(known > 0 && known < here);
            state.set_filter(if wall.new_only() { "new" } else { "all" }.into());
            let label = |words: &str, n: usize| -> SharedString {
                t(words, Some(&[("n", fmt_number(n as f64))]), None).into()
            };
            let labels = vec![label("New {n}", here - known), label("All {n}", here)];
            state.set_filter_labels(kept(state.get_filter_labels(), labels));
            state.set_size(self.step.get() as f32);
            state.set_cursor(self.cursor.get().map_or(-1, |row| row as i32));
            if let Some((row, tile)) = self.look.get().and_then(|row| Some((row, wall.tile(row)?)))
            {
                state.set_look(row as i32);
                state.set_look_name(tile.name.into());
                state.set_look_ticked(tile.mark == Mark::On);
                state.set_look_known(tile.mark == Mark::Known);
                let (at, of) = (
                    fmt_number((row + 1) as f64),
                    fmt_number(wall.count() as f64),
                );
                state.set_look_place(format!("{at} / {of}").into());
            }
        }
        self.list();
    }
}
