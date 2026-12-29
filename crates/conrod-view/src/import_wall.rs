//! The photos of a folder before their import: which are shown, which are
//! ticked, and the folders they are in. The engine finds them
//! (`folder_photos`); the import takes the ticked ones.

use std::collections::BTreeMap;
use std::ops::Range;
use std::path::Path;

use serde::Deserialize;

use crate::grid::{cell_width, columns, GAP, PAD};
use crate::i18n::{fmt_number, t, tn};

/// One photo, as the engine found it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FoundPhoto {
    pub name: String,
    /// The library has it already: it cannot be imported again.
    #[serde(default)]
    pub known: bool,
}

/// A folder with photos of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct FoundFolder {
    /// From the chosen folder down, `/` between; empty for the chosen folder.
    pub path: String,
    pub photos: Vec<FoundPhoto>,
}

/// A folder with photos that stands beside an album's, as the engine found it
/// (`import_places`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct Place {
    pub path: String,
    pub name: String,
    /// The folder it is in.
    pub within: String,
}

/// A line of the sheet's list of folders.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListLine {
    /// The folder the ones under it are in.
    Heading(String),
    /// A place to import from, by its number.
    Place(usize),
    /// A folder of the chosen one, by its number on the wall.
    Folder(usize),
}

/// The folders there are to import from, with what is in the chosen one, `root`,
/// where that one stands: by name among the ones beside it, else at the top. A
/// place inside it is one of its folders then, and said once.
pub fn folder_list(wall: &Wall, root: &Path, places: &[Place]) -> Vec<ListLine> {
    let mut own = Some(wall.branches.len()).filter(|lines| *lines > 0);
    let mut open = |lines: &mut Vec<ListLine>| {
        lines.extend((0..own.take().unwrap_or(0)).map(ListLine::Folder));
    };
    let path = |at: usize| Path::new(&places[at].path);
    let known =
        |at: &usize| wall.branches.len() > 1 && path(*at) != root && path(*at).starts_with(root);
    let mut lines = Vec::new();
    let all: Vec<usize> = (0..places.len()).filter(|at| !known(at)).collect();
    for beside in all.chunk_by(|a, b| places[*a].within == places[*b].within) {
        let within = &places[beside[0]].within;
        let here = root.parent() == Some(Path::new(within));
        lines.push(ListLine::Heading(tail(within)));
        for at in beside.iter().copied() {
            if here && path(at) >= root {
                open(&mut lines);
            }
            if path(at) != root || wall.branches.is_empty() {
                lines.push(ListLine::Place(at));
            }
        }
        if here {
            open(&mut lines);
        }
    }
    let mut first = Vec::new();
    open(&mut first);
    first.append(&mut lines);
    first
}

/// The end of a path: enough of it to know the folder by.
fn tail(path: &str) -> String {
    let parts: Vec<&str> = path
        .split(['/', '\\'])
        .filter(|part| !part.is_empty())
        .collect();
    parts[parts.len().saturating_sub(2)..].join("/")
}

/// Whether a photo comes along.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    On,
    Off,
    /// In the library already.
    Known,
}

/// How much of a folder is ticked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tick {
    None,
    Some,
    All,
}

struct Photo {
    folder: usize,
    name: String,
    mark: Mark,
}

/// A line of the folder list: a folder and everything under it.
struct Branch {
    name: String,
    depth: usize,
    /// Its photos, one run of the wall's.
    from: usize,
    to: usize,
}

/// A folder as the list shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderLine {
    pub name: String,
    pub depth: usize,
    pub photos: usize,
    pub tick: Tick,
    /// It has photos an import could take.
    pub open: bool,
    pub current: bool,
}

/// A photo as the wall shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tile<'a> {
    /// Which photo it is, whatever the wall is narrowed to.
    pub photo: usize,
    pub name: &'a str,
    pub mark: Mark,
}

#[derive(Default)]
pub struct Wall {
    photos: Vec<Photo>,
    /// The paths of the folders that have photos of their own.
    paths: Vec<String>,
    branches: Vec<Branch>,
    /// The folder the wall is narrowed to; the first is the chosen folder.
    branch: usize,
    new_only: bool,
    shown: Vec<usize>,
    /// Where a run of ticks starts, as a row of the wall.
    anchor: Option<usize>,
}

/// One folder on the way down, while the list is made.
#[derive(Default)]
struct Node {
    photos: Vec<FoundPhoto>,
    under: BTreeMap<String, Node>,
}

impl Wall {
    /// The photos of `folders`, all ticked but those the library has. `name` is
    /// the chosen folder's own.
    pub fn new(name: &str, folders: Vec<FoundFolder>) -> Wall {
        let mut root = Node::default();
        for folder in folders {
            let mut node = &mut root;
            for part in folder.path.split('/').filter(|part| !part.is_empty()) {
                node = node.under.entry(part.to_string()).or_default();
            }
            node.photos.extend(folder.photos);
        }
        let mut wall = Wall::default();
        wall.add(name.to_string(), String::new(), 0, root);
        // Photos the library has are only in the way of the new ones.
        wall.new_only = wall.fresh() > 0 && wall.known() > 0;
        wall.show();
        wall
    }

    fn add(&mut self, name: String, path: String, depth: usize, node: Node) {
        let at = self.branches.len();
        let from = self.photos.len();
        self.branches.push(Branch {
            name,
            depth,
            from,
            to: from,
        });
        if !node.photos.is_empty() {
            let folder = self.paths.len();
            self.paths.push(path.clone());
            self.photos
                .extend(node.photos.into_iter().map(|photo| Photo {
                    folder,
                    name: photo.name,
                    mark: if photo.known { Mark::Known } else { Mark::On },
                }));
        }
        for (mut name, mut under) in node.under {
            let mut path = joined(&path, &name);
            // A folder that only leads to another is one line with it.
            while under.photos.is_empty() && under.under.len() == 1 {
                let (next, inner) = under.under.pop_first().expect("one folder");
                path = joined(&path, &next);
                name = joined(&name, &next);
                under = inner;
            }
            self.add(name, path, depth + 1, under);
        }
        self.branches[at].to = self.photos.len();
    }

    /// Work out which photos the wall has.
    fn show(&mut self) {
        self.anchor = None;
        let (from, to) = self
            .branches
            .get(self.branch)
            .map_or((0, 0), |branch| (branch.from, branch.to));
        let new = |at: &usize| self.photos[*at].mark != Mark::Known;
        // A folder with nothing new is shown as it is, not as an empty wall.
        let new_only = self.new_only && (from..to).any(|at| new(&at));
        self.shown = (from..to).filter(|at| !new_only || new(at)).collect();
    }

    /// How many photos the wall shows.
    pub fn count(&self) -> usize {
        self.shown.len()
    }

    /// Whether there are no photos at all, shown or not.
    pub fn is_empty(&self) -> bool {
        self.photos.is_empty()
    }

    /// The photo in row `row` of the wall.
    pub fn tile(&self, row: usize) -> Option<Tile<'_>> {
        let photo = *self.shown.get(row)?;
        let Photo { name, mark, .. } = &self.photos[photo];
        Some(Tile {
            photo,
            name,
            mark: *mark,
        })
    }

    /// Where a photo is, from the chosen folder down.
    pub fn path(&self, photo: usize) -> Option<String> {
        let photo = self.photos.get(photo)?;
        Some(joined(&self.paths[photo.folder], &photo.name))
    }

    fn of(&self, mark: Mark) -> usize {
        self.photos
            .iter()
            .filter(|photo| photo.mark == mark)
            .count()
    }

    /// The photos the import takes.
    pub fn ticked(&self) -> usize {
        self.of(Mark::On)
    }

    /// The photos the library does not have, ticked or not.
    pub fn fresh(&self) -> usize {
        self.photos.len() - self.known()
    }

    pub fn known(&self) -> usize {
        self.of(Mark::Known)
    }

    /// The new photos without a tick, for the engine to leave out.
    pub fn left_out(&self) -> Vec<String> {
        (0..self.photos.len())
            .filter(|at| self.photos[*at].mark == Mark::Off)
            .filter_map(|at| self.path(at))
            .collect()
    }

    fn set(&mut self, photo: usize, on: bool) {
        let photo = &mut self.photos[photo];
        if photo.mark != Mark::Known {
            photo.mark = if on { Mark::On } else { Mark::Off };
        }
    }

    /// Take the tick away from the named photos (from the chosen folder
    /// down), leaving the rest as they stand. How a Lightroom collection or
    /// selection narrows a folder to its own photos.
    pub fn untick_paths(&mut self, paths: &[String]) {
        if paths.is_empty() {
            return;
        }
        let named: std::collections::HashSet<&str> =
            paths.iter().map(String::as_str).collect();
        for at in 0..self.photos.len() {
            if self.path(at).is_some_and(|path| named.contains(path.as_str())) {
                self.set(at, false);
            }
        }
    }

    /// Tick the photo in `row`, or take its tick away. With `run`, the rows from
    /// the last one touched to this one all come to what that one was given.
    pub fn toggle(&mut self, row: usize, run: bool) {
        let Some(&photo) = self.shown.get(row) else {
            return;
        };
        if let Some(anchor) = self.anchor.filter(|_| run) {
            let on = self.photos[self.shown[anchor]].mark == Mark::On;
            for at in anchor.min(row)..=anchor.max(row) {
                self.set(self.shown[at], on);
            }
            return;
        }
        if self.photos[photo].mark == Mark::Known {
            return;
        }
        self.set(photo, self.photos[photo].mark == Mark::Off);
        self.anchor = Some(row);
    }

    /// Tick every photo of the folder on the wall; when all have their tick, none.
    pub fn toggle_shown(&mut self) {
        self.toggle_folder(self.branch);
    }

    /// How many of the photos on the wall an import could take, and how many of
    /// those it will.
    pub fn shown_ticks(&self) -> (usize, usize) {
        let new = |mark: Mark| mark != Mark::Known;
        let marks = || self.shown.iter().map(|at| self.photos[*at].mark);
        (
            marks().filter(|mark| new(*mark)).count(),
            marks().filter(|mark| *mark == Mark::On).count(),
        )
    }

    /// How many photos the folder on the wall has, and how many of them the
    /// library has.
    pub fn in_folder(&self) -> (usize, usize) {
        let Some(branch) = self.branches.get(self.branch) else {
            return (0, 0);
        };
        let photos = &self.photos[branch.from..branch.to];
        let known = photos.iter().filter(|photo| photo.mark == Mark::Known);
        (photos.len(), known.count())
    }

    /// Whether the photos the library has are off the wall.
    pub fn new_only(&self) -> bool {
        self.new_only
    }

    pub fn show_new_only(&mut self, on: bool) {
        self.new_only = on;
        self.show();
    }

    /// The folders, the chosen one first and each under the one it is in.
    pub fn folders(&self) -> Vec<FolderLine> {
        self.branches
            .iter()
            .enumerate()
            .map(|(at, branch)| {
                let marks = || self.photos[branch.from..branch.to].iter().map(|p| p.mark);
                let new = marks().filter(|mark| *mark != Mark::Known).count();
                let on = marks().filter(|mark| *mark == Mark::On).count();
                FolderLine {
                    name: branch.name.clone(),
                    depth: branch.depth,
                    photos: branch.to - branch.from,
                    tick: match on {
                        0 => Tick::None,
                        on if on == new => Tick::All,
                        _ => Tick::Some,
                    },
                    open: new > 0,
                    current: at == self.branch,
                }
            })
            .collect()
    }

    /// Narrow the wall to one folder and what is under it.
    pub fn show_folder(&mut self, at: usize) {
        if at < self.branches.len() {
            self.branch = at;
            self.show();
        }
    }

    /// Tick a folder and all under it; one that is all ticked loses its ticks.
    pub fn toggle_folder(&mut self, at: usize) {
        let Some(tick) = self.folders().get(at).map(|line| line.tick) else {
            return;
        };
        let Branch { from, to, .. } = self.branches[at];
        for photo in from..to {
            self.set(photo, tick != Tick::All);
        }
    }
}

fn joined(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

/// The one line about the folder on the wall, beside the tick for all of it: the
/// photos an import could take, or how many of them it will once some have no
/// tick.
pub fn wall_line(wall: &Wall) -> String {
    let count = |n: usize| fmt_number(n as f64);
    let (new, on) = wall.shown_ticks();
    let (all, known) = wall.in_folder();
    if on < new {
        let some = [("on", count(on)), ("n", count(new))];
        return t("{on} of {n} selected", Some(&some), None);
    }
    let photos = |one, many, n: usize| tn(one, many, n as f64, Some(&[("n", count(n))]), None);
    match known {
        0 => photos("{n} photo", "{n} photos", all),
        _ if new > 0 => photos("{n} new photo", "{n} new photos", new),
        _ => t(
            "{photos}, all of them in your library already",
            Some(&[("photos", photos("{n} photo", "{n} photos", all))]),
            None,
        ),
    }
}

/// Between a tile's edge and its picture.
const EDGE: f32 = 8.0;
/// The line under a picture: its tick and its name.
const CAPTION: f32 = 28.0;

/// Where the tiles stand: as many in a line as fit, each with a picture in the
/// shape most cameras take.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Plan {
    pub columns: usize,
    pub width: f32,
    pub picture: f32,
    pub height: f32,
}

impl Plan {
    /// A wall `room` wide, with tiles at least `least` wide.
    pub fn new(room: f32, least: f32) -> Plan {
        let width = cell_width(room, least).floor();
        let picture = ((width - 2.0 * EDGE) * 2.0 / 3.0).round().max(0.0);
        Plan {
            columns: columns(room, least).max(1) as usize,
            width,
            picture,
            height: EDGE + picture + CAPTION,
        }
    }

    fn pitch(&self) -> f32 {
        self.height + GAP
    }

    /// The top left corner of the tile in `row`.
    pub fn place(&self, row: usize) -> (f32, f32) {
        let columns = self.columns.max(1);
        (
            PAD + (row % columns) as f32 * (self.width + GAP),
            PAD + (row / columns) as f32 * self.pitch(),
        )
    }

    /// How long a wall of `count` photos is.
    pub fn long(&self, count: usize) -> f32 {
        match count.div_ceil(self.columns.max(1)) {
            0 => 0.0,
            lines => 2.0 * PAD - GAP + lines as f32 * self.pitch(),
        }
    }

    /// The rows on a screen `high`, `down` from the top, and one line of tiles
    /// more on either side.
    pub fn window(&self, down: f32, high: f32, count: usize) -> Range<usize> {
        let columns = self.columns.max(1);
        let line = |y: f32| ((y - PAD) / self.pitch()).floor().max(0.0) as usize;
        let first = line(down).saturating_sub(1) * columns;
        let last = (line(down + high) + 2) * columns;
        first.min(count)..last.min(count)
    }

    /// How far down the wall goes to have all of the tile in `row` on screen.
    pub fn reveal(&self, row: usize, down: f32, high: f32) -> f32 {
        let top = self.place(row).1 - GAP;
        let foot = top + self.height + 2.0 * GAP;
        if top < down {
            top.max(0.0)
        } else if foot > down + high {
            foot - high
        } else {
            down
        }
    }

    /// The most rows a screen `high` ever has in [`Plan::window`].
    pub fn slots(&self, high: f32) -> usize {
        let lines = (high / self.pitch()).ceil().max(0.0) as usize + 3;
        lines * self.columns.max(1)
    }

    /// The first row that is all on screen, `down` from the top.
    pub fn first(&self, down: f32) -> usize {
        let line = ((down - PAD) / self.pitch()).ceil().max(0.0) as usize;
        line * self.columns.max(1)
    }

    /// The lines of tiles a page moves by.
    pub fn page(&self, high: f32) -> i32 {
        (high / self.pitch()).floor().max(1.0) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wall_has_only_the_tiles_on_screen_and_a_line_round_them() {
        let plan = Plan::new(1000.0, 200.0);
        assert_eq!(plan.columns, 4);
        assert_eq!(
            (plan.width, plan.picture, plan.height),
            (236.0, 147.0, 183.0)
        );
        assert_eq!(plan.place(0), (16.0, 16.0));
        assert_eq!(plan.place(5), (16.0 + 244.0, 16.0 + 191.0));
        // 9,000 photos are 2,250 lines; a screen of 600 draws six of them.
        assert_eq!(plan.long(9000), 24.0 + 2250.0 * 191.0);
        assert_eq!(plan.window(0.0, 600.0, 9000), 0..20);
        assert_eq!(plan.window(191.0 * 100.0, 600.0, 9000), 392..420);
        assert_eq!(plan.window(1e9, 600.0, 9000), 9000..9000);
        assert_eq!(plan.window(0.0, 600.0, 3), 0..3);
        assert_eq!(plan.long(0), 0.0);
        // A tile that is all on screen moves nothing; one below comes up whole.
        assert_eq!(plan.reveal(5, 0.0, 600.0), 0.0);
        let down = plan.reveal(12, 0.0, 600.0);
        assert_eq!(down, plan.place(12).1 + 183.0 + 8.0 - 600.0);
        assert_eq!(plan.reveal(0, 500.0, 600.0), 8.0);
        assert_eq!(plan.page(600.0), 3);
        // Wherever the wall stands, its window fits the tiles it was given.
        for down in 0..2000 {
            let window = plan.window(down as f32, 600.0, 9000);
            assert!(window.len() <= plan.slots(600.0), "{down}: {window:?}");
        }
        assert_eq!(plan.first(0.0), 0);
        assert_eq!(plan.first(16.0), 0);
        assert_eq!(plan.first(17.0), 4);
    }

    #[test]
    fn the_folders_beside_the_albums_open_where_they_stand() {
        let place = |name: &str, within: &str| Place {
            path: format!("{within}/{name}"),
            name: name.to_string(),
            within: within.to_string(),
        };
        let places = [
            place("friday", "/mnt/hdd/Bathurst/01_RAW"),
            place("saturday", "/mnt/hdd/Bathurst/01_RAW"),
            place("test day", "C:\\Photos"),
        ];
        let raw = || ListLine::Heading("Bathurst/01_RAW".into());
        let photos = || ListLine::Heading("C:/Photos".into());
        use ListLine::{Folder, Place as At};
        // Nothing is chosen, or what is in it is not known yet.
        let none = [raw(), At(0), At(1), photos(), At(2)];
        let list = |wall: &Wall, root: &str, places| folder_list(wall, Path::new(root), places);
        let saturday = "/mnt/hdd/Bathurst/01_RAW/saturday";
        assert_eq!(list(&Wall::default(), "", &places), none);
        assert_eq!(list(&Wall::default(), saturday, &places), none);
        // The day has three folders inside it.
        assert_eq!(
            list(&day(), saturday, &places),
            [
                raw(),
                At(0),
                Folder(0),
                Folder(1),
                Folder(2),
                Folder(3),
                photos(),
                At(2)
            ]
        );
        // One beside them that is no place itself, an album say, stands by name.
        for (chosen, at) in [("monday", 2), ("sunday", 3), ("april", 1)] {
            let mut lines = vec![raw(), At(0), At(1), photos(), At(2)];
            lines.splice(at..at, (0..4).map(Folder));
            assert_eq!(
                list(
                    &day(),
                    &format!("/mnt/hdd/Bathurst/01_RAW/{chosen}"),
                    &places
                ),
                lines
            );
        }
        // A folder from anywhere else comes first, and with it what is inside it.
        assert_eq!(
            list(&day(), "/mnt/hdd/Bathurst", &places),
            [Folder(0), Folder(1), Folder(2), Folder(3), photos(), At(2)]
        );
        let flat = Wall::new("01_RAW", vec![folder("", &["1.CR3"])]);
        assert_eq!(
            list(&flat, "/mnt/hdd/Bathurst/01_RAW", &places),
            [Folder(0), raw(), At(0), At(1), photos(), At(2)],
            "its subfolders are left out of it"
        );
        assert!(list(&Wall::default(), "", &[]).is_empty());
    }

    #[test]
    fn the_line_counts_the_photos_and_then_what_is_ticked() {
        let mut wall = day();
        assert_eq!(wall_line(&wall), "6 photos");
        wall.toggle(0, false);
        assert_eq!(wall_line(&wall), "5 of 6 selected");
        // Of the folder that is shown, as the tick in front of it.
        wall.show_folder(1);
        assert_eq!(wall_line(&wall), "2 photos");
        wall.toggle_shown();
        assert_eq!(wall_line(&wall), "0 of 2 selected");
        let mixed = || Wall::new("Day", vec![folder("", &["1.CR3*", "2.CR3", "3.CR3"])]);
        assert_eq!(wall_line(&mixed()), "2 new photos");
        let mut wall = mixed();
        wall.toggle_shown();
        assert_eq!(wall_line(&wall), "0 of 2 selected");
        let known = Wall::new("Day", vec![folder("", &["1.CR3*"])]);
        assert_eq!(
            wall_line(&known),
            "1 photo, all of them in your library already"
        );
    }

    fn folder(path: &str, names: &[&str]) -> FoundFolder {
        FoundFolder {
            path: path.to_string(),
            photos: names
                .iter()
                .map(|name| FoundPhoto {
                    name: name.trim_end_matches('*').to_string(),
                    known: name.ends_with('*'),
                })
                .collect(),
        }
    }

    fn day() -> Wall {
        Wall::new(
            "Saturday",
            vec![
                folder("", &["1.CR3", "2.CR3"]),
                folder("Card B/100EOS", &["3.CR3", "4.CR3"]),
                folder("Exports", &["1.JPG"]),
                folder("Exports/web", &["2.JPG"]),
            ],
        )
    }

    fn names(wall: &Wall) -> Vec<&str> {
        (0..wall.count())
            .filter_map(|row| wall.tile(row))
            .map(|tile| tile.name)
            .collect()
    }

    fn lines(wall: &Wall) -> Vec<(String, usize, usize, Tick)> {
        wall.folders()
            .into_iter()
            .map(|line| (line.name, line.depth, line.photos, line.tick))
            .collect()
    }

    #[test]
    fn the_folders_are_a_tree_with_everything_under_each() {
        let wall = day();
        let line = |name: &str, depth, photos| (name.to_string(), depth, photos, Tick::All);
        assert_eq!(
            lines(&wall),
            [
                line("Saturday", 0, 6),
                line("Card B/100EOS", 1, 2),
                line("Exports", 1, 2),
                line("web", 2, 1),
            ]
        );
        assert_eq!(wall.path(3).as_deref(), Some("Card B/100EOS/4.CR3"));
        assert_eq!(wall.path(5).as_deref(), Some("Exports/web/2.JPG"));
    }

    #[test]
    fn a_folder_can_be_looked_at_alone_and_left_out_whole() {
        let mut wall = day();
        wall.show_folder(2);
        assert_eq!(names(&wall), ["1.JPG", "2.JPG"]);
        wall.toggle_folder(2);
        assert_eq!(wall.ticked(), 4);
        assert_eq!(wall.left_out(), ["Exports/1.JPG", "Exports/web/2.JPG"]);
        let ticks: Vec<Tick> = lines(&wall).into_iter().map(|line| line.3).collect();
        assert_eq!(ticks, [Tick::Some, Tick::All, Tick::None, Tick::None]);
        // Part of it is ticked: a click takes all of it, the next none.
        wall.toggle_folder(0);
        assert_eq!(wall.ticked(), 6);
        wall.toggle_folder(0);
        assert_eq!(wall.ticked(), 0);
    }

    #[test]
    fn a_run_comes_to_what_its_first_photo_was_given() {
        let mut wall = day();
        wall.toggle(1, false);
        wall.toggle(4, true);
        assert_eq!(wall.ticked(), 2);
        wall.toggle(2, false);
        wall.toggle(0, true);
        assert_eq!(
            (0..6)
                .map(|row| wall.tile(row).unwrap().mark)
                .collect::<Vec<_>>(),
            [Mark::On, Mark::On, Mark::On, Mark::Off, Mark::Off, Mark::On]
        );
        assert_eq!(wall.shown_ticks(), (6, 4));
        wall.toggle_shown();
        assert!(wall.left_out().is_empty());
        wall.toggle(99, false);
        assert_eq!(wall.ticked(), 6, "no such row");
    }

    #[test]
    fn photos_the_library_has_start_off_the_wall_and_never_come_along() {
        let mut wall = Wall::new("Day", vec![folder("", &["1.CR3*", "2.CR3", "3.CR3*"])]);
        assert!(wall.new_only());
        assert_eq!(names(&wall), ["2.CR3"]);
        wall.show_new_only(false);
        assert_eq!(names(&wall), ["1.CR3", "2.CR3", "3.CR3"]);
        wall.toggle(0, false);
        wall.toggle(1, false);
        wall.toggle(2, true);
        assert_eq!(wall.tile(0).unwrap().mark, Mark::Known);
        assert_eq!((wall.ticked(), wall.fresh(), wall.known()), (0, 1, 2));
        assert_eq!(wall.in_folder(), (3, 2));
        assert_eq!(
            wall.left_out(),
            ["2.CR3"],
            "a known one needs no leaving out"
        );
        // With nothing new, what is there is shown.
        let known = Wall::new("Day", vec![folder("", &["1.CR3*"])]);
        assert!(!known.new_only());
        assert_eq!(names(&known), ["1.CR3"]);
        assert!(!known.folders()[0].open);
        let mut wall = Wall::new(
            "Days",
            vec![folder("fri", &["1.CR3*"]), folder("sat", &["2.CR3"])],
        );
        assert_eq!(names(&wall), ["2.CR3"]);
        wall.show_folder(1);
        assert_eq!(names(&wall), ["1.CR3"], "not an empty wall");
        assert_eq!(Wall::new("Day", Vec::new()).count(), 0);
    }
}
