//! The cull lane over a folder: read, detect, measure, rate -- in parallel,
//! reporting through the TaskHub and handing each frame out as it finishes so
//! review can start while the scan is still going.
//!
//! Port of the cull half of `conrod/pipeline.py`'s frame loop. Identification
//! (plates, numbers, the vision model) is a separate, slower lane that never
//! holds this one up.

use conrod_core::framing;
use conrod_core::profile::{ScanProfile, ShootPreset};
use conrod_core::settings::Settings;
use conrod_core::tasks::TaskHub;
use conrod_io::raw;
use conrod_vision::detect::{self, DetectOptions, Detector, Device};
use conrod_vision::imageops::{Filter, Gray, Rgb};
use conrod_vision::{exposure, framing as vis_framing, level, sharpness};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::Condvar;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Lock, recovering the data instead of panicking if a prior holder
/// panicked while holding it: a poisoned lock's data is still fine here,
/// there's no invariant a partial write could have broken.
pub fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Tests that move process-global state (`CONROD_HOME`, `CONROD_ASSETS_URL`,
/// the install tracker) take this guard so they run one at a time.
#[cfg(test)]
pub(crate) static HOME_LOCK: Mutex<()> = Mutex::new(());

/// Interchangeable model sessions that worker lanes borrow one at a time, so
/// lanes do not queue behind a single session. Every item is loaded from the
/// same files and keeps no state between calls.
pub struct Pool<T> {
    items: Vec<Mutex<T>>,
    turn: AtomicUsize,
}

impl<T> Pool<T> {
    #[cfg(test)]
    pub(crate) fn new(items: Vec<T>) -> Self {
        assert!(!items.is_empty(), "a pool needs at least one item");
        Pool {
            items: items.into_iter().map(Mutex::new).collect(),
            turn: AtomicUsize::new(0),
        }
    }

    /// A free item if there is one, else wait on the next in turn.
    pub fn lock(&self) -> MutexGuard<'_, T> {
        self.lock_noting(&|_| {})
    }

    /// [`Pool::lock`] that tells `waiting(true)` before it blocks and
    /// `waiting(false)` once it has an item again. Nothing is called when an
    /// item is free.
    pub fn lock_noting(&self, waiting: &dyn Fn(bool)) -> MutexGuard<'_, T> {
        let start = self.turn.fetch_add(1, Ordering::Relaxed);
        for k in 0..self.items.len() {
            match self.items[(start + k) % self.items.len()].try_lock() {
                Ok(guard) => return guard,
                Err(std::sync::TryLockError::Poisoned(e)) => return e.into_inner(),
                Err(std::sync::TryLockError::WouldBlock) => {}
            }
        }
        waiting(true);
        let guard = lock(&self.items[start % self.items.len()]);
        waiting(false);
        guard
    }
}

/// Any error as the string the IPC layer sends.
pub(crate) fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

/// Seconds since the Unix epoch, 0 if the clock reads before it.
pub(crate) fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

pub mod afsubject;
pub mod analyze;
pub mod bench;
#[cfg(test)]
mod blurtest;
pub mod builtin_vlm;
pub mod catalog;
pub mod catalog_marks;
pub mod commands;
pub mod composition;
pub mod copies;
pub mod copy_picks;
pub mod dealer;
pub mod decider;
pub mod desktop;
#[cfg(test)]
mod edgetest;
pub mod edits;
mod empty_view;
#[cfg(test)]
mod evaltest;
pub mod flaw;
pub mod gpu;
pub mod greycard;
pub mod housekeeping;
pub mod identify_live;
pub mod importing;
pub mod library;
pub mod lightroom;
pub mod lightroom_requests;
mod looks;
pub mod memory;
pub mod metadata;
pub mod moments;
mod ocr_gate;
pub mod operations;
pub mod pace;
#[cfg(test)]
mod pantest;
pub mod passes;
pub mod presets;
pub mod progress;
pub mod recull;
pub mod region_training;
pub mod rerun;
pub mod rescore;
pub mod review_types;
pub mod scan_feed;
pub mod seed;
pub mod selftest;
pub mod setup;
pub mod sizes;
mod spelling;
#[cfg(test)]
mod sporttest;
pub mod stage_control;
pub mod startup;
mod statistics;
pub mod taste;
#[cfg(test)]
mod testkit;
pub mod updates;
pub mod verdict;
#[cfg(test)]
mod vlmeval;
pub mod vram_fit;
pub mod watching;
pub mod worklog;

/// The file types a scan reads.
pub use conrod_io::raw::EXTENSIONS;
/// Long edge of the thumbnail handed to the UI with each frame.
pub const THUMB_EDGE: usize = 420;

/// Every frame under `root`, sorted. Prefer [`discover_files`] when the
/// paths will be stored: this raw listing also returns paths that cannot
/// be stored exactly (see [`storable_path`]).
pub fn files(root: &Path) -> Vec<PathBuf> {
    files_with_recursion(root, true)
}

/// Whether `path` can be stored exactly. The library keeps paths as UTF-8
/// text (`images.path`, `jobs.root`, the JSON sent to the window), so a
/// path whose bytes are not UTF-8 would be stored under a lossy spelling
/// naming a different, nonexistent file: every later read by that spelling
/// (EXIF headers, embedded and sidecar ratings, thumbnails, rights writes)
/// would silently miss while the frame was still marked done. Such files
/// are refused at the import boundary instead of being stored lossily.
pub fn storable_path(path: &Path) -> bool {
    path.to_str().is_some()
}

/// The honest sentence for a refused non-UTF-8 path, naming it as shown
/// lossily and saying what was not read and how to fix it.
pub fn non_utf8_path_message(path: &Path) -> String {
    format!(
        "{}: path is not valid UTF-8 (shown lossily); Conrod stores paths as UTF-8 text, so this file was not imported and any rating in it or its .xmp sidecar was not read. Rename it to a UTF-8 name and import again",
        path.display()
    )
}

/// Split paths into the ones that can be stored exactly and the ones that
/// cannot (see [`storable_path`]), preserving order.
pub fn partition_storable_paths(paths: Vec<PathBuf>) -> (Vec<PathBuf>, Vec<PathBuf>) {
    let mut keep = Vec::new();
    let mut skipped = Vec::new();
    for path in paths {
        if storable_path(&path) {
            keep.push(path);
        } else {
            skipped.push(path);
        }
    }
    (keep, skipped)
}

/// The photos under `root`, split by whether the library can store them
/// exactly: `paths` import normally, `skipped` are refused with
/// [`non_utf8_path_message`] by the caller, never silently dropped.
pub struct DiscoveredFiles {
    pub paths: Vec<PathBuf>,
    pub skipped: Vec<PathBuf>,
}

pub fn discover_files(root: &Path, recursive: bool) -> DiscoveredFiles {
    let (paths, skipped) = partition_storable_paths(files_with_recursion(root, recursive));
    DiscoveredFiles { paths, skipped }
}

/// Whether the cull reads files of this name.
pub(crate) use conrod_io::raw::is_photo;

pub fn files_with_recursion(root: &Path, recursive: bool) -> Vec<PathBuf> {
    fn walk(
        dir: &Path,
        recursive: bool,
        out: &mut Vec<PathBuf>,
        seen: &mut std::collections::HashSet<PathBuf>,
    ) {
        let Ok(canonical) = dir.canonicalize() else {
            return;
        };
        if !seen.insert(canonical) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            // The listing already says which entries are folders; `is_dir()`
            // is a stat each, 11 s over the 9,500 files of one shoot on USB.
            let is_dir = match entry.file_type() {
                Ok(t) if !t.is_symlink() => t.is_dir(),
                _ => path.is_dir(),
            };
            if is_dir {
                if recursive {
                    walk(&path, recursive, out, seen);
                }
            } else if is_photo(&path) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    walk(
        root,
        recursive,
        &mut out,
        &mut std::collections::HashSet::new(),
    );
    out.sort();
    out
}

#[derive(Debug, Clone)]
pub struct Subject {
    pub class: &'static str,
    pub conf: f32,
    /// Frame pixels.
    pub bbox: [f64; 4],
    pub sharpness: f64,
    pub panning: bool,
    pub sharp_end: &'static str,
    /// Sharpness times the framing penalty: what the stars are read from.
    pub rating: f64,
    pub stars: u8,
    /// Why the cull would drop it, or empty.
    pub cull_reason: String,
    pub features: Vec<f64>,
    pub heuristic: f64,
    pub region_type: &'static str,
    /// NIMA technical quality, 0..1; `None` when the model is off or absent.
    pub quality: Option<f64>,
    /// Frame edges this subject's box runs off (0..=4). See `framing`.
    pub cut_sides: u8,
    /// The subject's box as a share of the frame.
    pub subject_frac: f32,
    /// Room ahead minus behind along the motion direction; `None` without it.
    pub lead_room: Option<f32>,
    /// The preset's framing score for this subject, 0..1. `None` when the
    /// preset has no framing policy.
    pub framing_score: Option<f32>,
    /// The camera's focus area is elsewhere, so this is not what the frame is
    /// of (see `afsubject`): it is stored as a bystander and drives nothing.
    pub bystander: bool,
    /// This bystander was made one by the camera's focus area being the
    /// subject (rather than by another car being the main subject).
    pub af_bystander: bool,
}

#[derive(Debug, Clone)]
pub struct FrameResult {
    pub path: PathBuf,
    pub camera: String,
    pub taken: Option<f64>,
    pub size: (usize, usize),
    pub subjects: Vec<Subject>,
    /// The whole frame's own score, when there is no subject to judge.
    pub whole: Option<f64>,
    /// The frame's stars: its best subject's, else the whole frame's.
    pub stars: u8,
    pub thumb: Rgb,
    pub rating: f64,
    /// Measured exposure: the verdict is a flag, `dark_frame` the only cull.
    pub exposure: Option<exposure::Exposure>,
    /// What the pixels add up to in absolute terms: strong edges anywhere, and
    /// the clipped shares of the subject (see `flaw`).
    pub census: flaw::Census,
    /// The frame's own fault, from the census, the preset and the album's
    /// toggles: it caps `rating` and is stored as `images.flaw`.
    pub flaw: Option<flaw::Flaw>,
    /// EXIF exposure settings, so a regroup can find keep-together sets.
    pub exif: raw::Exposure,
    /// The lens as the file names it, when it names one.
    pub lens: Option<String>,
    /// The file's size on disk in bytes; 0 when it could not be read.
    pub file_size: i64,
    /// Tilt/convergence, for the presets where a crooked frame is worth
    /// flagging. `None` elsewhere.
    pub level: Option<level::Level>,
    /// Rodeo/equestrian only: how much the animal is rearing under its rider.
    pub buck: Option<f64>,
    /// The whole-frame score of a subject-less frame before its in-focus-area
    /// rescue; `None` when the detector found a subject.
    pub whole_raw: Option<f64>,
    /// How much of a panning frame is sharp, 0..1; `None` when it is not a pan.
    pub pan_share: Option<f64>,
    /// The camera's focus area as fractions of the upright frame, read from the
    /// RAW's makernote; `None` for a body or file that records none.
    pub af: Option<conrod_io::af::AfArea>,
    /// The edge-blur rating inside that area when it is the frame's subject
    /// (see `afsubject`); `None` when a detection holds it or it is unusable.
    pub af_sharpness: Option<f64>,
    /// The thumbnail is already on disk (the lane wrote it as soon as it had
    /// it, so the live view could show it); the persist step does not write it
    /// again.
    pub thumb_saved: bool,
    /// Optional prediction from the experimental Dealership Shot Tagger ONNX.
    pub dealer_tag: Option<conrod_core::dealer::DealerTag>,
}

/// What a cull lane learns about the frame it holds, told as it learns it so
/// the live view can show the frame before it is finished. Reporting only.
pub enum Live<'a> {
    /// The upright thumbnail, as soon as the preview is decoded.
    Picture(&'a Rgb),
    /// The camera's focus area, once read.
    Af(conrod_io::af::AfArea),
    /// The kept detections.
    Boxes(&'a [conrod_core::progress::LiveBox]),
    /// The frame has passed `read`, `detect` or `sharpness`.
    Stage(&'static str),
    /// The frame's rating.
    Rated {
        stars: u8,
        verdict: &'static str,
        panning: bool,
    },
}

/// The stages a cull lane carries a frame through, in the order it finishes
/// them.
const CULL_STAGES: [&str; 3] = ["read", "detect", "sharpness"];

/// What a lane needs to know about a frame before it reads it.
pub(crate) struct Pickup {
    /// The frame's database row; 0 when the scan has no database.
    pub image_id: i64,
    /// Where this frame's thumbnail goes, when the live view may write it early.
    pub thumb: Option<PathBuf>,
}

fn crop_gray(frame: &Gray, crop_box: [f64; 4]) -> Gray {
    let [x1, y1, x2, y2] = crop_box.map(|v| v.max(0.0) as usize);
    let (x2, y2) = (x2.min(frame.width), y2.min(frame.height));
    let (x1, y1) = (x1.min(x2), y1.min(y2));
    let mut data = Vec::with_capacity((x2 - x1) * (y2 - y1));
    for y in y1..y2 {
        data.extend_from_slice(&frame.data[y * frame.width + x1..y * frame.width + x2]);
    }
    Gray::new(x2 - x1, y2 - y1, data)
}

/// Crop `grey` to `crop_box`, resizing only when upscaling below `crop_min_edge`
/// or when downscaling above `crop_max_edge` for a learned sharpness model
/// (`sharpness::measure` shrinks larger crops straight to `WORKING_EDGE`).
fn cut_gray(grey: &Gray, crop_box: [f64; 4], settings: &Settings, has_model: bool) -> Gray {
    let crop = crop_gray(grey, crop_box);
    let longest = crop.width.max(crop.height) as f64;
    if longest <= 0.0 {
        return crop;
    }
    let (lo, hi) = (settings.crop_min_edge as f64, settings.crop_max_edge as f64);
    let scale = if longest < lo {
        lo / longest
    } else if has_model && longest > hi {
        hi / longest
    } else {
        return crop;
    };
    let w = ((crop.width as f64 * scale) as usize).max(1);
    let h = ((crop.height as f64 * scale) as usize).max(1);
    crop.resize(w, h, Filter::Lanczos)
}

/// detect.py's `cut`: native resolution, resized only to keep the longest
/// edge within the crop limits.
#[doc(hidden)]
pub fn cut(frame: &Rgb, crop_box: [f64; 4], settings: &Settings) -> Rgb {
    let [x1, y1, x2, y2] = crop_box.map(|v| v as usize);
    let crop = frame.crop(x1, y1, x2, y2);
    let longest = crop.width.max(crop.height) as f64;
    let (lo, hi) = (settings.crop_min_edge as f64, settings.crop_max_edge as f64);
    let scale = if longest < lo {
        lo / longest
    } else if longest > hi {
        hi / longest
    } else {
        return crop;
    };
    let w = ((crop.width as f64 * scale) as usize).max(1);
    let h = ((crop.height as f64 * scale) as usize).max(1);
    crop.resize(w, h, Filter::Lanczos)
}

fn thumbnail(frame: &Rgb) -> Rgb {
    let scale = THUMB_EDGE as f64 / frame.width.max(frame.height) as f64;
    if scale >= 1.0 {
        return frame.clone();
    }
    let w = ((frame.width as f64 * scale).round() as usize).max(1);
    let h = ((frame.height as f64 * scale).round() as usize).max(1);
    // Box-shrink first: a 7000 px frame straight through Lanczos is slow and
    // the thumbnail does not need it.
    frame
        .resize_cv2_linear(w * 2, h * 2)
        .resize(w, h, Filter::Bilinear)
}

/// Which framing terms the preset cares about, if any. Composition decides
/// between frames in sport (lead room) and in portraits and events (size and
/// centring); elsewhere the score is measured but does not rank.
pub(crate) fn framing_policy(preset: ShootPreset) -> Option<vis_framing::FramingPolicy> {
    use ShootPreset::*;
    match preset {
        Motorsport | MotorsportBurnouts | MotorsportTrack | MotorsportRally | MotorsportMeet
        | MotorsportDrift | MotorsportDrag | MotorsportBikeRoad | MotorsportBikeDirt
        | MotorsportBikeStunt | MotorsportBikeMeet | SportField | SportCourt | SportRodeo
        | SportEquestrian | SportCycling | SportAction | WildlifeBirds | WildlifeMammals
        | Aviation | AutoDealer | HeavyVehicle => Some(vis_framing::FramingPolicy::sport()),
        // People in the street: the portrait framing (head room, no lead room)
        // reads better than the sport one.
        Street => Some(vis_framing::FramingPolicy::portrait()),
        // Trains and ships are scenes; framing ranking stays off. Rail and
        // maritime get their own models later, and their framing with them.
        Portrait | PortraitGroup | PortraitCouple | PortraitPets | Wedding | Event | EventShows
        | EventParties => Some(vis_framing::FramingPolicy::portrait()),
        _ => None,
    }
}

/// The motion a frame's own pan measure supplies to framing: the axis the
/// background is smeared along (degrees clockwise from image-right) on a frame
/// the pan flag calls a pan, and nothing on any other frame. A single frame
/// cannot say which way along that line the subject travelled -- motion blur is
/// symmetric -- so the axis is passed as an axis, and lead room is measured on
/// the side with the room rather than on a guessed direction.
pub(crate) fn pan_motion(
    panning: bool,
    pan: Option<conrod_vision::streaks::Pan>,
) -> Option<vis_framing::Motion> {
    panning.then(|| vis_framing::Motion::AxisDeg(pan.map_or(0.0, |p| p.axis_deg)))
}

fn options(settings: &Settings, _profile: ScanProfile) -> DetectOptions {
    detect_options(settings)
}

/// What the detector is asked for in this album: the lanes' own answer
/// (preset policy plus the album's overrides), never a hardcoded list.
#[doc(hidden)]
pub fn detect_options(settings: &Settings) -> DetectOptions {
    let preset = ShootPreset::parse(&settings.scan_profile);
    let lanes = settings.lanes();
    let mut classes = Vec::new();
    if lanes.vehicles {
        // A preset whose vehicles are not cars (aircraft, bicycles) names
        // its own classes; otherwise the album's car / bike / truck switches.
        if lanes.vehicle_classes.is_empty() {
            let mut wanted = settings.vehicle_classes();
            // Motorsport treats car, bus and truck as one subject: a race car
            // the detector labels a truck (or a bus) is never dropped because
            // the album switched trucks off, or a truck because cars are off.
            // The label stays a hint; the box is a vehicle either way.
            if preset.profile() == ScanProfile::Motorsport
                && wanted.iter().any(|class| matches!(class, 2 | 5 | 7))
            {
                for class in [2, 5, 7] {
                    if !wanted.contains(&class) {
                        wanted.push(class);
                    }
                }
            }
            classes.extend(wanted);
        } else {
            classes.extend(lanes.vehicle_classes.iter().copied());
        }
    }
    if lanes.people {
        classes.push(detect::PERSON);
    }
    if lanes.animals {
        classes.extend(detect::ANIMALS);
    }
    DetectOptions {
        conf: settings.detect_conf as f32,
        classes,
        min_box_fraction: preset.min_box_fraction(settings.min_box_fraction),
        max_per_frame: preset.max_subjects(settings.max_vehicles_per_frame.max(1) as usize),
        crop_padding: settings.crop_padding,
        dominant_subject_fraction: settings.dominant_subject_fraction,
        ..DetectOptions::default()
    }
}

/// The frame's rating: the best subject of the first kind its priority finds.
/// Subjects are `(region_type, bbox, rating)`.
pub(crate) fn frame_rating(
    lanes: &conrod_core::profile::Lanes,
    subjects: &[(&str, [f64; 4], f64)],
    whole: Option<f64>,
) -> f64 {
    use conrod_core::profile::{main_subject, Subject as Kind};
    let kind_of = |region: &str| match region {
        "person" => Some(Kind::Person),
        "vehicle" => Some(Kind::Vehicle),
        _ => None,
    };
    let main = main_subject(subjects.iter().filter_map(|(region, [x0, y0, x1, y1], _)| {
        kind_of(region).map(|k| (k, (x1 - x0) * (y1 - y0)))
    }));
    lanes
        .frame_priority(main)
        .iter()
        .find_map(|kind| {
            if *kind == Kind::WholeFrame {
                return whole;
            }
            let name = crate::passes::region_name(*kind);
            let scores = subjects.iter().filter(|s| s.0 == name).map(|s| s.2);
            scores.max_by(f64::total_cmp)
        })
        .unwrap_or(0.0)
}

/// What a frame with no detected subject is rated on.
#[doc(hidden)]
pub struct BareFrame {
    /// The rating such a frame gets on its own: its in-focus area, so a sharp
    /// detail over a deliberately soft background is not "blurred".
    pub score: Option<f64>,
    /// The whole frame's score with no rescue: what the frame is rated on when
    /// its burst shows the detector simply missed the subject.
    pub whole: Option<f64>,
}

/// One function rates every subject-less frame, so the scan and a re-score
/// cannot disagree about it. `af_subject` is the camera's focus area's score
/// when that area *is* the subject (`afsubject::apply`/`decide`); it is the
/// only word on what such a frame is of, so a sharp fence, gantry or spectator
/// elsewhere must not stand in for it.
#[doc(hidden)]
pub fn bare_frame(grey: &Gray, strictness: &str, af_subject: Option<f64>) -> BareFrame {
    let focus = sharpness::measure(grey, None, None);
    // The raw whole-frame score is kept before any rescue: a burst where the
    // other frames have a subject rates the missed frame on this.
    let whole = focus.measured.then_some(focus.score);
    let focal = sharpness::focal_score(grey);
    let score = if let Some(af) = af_subject {
        // The camera focused here, and the detector found nothing: this area
        // is the subject. Any sharp detail outside it is foreground or
        // background, not evidence that the intended subject is sharp.
        Some(af)
    } else if focus.panning {
        // A pan is rated on the picture, and its cap is the whole point: the
        // car is sharp, the frame around it is not, and "how much of the frame
        // is sharp" decides the stars. The detail-shot rescue must not undo
        // that -- the car's own sharp detail is exactly what focal_score finds.
        sharpness::subjectless_score(&focus, None)
    } else {
        // Nothing to judge: rate the frame on its in-focus area, so a sharp
        // detail against a deliberately blurred background is not "blurred".
        //
        // Flat subject matter -- an empty wall, a worktop, a ceiling -- has
        // too little texture for either tile ratio, and a sharp interior
        // frame reads as soft. The edge blur asks only whether any edge is
        // sharp, which is the same question `focal_score` asks of the tiles.
        //
        // It must hold in every measured direction, not just the one that
        // happens to be crisp: a horizontally smeared subject still has sharp
        // vertical edges, and a fence has one crisp direction. Using the
        // best direction alone let those frames read perfectly sharp. Where
        // only one direction is measurable (a genuinely flat subject), that
        // direction is all there is, so it stands.
        let edges = conrod_vision::edgeblur::measure(grey, None);
        let directions = edges.dirs.iter().filter(|sigma| sigma.is_finite()).count();
        let sigma = if directions >= 2 {
            edges.sigma_worst
        } else {
            edges.sigma_best
        };
        let edge = sharpness::rating_from_blur(
            conrod_vision::edgeblur::at_reference(sigma, grey.width.max(grey.height)),
            sharpness::BlurStrictness::parse(strictness),
        );
        let mut score = sharpness::subjectless_score(&focus, focal);
        if let Some(edge) = edge {
            score = Some(score.map_or(edge, |s| s.max(edge)));
        }
        score
    };
    BareFrame { score, whole }
}

/// Subjectless shallow-DOF-safe sharpness rating (`SharpnessMode::FrameFocal`):
/// `max(whole_tile, focal_score 12x12 6th-best, edge_blur_rating)` with optional
/// AF-box rescue (AF may raise a crisp focal area, never lowering a crisp frame).
/// Never applies vehicle-interior `motion::blur_cap` or `Obstruction::SharpForeground`.
pub(crate) fn rate_frame_focal(
    grey: &Gray,
    strictness: sharpness::BlurStrictness,
    af_sharpness: Option<f64>,
) -> BareFrame {
    let focus = sharpness::measure(grey, None, None);
    let whole = (focus.measured && focus.score.is_finite()).then_some(focus.score);
    let focal = sharpness::focal_score(grey).filter(|v| v.is_finite());
    let edges = conrod_vision::edgeblur::measure(grey, None);
    let edge = if edges.flat() {
        None
    } else {
        let directions = edges.dirs.iter().filter(|sigma| sigma.is_finite()).count();
        let sigma = if directions >= 2 {
            edges.sigma_worst
        } else {
            edges.sigma_best
        };
        sharpness::rating_from_blur(
            conrod_vision::edgeblur::at_reference(sigma, grey.width.max(grey.height)),
            strictness,
        )
    };
    let af = af_sharpness.filter(|v| v.is_finite());
    let score = [whole, focal, edge, af]
        .into_iter()
        .flatten()
        .reduce(f64::max);
    BareFrame { score, whole }
}

/// What a subject's edge blur reads, in native pixels at
/// [`conrod_vision::edgeblur::REFERENCE_EDGE`].
#[doc(hidden)]
#[derive(Debug, Clone, Copy)]
pub struct SubjectBlur {
    /// The whole detector box.
    pub whole: f64,
    /// The box's centre 60% (20%..80% on each axis); NaN when too small to
    /// measure.
    pub centre: f64,
    /// The worse of the two, which is what a subject's score is derived from.
    pub worst: f64,
    /// How strong the whole box's strongest edges are
    /// (`EdgeBlur::contrast`, 0..255 luma units); NaN when unmeasured.
    pub contrast: f64,
}

/// Edge contrast (`EdgeBlur::contrast`) of a subject's box under which the
/// subject is smeared, whatever its sigma says. The sigma is relative to the
/// box's own strongest edges, so on a car shaken all over the faint streaks
/// left behind read as crisp edges (CHB_7122: sigma 0.84 px, rated four stars,
/// contrast 8.1). Every in-focus subject of the rated Challenge Bathurst set
/// read 14 or more (main subjects 33-72).
pub const SMEARED_CONTRAST: f64 = 12.0;

/// What a subject is scored on: its edge blur, in native pixels at
/// [`conrod_vision::edgeblur::REFERENCE_EDGE`], taken as the worse of the whole
/// detector box and the box's centre 60% (20%..80% of the box on each axis,
/// clamped to the frame).
///
/// The subject's body sits at the centre of its box; a sharp wall, road or
/// crowd behind the subject sits in the box's margins. Reading only the whole
/// box lets that background vouch for a blurred subject (a heavily blurred car
/// against a sharp sponsor banner measured 0.98 that way), so the centre is
/// measured too and the larger sigma -- the worse of the two -- is the answer.
/// This can only lower a subject whose centre is blurred: the centre of a sharp
/// subject is sharp too, so the subject is never penalised for the margin it
/// happens to sit against. A centre too small to measure (NaN, or a region that
/// clamps empty) keeps the whole-box value. A patch with no edges above the
/// noise floor (`EdgeBlur::flat`, contrast under
/// [`conrod_vision::edgeblur::MIN_CONTRAST`]) is unmeasured rather than sharp:
/// otherwise its relative floor pins sigma at the minimum and a completely
/// blurred subject is praised for it.
#[doc(hidden)]
pub fn subject_blur(grey: &Gray, bbox: [f64; 4], long_edge: usize) -> SubjectBlur {
    let (fw, fh) = (grey.width, grey.height);
    let px = |v: f64, edge: usize| (v.max(0.0) as usize).min(edge);
    let (x0, y0) = (px(bbox[0], fw), px(bbox[1], fh));
    let (x1, y1) = (px(bbox[2], fw).max(x0), px(bbox[3], fh).max(y0));
    let between = |a: usize, b: usize, t: f64| a + ((b - a) as f64 * t) as usize;
    // A patch with no edges above the noise floor (a completely blurred or
    // featureless subject) must read as *unmeasured*, not as perfectly sharp:
    // its relative edge floor otherwise pins sigma to the minimum.
    let edges = conrod_vision::edgeblur::measure(grey, Some([x0, y0, x1, y1]));
    let contrast = edges.contrast;
    let whole = if edges.flat() {
        f64::NAN
    } else {
        edges.sigma_worst_at_reference(long_edge)
    };
    let edges = conrod_vision::edgeblur::measure(
        grey,
        Some([
            between(x0, x1, 0.2),
            between(y0, y1, 0.2),
            between(x0, x1, 0.8),
            between(y0, y1, 0.8),
        ]),
    );
    let centre = if edges.flat() {
        f64::NAN
    } else {
        edges.sigma_worst_at_reference(long_edge)
    };
    // `f64::max` ignores a NaN, so the centre keeps the whole-box value when it
    // could not be measured, and an unmeasured whole box leaves the centre.
    let worst = if centre.is_nan() {
        whole
    } else {
        whole.max(centre)
    };
    SubjectBlur {
        whole,
        centre,
        worst,
        contrast,
    }
}

/// Whether a measured subject is smeared: its strongest edges are too faint to
/// be in focus (see [`SMEARED_CONTRAST`]). A flat box (no edges at all) is
/// unmeasured, not smeared, and an unmeasured contrast is never smeared.
pub(crate) fn smeared(blur: &SubjectBlur) -> bool {
    blur.contrast >= conrod_vision::edgeblur::MIN_CONTRAST && blur.contrast < SMEARED_CONTRAST
}

/// The edge-blur rating of a pixel box of the native luma, at the album's
/// strictness. `None` when the box cannot be judged: no edges, or only the
/// noise floor (`EdgeBlur::flat`), where the relative edge floor pins sigma at
/// the minimum and a completely blurred patch would read as perfectly sharp.
pub(crate) fn box_rating(grey: &Gray, region: [usize; 4], strictness: &str) -> Option<f64> {
    let edges = conrod_vision::edgeblur::measure(grey, Some(region));
    if edges.flat() {
        return None;
    }
    sharpness::rating_from_blur(
        edges.sigma_worst_at_reference(grey.width.max(grey.height)),
        sharpness::BlurStrictness::parse(strictness),
    )
}

/// Replace a detected subject's tile score with its edge-blur rating, exactly
/// as the scan does and a re-score must: the worse of the detector box and its
/// centre 60% (the centre only when the tiles already suspect softness), then
/// the camera's focus area as a second opinion that can only lower it. Returns
/// whether the subject could be measured at all; one that cannot is neither
/// rated nor culled (the callers leave it out).
///
/// `af_opinion_area` is `afsubject::opinion`'s answer: usable and big enough.
pub(crate) fn rate_detected(
    focus: &mut sharpness::Sharpness,
    grey: &Gray,
    bbox: [f64; 4],
    af_opinion_area: Option<[f64; 4]>,
    strictness: &str,
) -> bool {
    let mut measured = focus.measured;
    let tile = focus.score;
    let blur = subject_blur(grey, bbox, grey.width.max(grey.height));
    // The centre is consulted only when the tiles already suspect softness: a
    // texture-poor but sharp body reads soft at the centre (its edge floor is
    // region-relative), and asking it unasked demoted a crisp frame from 1.000
    // to 0.797.
    let worst = if tile < 0.80 { blur.worst } else { blur.whole };
    let detection =
        sharpness::rating_from_blur(worst, sharpness::BlurStrictness::parse(strictness));
    // The camera's focus area, when it sits on this subject and is big enough
    // to measure one with, is a second opinion that can only lower the score
    // (see `afsubject`).
    let af_opinion = af_opinion_area
        .filter(|af| afsubject::holds_middle(bbox, *af))
        .and_then(|af| afsubject::rate_box(grey, af, strictness));
    if let Some(score) = rescore::second_opinion(detection, af_opinion) {
        // The tile score is not used to overrule this one: it is measured on
        // the downscaled crop, so it is not comparable with the native edge
        // census. It only decides whether the centre was consulted.
        focus.score = score;
        measured = true;
    } else if measured
        && blur.contrast.is_finite()
        && blur.contrast < conrod_vision::edgeblur::MIN_CONTRAST
    {
        // A subject whose native gradients collapsed below MIN_CONTRAST is
        // severely obliterated blur; do not let an inflated 1024 px tile score
        // stand in for it.
        focus.score = focus.score.min(flaw::BLURRED_CAP);
    }
    if measured && smeared(&blur) {
        focus.score = focus.score.min(flaw::BLURRED_CAP);
    }
    measured
}

/// Apply native directional motion-blur capping, background pan detection,
/// native pan sharp-end selection, and foreground obstruction capping to a
/// measured subject. Shared verbatim by `rate_detection` (scan) and
/// `rescore::measure_frame` (rescore) so the two cannot disagree.
pub(crate) fn finalize_detected_focus(
    focus: &mut sharpness::Sharpness,
    grey: &Gray,
    bbox: [f64; 4],
    region: &str,
    pan_ok: bool,
    settings: &Settings,
    strictness: &str,
) -> Option<conrod_vision::streaks::Pan> {
    let long_edge = grey.width.max(grey.height);
    // One measurement answers both the pan flag and the streak axis (which
    // also guides pan sharp-end detection and framing lead room).
    let pan = conrod_vision::streaks::background_pan(grey, bbox);
    let pan_axis = pan.filter(|p| p.consistency >= 0.5).map(|p| p.axis_deg);

    // Native directional structure-function check on vehicles: catches heavy
    // blur and directional motion smear (including busy/dotted liveries) that
    // fool edgeblur's 20th-percentile local NMS ridges. Evaluated BEFORE the
    // pan flag so a horribly blurred missed pan is never excused as a pan.
    // Always along the horizontal: the axis read off a close-up's background
    // is a guess, and following it rejected sharp frames.
    if region != "person" && !focus.learned {
        let motion = conrod_vision::motion::measure(grey, bbox, long_edge, None);
        if let Some(cap) =
            conrod_vision::motion::blur_cap(&motion, sharpness::BlurStrictness::parse(strictness))
        {
            focus.score = focus.score.min(cap);
        }
    }

    let subject_not_blurred =
        sharpness::verdict_for(focus.score, settings.sharp_at, settings.blurred_below) != "blurred";
    focus.panning = pan_ok
        && subject_not_blurred
        && pan.is_some_and(|p| p.coherence >= conrod_vision::streaks::PAN_COHERENCE);

    // On a held pan, replace the 1024 px isotropic tile-band guess with native
    // directional blur along the pan axis across the vertically-trimmed body.
    if focus.panning {
        focus.sharp_end = conrod_vision::motion::pan_sharp_end(grey, bbox, long_edge, pan_axis);
    }

    // A foreground edge crossed over the body -- a fence, armco, pole or
    // marshal in front -- is not the car, whether the foreground is sharp or
    // defocused. A sharp strip over a soft box is as often a close-up's plane
    // of focus, so it stays at the same cap; a car that is itself smeared was
    // capped above.
    if region != "person" && !focus.panning && sharpness::obstructed(grey, Some(bbox)) == Some(true)
    {
        focus.score = focus.score.min(flaw::OBSTRUCTION_CAP);
    }
    pan
}

/// The rodeo / equestrian rider-on-animal union box, rated on its whole-box
/// edge blur. `None` when the box is too small or cannot be judged.
pub(crate) fn rider_rating(grey: &Gray, bbox: [f64; 4], strictness: &str) -> Option<f64> {
    let (fw, fh) = (grey.width, grey.height);
    let region = [
        (bbox[0].max(0.0) as usize).min(fw),
        (bbox[1].max(0.0) as usize).min(fh),
        (bbox[2].max(0.0) as usize).min(fw),
        (bbox[3].max(0.0) as usize).min(fh),
    ];
    if region[2] > region[0] + 8 && region[3] > region[1] + 8 {
        box_rating(grey, region, strictness)
    } else {
        None
    }
}

/// The class a scan stores for the synthetic rider-on-animal subject, so a
/// re-score knows the row and rates it by [`rider_rating`], not as a person.
pub(crate) const RIDER_CLASS: &str = "rider";

/// What a scan reads of a rodeo or equestrian frame beyond its detections: how
/// much the animal is rearing, and the rider-on-animal subject (the pair's
/// union box, so a rating sees the animal's head and the rider's hat).
pub(crate) fn rodeo_read(
    grey: &Gray,
    found: &[detect::Detection],
    settings: &Settings,
    strictness: &str,
) -> (Option<f64>, Option<Subject>) {
    let people: Vec<conrod_core::sport::Det> = found
        .iter()
        .filter(|d| d.class_id == detect::PERSON)
        .map(|d| (d.class_id, d.conf, d.bbox))
        .collect();
    let animals: Vec<conrod_core::sport::Det> = found
        .iter()
        .filter(|d| conrod_core::sport::ANIMALS.contains(&d.class_id))
        .map(|d| (d.class_id, d.conf, d.bbox))
        .collect();
    let Some(rider) = conrod_core::sport::rider_on_animal(&people, &animals) else {
        return (None, None);
    };
    let buck =
        conrod_core::sport::buck_score(&rider, animals[rider.animal].2, people[rider.person].2);
    // Only the pair is synthetic. A lone animal or person is already a
    // detection, rated by the detection pipeline like any other.
    let Some(conrod_core::sport::RodeoSubject::Rider { bbox, .. }) =
        conrod_core::sport::rodeo_subject(&people, &animals)
    else {
        return (Some(buck), None);
    };
    // A rider that cannot be measured is left out (never a "1 star" cull).
    let Some(score) = rider_rating(grey, bbox, strictness) else {
        return (Some(buck), None);
    };
    let stars = sharpness::stars_for(score);
    (
        Some(buck),
        Some(Subject {
            class: RIDER_CLASS,
            conf: 1.0,
            bbox,
            sharpness: score,
            panning: false,
            sharp_end: "subject",
            rating: score,
            stars,
            cull_reason: rider_cull_reason(stars, settings),
            features: Vec::new(),
            heuristic: score,
            region_type: "person",
            quality: None,
            cut_sides: 0,
            subject_frac: 0.0,
            lead_room: None,
            framing_score: None,
            bystander: false,
            af_bystander: false,
        }),
    )
}

/// "2 stars", "1 star": the cull reason of a subject under the star floor.
pub(crate) fn star_reason(stars: u8) -> String {
    format!("{stars} star{}", if stars == 1 { "" } else { "s" })
}

/// The rider-on-animal subject is culled on the star floor alone.
pub(crate) fn rider_cull_reason(stars: u8, settings: &Settings) -> String {
    if (settings.auto_reject_below_stars as u8) > stars {
        star_reason(stars)
    } else {
        String::new()
    }
}

/// Whether a detected vehicle or person is culled. `verdict` is `rating_for`'s
/// ("poor" is blurred), `cut` the frame-edge description of a vehicle the
/// frame edge cuts off. A condition report (`deliver_most`) keeps nearly
/// everything: only a subject that is clearly out of focus goes, never one
/// that is merely soft or a held pan.
pub(crate) fn subject_cull_reason(
    settings: &Settings,
    deliver_most: bool,
    stars: u8,
    verdict: &str,
    panning: bool,
    cut: Option<String>,
) -> String {
    let blurred = settings.cull_blurred && verdict == "poor" && !panning;
    if deliver_most {
        if blurred {
            "too blurred".into()
        } else {
            String::new()
        }
    } else if (settings.auto_reject_below_stars as u8) > stars {
        star_reason(stars)
    } else if blurred {
        cut.unwrap_or_else(|| "too blurred".into())
    } else {
        String::new()
    }
}

/// A pan's frame rating says how the picture reads: capped by how much of the
/// frame is sharp. The subjects keep their own ratings, which is what picks the
/// keeper of a burst.
pub(crate) fn pan_capped(rating: f64, panning: bool, share: Option<f64>) -> f64 {
    match share {
        Some(share) if panning => rating.min(sharpness::pan_share_cap(share)),
        _ => rating,
    }
}

/// The frame's rating as a scan stores it, and a re-score or a re-rate must
/// store it again: the best subject of the first kind its priority finds, a
/// pan's rating capped by how much of the frame is sharp, then the camera's
/// focus area rescuing it (never lowering it). `subjects` are the frame's
/// non-bystander `(region_type, bbox, rating)`.
///
/// The frame's own fault (`flaw`: nothing in it in focus, or blown or crushed
/// beyond recovery) has the last word: it caps the rating whatever rated the
/// frame, the detector's subjects, the camera's focus area or the whole frame.
pub(crate) fn final_frame_rating(
    lanes: &conrod_core::profile::Lanes,
    subjects: &[(&str, [f64; 4], f64)],
    whole: Option<f64>,
    panning: bool,
    pan_share: Option<f64>,
    af_sharpness: Option<f64>,
    flaw: Option<flaw::Flaw>,
) -> f64 {
    let rating = afsubject::rescue(
        pan_capped(frame_rating(lanes, subjects, whole), panning, pan_share),
        af_sharpness,
    );
    flaw.map_or(rating, |flaw| rating.min(flaw.cap()))
}

/// What rating one detection needs to know about its frame.
pub(crate) struct DetectCtx<'a> {
    pub image: &'a Rgb,
    pub grey: &'a Gray,
    pub settings: &'a Settings,
    pub preset: ShootPreset,
    pub strictness: &'a str,
    pub models: &'a std::collections::HashMap<String, conrod_core::ridge::SharpModel>,
    /// Every detection's box, for each subject's "others" in framing.
    pub boxes: &'a [[f64; 4]],
    /// `afsubject::opinion`'s area: usable and big enough to be a second opinion.
    pub af_opinion_area: Option<[f64; 4]>,
    pub framing_policy: Option<&'a vis_framing::FramingPolicy>,
    pub tilt: Option<f32>,
    pub quality: Option<&'a Mutex<conrod_vision::quality::QualityModel>>,
}

/// One detected vehicle or person, rated: the scan's measure of a subject.
/// `None` when it cannot be measured at all (no tile, no edges): it is left
/// out, so a subject nothing could judge is never culled as "1 star" and never
/// written as a reject.
pub(crate) fn rate_detection(det: &detect::Detection, c: &DetectCtx) -> Option<Subject> {
    let (settings, grey, strictness) = (c.settings, c.grey, c.strictness);
    let (fw, fh) = (c.image.width, c.image.height);
    let policy = c.preset.policy();
    let kind = if det.class_id == detect::PERSON || detect::ANIMALS.contains(&det.class_id) {
        "person"
    } else {
        "vehicle"
    };
    let others: Vec<[f64; 4]> = c.boxes.iter().copied().filter(|b| *b != det.bbox).collect();
    let crop_grey = cut_gray(grey, det.crop_box, settings, c.models.contains_key(kind));
    let scale = crop_grey.width as f64 / (det.crop_box[2] - det.crop_box[0]);
    let [cx, cy] = [det.crop_box[0], det.crop_box[1]];
    let inner = [
        (det.bbox[0] - cx) * scale,
        (det.bbox[1] - cy) * scale,
        (det.bbox[2] - cx) * scale,
        (det.bbox[3] - cy) * scale,
    ];
    let mut focus = sharpness::measure(&crop_grey, Some(inner), c.models.get(kind));
    // The subject's score is the edge-blur estimate on native pixels, taken
    // as the worse of its whole box and the box's centre 60%: a sharp wall
    // or banner behind the subject sits in the margins and must not vouch
    // for a blurred body. The tile measure above still supplies background,
    // bands, features and the held-pan flag. A loaded learned model keeps
    // priority, and an unmeasurable box keeps the tile score.
    let measured = if focus.learned {
        focus.measured
    } else {
        rate_detected(&mut focus, grey, det.bbox, c.af_opinion_area, strictness)
    };
    if !measured {
        return None;
    }
    let edges = framing::assess(Some(det.bbox), fw as i64, fh as i64);
    // Composition only orders sharp frames, it never culls one: a sharp car
    // that runs off the frame edge keeps its focus rating. How much of it
    // the edge took rides `cut_sides` and the framing score, which rank
    // frames of a burst without pulling one below the keeper bar.
    let pan = finalize_detected_focus(
        &mut focus,
        grey,
        det.bbox,
        kind,
        c.preset.pan_compatible(),
        settings,
        strictness,
    );
    let rating = focus.score;
    let motion = pan_motion(focus.panning, pan);
    let placed = vis_framing::framing([fw as f64, fh as f64], det.bbox, &others, motion, c.tilt);
    let framing_score = c
        .framing_policy
        .map(|policy| vis_framing::framing_score(&placed, policy));
    let verdict = sharpness::rating_for(rating, settings.sharp_at, settings.blurred_below);
    let stars = sharpness::stars_for(rating);
    let cut_off = (kind == "vehicle" && edges.cut_off()).then(|| framing::describe(&edges));
    let cull_reason = subject_cull_reason(
        settings,
        policy.deliver_most,
        stars,
        verdict,
        focus.panning,
        cut_off,
    );
    // A failed read costs only the tiebreak, never the cull.
    let quality_score = c.quality.and_then(|q| {
        let crop = cut(c.image, det.crop_box, settings);
        lock(q).score(&crop).ok()
    });
    Some(Subject {
        class: detect::class_name(det.class_id),
        conf: det.conf,
        bbox: det.bbox,
        sharpness: focus.score,
        panning: focus.panning,
        sharp_end: focus.sharp_end,
        rating,
        stars,
        cull_reason,
        features: focus.features,
        region_type: kind,
        heuristic: if focus.learned {
            focus.heuristic
        } else {
            focus.score
        },
        quality: quality_score,
        cut_sides: placed.cut_sides,
        subject_frac: placed.subject_frac,
        lead_room: placed.lead_room,
        framing_score,
        bystander: false,
        af_bystander: false,
    })
}

/// The file's own details, as opposed to what is in it: the lens the file
/// names (its EXIF tags first, the exposure walk as a fallback) and its size on
/// disk. A frame whose file cannot be stat'ed keeps a size of 0 rather than
/// failing a scan that has already read it.
fn source_details(path: &Path, frame: &raw::Frame) -> (Option<String>, i64) {
    let lens = ["LensModel", "LensID"]
        .into_iter()
        .find_map(|tag| frame.tags.get(tag).and_then(|v| v.as_str()))
        .map(str::trim)
        .filter(|lens| !lens.is_empty())
        .map(str::to_string)
        .or_else(|| frame.exposure.lens.clone());
    let file_size = std::fs::metadata(path).map_or(0, |meta| meta.len() as i64);
    (lens, file_size)
}

#[allow(clippy::too_many_arguments)]
pub fn cull_frame(
    path: &Path,
    detector: &Mutex<Detector>,
    settings: &Settings,
    profile: ScanProfile,
    models: &std::collections::HashMap<String, conrod_core::ridge::SharpModel>,
    quality: Option<&Mutex<conrod_vision::quality::QualityModel>>,
    step: impl Fn(&'static str),
) -> Result<FrameResult, String> {
    cull_frame_live(
        path,
        detector,
        settings,
        profile,
        models,
        quality,
        step,
        &|_| {},
    )
}

/// [`cull_frame`] that also tells `live` what it learns about the frame as it
/// goes. The result is the same either way: `live` only reports.
#[allow(clippy::too_many_arguments)]
pub fn cull_frame_live(
    path: &Path,
    detector: &Mutex<Detector>,
    settings: &Settings,
    profile: ScanProfile,
    models: &std::collections::HashMap<String, conrod_core::ridge::SharpModel>,
    quality: Option<&Mutex<conrod_vision::quality::QualityModel>>,
    step: impl Fn(&'static str),
    live: &dyn Fn(Live<'_>),
) -> Result<FrameResult, String> {
    cull_frame_live_with_dealer(
        path,
        Some(detector),
        settings,
        profile,
        models,
        quality,
        None,
        step,
        live,
    )
}

/// [`cull_frame_live`] with an optional detector (omitted when
/// `!workflow.runs_detect()`) and an optional experimental Dealership Shot
/// Tagger.
#[allow(clippy::too_many_arguments)]
pub fn cull_frame_live_with_dealer(
    path: &Path,
    detector: Option<&Mutex<Detector>>,
    settings: &Settings,
    profile: ScanProfile,
    models: &std::collections::HashMap<String, conrod_core::ridge::SharpModel>,
    quality: Option<&Mutex<conrod_vision::quality::QualityModel>>,
    dealer: Option<&Mutex<conrod_vision::dealer::DealerTagger>>,
    step: impl Fn(&'static str),
    live: &dyn Fn(Live<'_>),
) -> Result<FrameResult, String> {
    let preset = ShootPreset::parse(&settings.scan_profile);
    let workflow = preset.workflow(settings);
    step("read");
    let mut frame = raw::read(path)?;
    step("decode");
    let image = Rgb::decode_jpeg(&frame.preview, 1)?.orient(frame.orientation);
    // The encoded preview has no other reader: free it before the long tail.
    drop(std::mem::take(&mut frame.preview));
    let (fw, fh) = (image.width, image.height);
    // The thumbnail and the camera's focus area are known as soon as the
    // preview is decoded, so the live view can draw them before the detector.
    let thumb = thumbnail(&image);
    live(Live::Picture(&thumb));
    // The camera's focus area, read from the makernote already in memory.
    let af_area = frame.af_area((fw as u32, fh as u32));
    if let Some(area) = af_area {
        live(Live::Af(area));
    }
    live(Live::Stage("read"));
    let found = if workflow.runs_detect() {
        let Some(detector) = detector else {
            return Err("Detector is required for this workflow".into());
        };
        // Resize outside the lock: only the network itself is serial.
        let input = detect::letterbox(&image);
        let detect_options = options(settings, profile);
        step("detect:wait");
        let (boxes, refine) = {
            let mut detector = lock(detector);
            step("detect");
            (
                detector.raw_letterboxed(input, &detect_options)?,
                detector.refine_big_boxes,
            )
        };
        // A saturated vehicle box gets a second look at 640: its resize runs here,
        // outside the lock, and the lock is taken only for the network pass.
        let boxes = detect::refine_with_fallback(boxes, &image, refine, |input| {
            lock(detector).raw_letterboxed(input, &detect_options)
        });
        let found = detect::filter_boxes(boxes, fw, fh, &detect_options);
        let kept: Vec<conrod_core::progress::LiveBox> = found
            .iter()
            .map(|det| {
                conrod_core::progress::LiveBox::from_pixels(
                    detect::class_name(det.class_id),
                    det.conf,
                    det.bbox,
                    fw,
                    fh,
                )
            })
            .collect();
        live(Live::Boxes(&kept));
        live(Live::Stage("detect"));
        found
    } else {
        Vec::new()
    };

    // Native-resolution luma, once: the subject's blur is measured on it.
    let grey = image.to_gray();
    step("sharpness");

    // The preset's own strictness applies until someone chooses one for the
    // album; this is the difference between a burnouts shoot and a portrait.
    let policy = preset.policy();
    let strictness = settings.effective_blur();
    // Level only where a crooked frame is worth flagging, and framing only
    // where the preset says composition decides between frames.
    let level = policy.level.then(|| level::measure(&grey));
    let tilt = level.as_ref().and_then(|l| l.tilt_deg.map(|t| t as f32));
    let framing_policy = framing_policy(preset);
    let boxes: Vec<[f64; 4]> = found.iter().map(|det| det.bbox).collect();
    // A focus grid holds only when the detector found nothing but small objects
    // (`afsubject::usable`): its union is a depth-of-field map, not a point.
    let af = af_area
        .map(|a| afsubject::FocusArea {
            area: [
                a.x1 * fw as f64,
                a.y1 * fh as f64,
                a.x2 * fw as f64,
                a.y2 * fh as f64,
            ],
            kind: a.kind,
        })
        .filter(|af| afsubject::usable(*af, (fw, fh), &boxes));
    // The area a detected subject's score may be checked against: usable, and
    // big enough that a body's single small cell is not a second opinion. The
    // same area still rescues the frame below.
    let af_opinion_area = af.and_then(|af| afsubject::opinion(af, (fw, fh), &boxes));

    let (subjects, buck, af_sharpness, bare, whole, detected_panning, share_measured) =
        if workflow.uses_frame_focal_sharpness() {
            let af_sharpness = afsubject::decide(&grey, af, &[], &strictness).subject();
            let bare = rate_frame_focal(
                &grey,
                sharpness::BlurStrictness::parse(&strictness),
                af_sharpness,
            );
            live(Live::Stage("sharpness"));
            let whole = bare.score;
            (
                Vec::new(),
                None,
                af_sharpness,
                Some(bare),
                whole,
                false,
                None,
            )
        } else {
            let ctx = DetectCtx {
                image: &image,
                grey: &grey,
                settings,
                preset,
                strictness: &strictness,
                models,
                boxes: &boxes,
                af_opinion_area,
                framing_policy: framing_policy.as_ref(),
                tilt,
                quality,
            };
            let mut subjects: Vec<Subject> = found
                .iter()
                .filter_map(|det| rate_detection(det, &ctx))
                .collect();
            live(Live::Stage("sharpness"));
            // Rodeo and equestrian: the rider and the animal are one subject, and how
            // much the animal is rearing ranks the frames of a ride.
            let mut buck = None;
            if matches!(
                preset,
                ShootPreset::SportRodeo | ShootPreset::SportEquestrian
            ) {
                step("sharpness");
                let (rearing, rider) = rodeo_read(&grey, &found, settings, &strictness);
                buck = rearing;
                subjects.extend(rider);
            }
            step("sharpness");
            // A frame with no subject is rated by the same function a re-score rates it
            // by, so the two cannot differ; a frame with subjects keeps the plain
            // measured whole-frame score it always had. The camera's focus area is
            // decided first because a missed frame is rated on it, not on whatever
            // sharp edge happens to be elsewhere in the picture.
            afsubject::main_vehicle(&mut subjects, af);
            // Where the camera focused outside every detection, the focus area is the
            // subject: the detections are bystanders and the frame is rescued to its
            // score, never dragged down by it (see `afsubject::rescue`).
            let af_sharpness = afsubject::apply(&mut subjects, &grey, af, &strictness).subject();
            let bare = subjects
                .is_empty()
                .then(|| bare_frame(&grey, &strictness, af_sharpness));
            let whole = match &bare {
                Some(bare) => bare.score,
                None => {
                    let focus = sharpness::measure(&grey, None, None);
                    focus.measured.then_some(focus.score)
                }
            };
            let detected_panning = subjects.iter().any(|s| {
                !s.bystander && matches!(s.region_type, "vehicle" | "person") && s.panning
            });
            let share_measured = detected_panning
                .then(|| sharpness::frame_sharp_share(&grey))
                .flatten();
            (
                subjects,
                buck,
                af_sharpness,
                bare,
                whole,
                detected_panning,
                share_measured,
            )
        };
    let rated: Vec<_> = subjects
        .iter()
        .filter(|s| !s.bystander)
        .map(|s| (s.region_type, s.bbox, s.rating))
        .collect();
    // Exposure on the main subject, so a backlit rider's clipped whites are
    // told from a blown sky. A frame the focus area rates is of that area.
    let subject_region = flaw::subject_box(
        match (af_sharpness, af) {
            (Some(_), Some(af)) => Some([
                af.area[0] / fw as f64,
                af.area[1] / fh as f64,
                af.area[2] / fw as f64,
                af.area[3] / fh as f64,
            ]),
            _ => None,
        },
        subjects
            .iter()
            .filter(|s| !s.bystander)
            .map(|s| (s.region_type, s.bbox)),
        (fw, fh),
    );
    let exposure = Some(exposure::measure(&image, subject_region.map(|s| s.bbox)));
    // The frame's own fault is judged from the same numbers a re-score stores
    // and re-reads (`flaw`), so nothing in focus anywhere, or a blown or
    // crushed frame, cannot be rated high by any of the paths above.
    let mut census = flaw::census(&grey, exposure.as_ref(), subject_region, detected_panning);
    if workflow.uses_frame_focal_sharpness() {
        // Shallow-DOF close-ups must never trigger foreground obstruction caps.
        census.obstructed = None;
    }
    let frame_flaw = flaw::judge(
        &census,
        exposure.as_ref().map(|e| e.shadow_clip),
        settings,
        &policy,
        false,
    );
    let rating = if workflow.uses_frame_focal_sharpness() {
        let rescued = afsubject::rescue(whole.unwrap_or(0.0), af_sharpness);
        frame_flaw.map_or(rescued, |flaw| rescued.min(flaw.cap()))
    } else {
        final_frame_rating(
            &settings.lanes(),
            &rated,
            whole,
            detected_panning,
            share_measured,
            af_sharpness,
            frame_flaw,
        )
    };
    // A pan's frame rating reads the picture, not the car; the subjects keep
    // their own ratings, which is what picks the keeper of a burst. A frame the
    // camera focused elsewhere is not a pan, and the share is the same
    // measurement the detected rating used.
    let panning = subjects
        .iter()
        .any(|s| !s.bystander && matches!(s.region_type, "vehicle" | "person") && s.panning);
    let pan_share = panning.then_some(share_measured).flatten();
    let stars = sharpness::stars_for(rating);
    live(Live::Rated {
        stars,
        verdict: sharpness::verdict_for(rating, settings.sharp_at, settings.blurred_below),
        panning,
    });
    let (lens, file_size) = source_details(path, &frame);
    // Experimental, best-effort: an inference error never fails the frame.
    let dealer_tag = dealer.and_then(|tagger| {
        step("tag_angles:wait");
        let mut tagger = lock(tagger);
        step("tag_angles");
        let use_tta = tagger.resolve_tta(settings.dealer_tagger_tta());
        let tagged = tagger.tag(&image, use_tta).ok();
        drop(tagger);
        live(Live::Stage(conrod_core::progress::TAG_ANGLES));
        tagged
    });
    Ok(FrameResult {
        path: path.to_path_buf(),
        camera: frame.camera("camera"),
        taken: frame.taken(),
        size: (fw, fh),
        subjects,
        whole,
        stars,
        thumb,
        rating,
        exposure,
        census,
        flaw: frame_flaw,
        exif: frame.exposure.clone(),
        lens,
        file_size,
        level,
        buck,
        whole_raw: bare.as_ref().and_then(|bare| bare.whole),
        pan_share,
        af: af_area,
        af_sharpness,
        thumb_saved: false,
        dealer_tag,
    })
}

/// Where the detector model lives, per the data directory.
pub fn detector_model() -> PathBuf {
    conrod_core::models::expected(conrod_core::models::DETECTOR)
}

pub struct Scan {
    pub stop: Arc<AtomicBool>,
    pub finished: Arc<AtomicBool>,
    pub error: Arc<Mutex<Option<String>>>,
    pause: Arc<(Mutex<bool>, Condvar)>,
}

impl Scan {
    pub fn pause(&self, paused: bool) {
        *lock(&self.pause.0) = paused;
        self.pause.1.notify_all();
    }
    /// Whether the scan is held at a pause point right now.
    pub fn paused(&self) -> bool {
        *lock(&self.pause.0)
    }
    pub fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
        self.pause.1.notify_all();
    }
    pub fn is_finished(&self) -> bool {
        self.finished.load(Ordering::Acquire)
    }
    /// A scan handle that holds the one-scan slot and runs nothing: the queue
    /// tests need "a scan is running" without any model files.
    #[cfg(test)]
    pub(crate) fn held() -> Scan {
        Scan {
            stop: Arc::new(AtomicBool::new(false)),
            finished: Arc::new(AtomicBool::new(false)),
            error: Arc::new(Mutex::new(None)),
            pause: Arc::new((Mutex::new(false), Condvar::new())),
        }
    }
    /// Let a `held` scan report finished, as a real one does when its work ends.
    #[cfg(test)]
    pub(crate) fn release(&self) {
        self.finished.store(true, Ordering::Release);
    }
}

/// Cull every frame under `root` on background threads. `on_frame` is called
/// from worker threads as each frame completes, in no particular order.
pub fn scan(
    root: PathBuf,
    settings: Settings,
    profile: ScanProfile,
    hub: TaskHub,
    on_frame: impl Fn(FrameResult) + Send + Sync + 'static,
) -> Scan {
    let finding = hub.start("Finding photos", 0);
    let paths = files(&root);
    finding.finish();
    scan_files(paths, settings, profile, hub, None, move |result| {
        if let Ok(frame) = result {
            on_frame(frame);
        }
    })
}

pub type ScanResult = Result<FrameResult, (PathBuf, String)>;

pub fn scan_files(
    paths: Vec<PathBuf>,
    settings: Settings,
    profile: ScanProfile,
    hub: TaskHub,
    progress: Option<Arc<crate::progress::Progress>>,
    on_frame: impl Fn(ScanResult) + Send + Sync + 'static,
) -> Scan {
    scan_files_filtered(
        paths,
        settings,
        profile,
        hub,
        progress,
        |_| {
            Some(Pickup {
                image_id: 0,
                thumb: None,
            })
        },
        on_frame,
    )
}

/// The cull lane. `progress`, when given, is told which stage and step every
/// worker is on, what it has found on its frame so far, and gets the frame
/// counts the status area cannot show. `should_scan` says whether a path is
/// read at all (`None` skips it) and what the lane needs to know about it.
pub(crate) fn scan_files_filtered(
    paths: Vec<PathBuf>,
    settings: Settings,
    profile: ScanProfile,
    hub: TaskHub,
    progress: Option<Arc<crate::progress::Progress>>,
    should_scan: impl Fn(&Path) -> Option<Pickup> + Send + Sync + 'static,
    on_frame: impl Fn(ScanResult) + Send + Sync + 'static,
) -> Scan {
    scan_files_with_setup(
        paths,
        settings,
        profile,
        hub,
        progress,
        |_| {},
        should_scan,
        on_frame,
    )
}

/// [`scan_files_filtered`] with a cancellable pre-scan setup closure (e.g. EXIF
/// unit seeding) that runs on a background thread while the detector loads, so
/// `start_scan` returns immediately without holding `Desktop.active`. The cull
/// lanes start once both are done.
#[allow(clippy::too_many_arguments)]
pub(crate) fn scan_files_with_setup(
    paths: Vec<PathBuf>,
    settings: Settings,
    profile: ScanProfile,
    hub: TaskHub,
    progress: Option<Arc<crate::progress::Progress>>,
    before_scan: impl FnOnce(&AtomicBool) + Send + 'static,
    should_scan: impl Fn(&Path) -> Option<Pickup> + Send + Sync + 'static,
    on_frame: impl Fn(ScanResult) + Send + Sync + 'static,
) -> Scan {
    let stop = Arc::new(AtomicBool::new(false));
    let flag = stop.clone();
    let finished = Arc::new(AtomicBool::new(false));
    let complete = finished.clone();
    let error = Arc::new(Mutex::new(None));
    let failure = error.clone();
    let pause = Arc::new((Mutex::new(false), Condvar::new()));
    let pausing = pause.clone();
    std::thread::spawn(move || {
        struct Completion(Arc<AtomicBool>);
        impl Drop for Completion {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Release);
            }
        }
        /// The setup closure on its own thread, joined before the lanes start
        /// or, on any early return, before the scan reports itself finished.
        struct Setup(Option<std::thread::JoinHandle<()>>);
        impl Setup {
            fn wait(&mut self) {
                if let Some(handle) = self.0.take() {
                    let _ = handle.join();
                }
            }
        }
        impl Drop for Setup {
            fn drop(&mut self) {
                self.wait();
            }
        }
        let _completion = Completion(complete);
        if flag.load(Ordering::Relaxed) {
            return;
        }
        // Paths that cannot be stored exactly never enter the lanes. The
        // lanes read by `PathBuf`, but everything after them (seeding,
        // persisting, review) looks the file up by its stored UTF-8
        // spelling, so a lossy one would mark the frame done while its
        // header and ratings read nothing. Report each as its own error.
        let (paths, skipped) = partition_storable_paths(paths);
        for path in &skipped {
            let message = non_utf8_path_message(path);
            hub.note(message.clone());
            on_frame(Err((path.clone(), message)));
        }
        if paths.is_empty() {
            return;
        }
        // The photos' drive, looked at once: a hard drive or a network share
        // is read one file at a time (conrod_io::drive), and the scan screen
        // says so. Every read under the folder, the header pass's included,
        // waits its turn until the cull is over.
        let folder = conrod_io::drive::common_folder(&paths);
        let drive = folder.as_deref().map_or(
            conrod_io::drive::DriveClass::Fast,
            conrod_io::drive::classify,
        );
        let _gentle = folder
            .as_deref()
            .filter(|_| drive.gentle())
            .map(conrod_io::drive::gentle);
        let preset = ShootPreset::parse(&settings.scan_profile);
        let workflow = preset.workflow(&settings);
        let runs_detect = workflow.runs_detect();
        let tag_angles_skipped = progress
            .as_ref()
            .is_some_and(|p| p.is_skipped(conrod_core::progress::TAG_ANGLES));
        let wants_tagger =
            workflow.runs_shot_tagger() && settings.use_dealer_tagger && !tag_angles_skipped;
        if let Some(p) = &progress {
            p.drive(drive.as_str());
            // Every step has its count from the start, not once the models
            // have loaded.
            p.plan("read", paths.len() as u64);
            if runs_detect {
                p.plan("detect", paths.len() as u64);
            }
            p.plan("sharpness", paths.len() as u64);
            if wants_tagger {
                p.plan(conrod_core::progress::TAG_ANGLES, paths.len() as u64);
            }
        }
        let setup_flag = flag.clone();
        let mut seeding = Setup(Some(std::thread::spawn(move || before_scan(&setup_flag))));
        if paths.is_empty() || flag.load(Ordering::Relaxed) {
            return;
        }
        // If startup/setup is already downloading the Dealership Shot Tagger,
        // wait cleanly for it before deciding whether to skip (never blocks
        // offline/test runs where no download is in flight).
        if wants_tagger && conrod_core::models::dealer_tagger_pair().is_none() {
            setup::wait_if_downloading(setup::DEALER_TAGGER, &flag);
        }
        if flag.load(Ordering::Relaxed) {
            return;
        }
        let _gpu = (runs_detect
            || (wants_tagger && conrod_core::models::dealer_tagger_pair().is_some()))
        .then(gpu::stage);
        let (detectors, detector_name, mut device): (Vec<Mutex<Detector>>, String, &'static str) =
            if runs_detect {
                let loading = hub.start("Loading the detector", 0);
                let needs = setup::SCAN.to_vec();
                if let Err(e) = setup::ensure(&hub, &flag, &needs) {
                    *lock(&failure) = Some(e.clone());
                    loading.fail(format!("could not install the models: {e}"));
                    return;
                }
                // One session on Linux: the WebGPU provider runs all ORT sessions on
                // one Dawn context, and two crashed the driver mid-scan.
                let sessions = conrod_vision::detect::detect_workers_for(
                    settings.detect_workers,
                    conrod_core::settings::worker_caps().detect,
                ) as usize;
                // Little memory to spare: one session, not two. Said out loud
                // (the activity log) rather than done silently.
                let (sessions, shrunk) = crate::memory::shrink(sessions, 1);
                if let Some(from) = shrunk {
                    hub.note(format!(
                        "Low memory: {from} detector sessions became {sessions}"
                    ));
                }
                let mut loaded = Vec::with_capacity(sessions);
                for _ in 0..sessions {
                    match Detector::load(&detector_model(), Device::Auto) {
                        Ok(d) => loaded.push(Mutex::new(d)),
                        Err(e) => {
                            *lock(&failure) = Some(e.clone());
                            loading.fail(format!("could not load the detector: {e}"));
                            return;
                        }
                    }
                }
                loading.finish();
                let dev = lock(&loaded[0]).device;
                let name = detector_model()
                    .file_name()
                    .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                (loaded, name, dev)
            } else {
                (Vec::new(), String::new(), "CPU")
            };
        let models: std::collections::HashMap<_, _> = ["vehicle", "person"]
            .into_iter()
            .filter_map(|region| load_region_model(region).map(|m| (region.to_string(), m)))
            .collect();
        // Opt-in and best-effort: an absent or unconvertible model just means
        // no quality score, never a failed scan.
        let quality = (runs_detect && settings.use_quality_score)
            .then(|| {
                let path = conrod_core::models::expected(conrod_core::models::QUALITY);
                path.is_file()
                    .then(|| conrod_vision::quality::QualityModel::load(&path, true).ok())
                    .flatten()
                    .map(Mutex::new)
            })
            .flatten();
        // Experimental Dealership Shot Tagger: runs when the workflow enables it
        // and both pinned files are installed. Missing model or load error never
        // aborts the scan.
        let dealer = wants_tagger
            .then(|| {
                let Some((model, config)) = conrod_core::models::dealer_tagger_pair() else {
                    hub.note("Dealership shot tagger skipped (model not installed)");
                    return None;
                };
                match conrod_vision::dealer::DealerTagger::load(&model, &config, Device::Auto) {
                    Ok(tagger) => {
                        if !runs_detect {
                            device = tagger.device;
                        }
                        hub.note(format!(
                            "Dealership shot tagger ready ({}, TTA={})",
                            tagger.device,
                            if tagger.resolve_tta(settings.dealer_tagger_tta()) {
                                "on"
                            } else {
                                "off"
                            }
                        ));
                        Some(Mutex::new(tagger))
                    }
                    Err(e) => {
                        hub.note(format!(
                            "Dealership shot tagger skipped (could not load model): {e}"
                        ));
                        None
                    }
                }
            })
            .flatten();
        if wants_tagger && dealer.is_none() {
            if let Some(p) = &progress {
                p.skip_stage(conrod_core::progress::TAG_ANGLES);
            }
        }
        // The header pass may still be reading; the lanes need its units.
        seeding.wait();
        if flag.load(Ordering::Relaxed) {
            return;
        }
        let task = hub.start(
            format!("Culling ({}, {device})", profile.label()),
            paths.len() as u64,
        );
        // Most of the machine, a fifth left for the UI. Past ~16 workers the
        // hyperthreads and E-cores add little: 10.1, 12.3, 13.8 and 14.4
        // frames/s at 8, 12, 16 and 20 workers on a 20-thread laptop. The
        // album's `workers` setting overrides it within that cap.
        let workers = settings.cull_workers() as usize;
        let workers = workers.min(paths.len().max(1));
        // Each lane holds a decoded frame: on a machine with little memory
        // left, fewer frames in flight beat a scan the OS kills outright.
        let (workers, shrunk) = crate::memory::shrink(workers, 4);
        if let Some(from) = shrunk {
            hub.note(format!("Low memory: {from} scan workers became {workers}"));
        }
        // The stages a frame passes through inside this pool.
        let mut cull_stages: Vec<&'static str> = vec!["read"];
        if runs_detect {
            cull_stages.push("detect");
        }
        cull_stages.push("sharpness");
        if dealer.is_some() {
            cull_stages.push(conrod_core::progress::TAG_ANGLES);
        }
        let stages = cull_stages.as_slice();
        if let Some(p) = &progress {
            if runs_detect {
                p.phase("detect");
                p.describe("detect", detector_name.clone(), device);
            } else if dealer.is_some() {
                p.phase(conrod_core::progress::TAG_ANGLES);
            } else {
                p.phase("sharpness");
            }
            p.describe("read", "camera preview", "CPU");
            p.describe(
                "sharpness",
                if workflow.uses_frame_focal_sharpness() {
                    "frame + focal sharpness"
                } else if models.is_empty() {
                    "edge blur"
                } else {
                    "edge blur + learned ridge"
                },
                "CPU",
            );
            if let Some(ref tagger) = dealer {
                p.describe(
                    conrod_core::progress::TAG_ANGLES,
                    conrod_core::models::DEALER_TAGGER_MODEL,
                    lock(tagger).device,
                );
            }
            p.describe(
                "group",
                if workflow.grouping == conrod_core::profile::GroupUnit::PerAngle {
                    "angle & side groups"
                } else {
                    "burst gaps + subject framing"
                },
                "CPU",
            );
            p.describe(
                "pick",
                if workflow.grouping == conrod_core::profile::GroupUnit::PerAngle {
                    "best frame per angle"
                } else {
                    "keepers by pass"
                },
                "CPU",
            );
        }
        let next = AtomicUsize::new(0);
        let done = AtomicUsize::new(0);
        std::thread::scope(|s| {
            for lane in 0..workers {
                // Borrows, not moves: every worker shares the same pools. `lane`
                // is copied so its borrow does not outlive the loop iteration.
                let (paths, settings, detectors, models, quality, dealer) =
                    (&paths, &settings, &detectors, &models, &quality, &dealer);
                let (progress, on_frame, should_scan, task) =
                    (&progress, &on_frame, &should_scan, &task);
                let (pausing, flag, next, done, hub) = (&pausing, &flag, &next, &done, &hub);
                s.spawn(move || loop {
                    let mut paused = lock(&pausing.0);
                    while *paused && !flag.load(Ordering::Relaxed) {
                        task.paused(true);
                        // The lane says paused, never busy, for as long as the
                        // hold lasts; it is not working on anything right now.
                        if let Some(p) = progress.as_ref() {
                            p.worker_paused("read", lane);
                        }
                        paused = pausing
                            .1
                            .wait_timeout(paused, std::time::Duration::from_millis(100))
                            .unwrap_or_else(|e| e.into_inner())
                            .0;
                    }
                    drop(paused);
                    task.paused(false);
                    if flag.load(Ordering::Relaxed) {
                        break;
                    }
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    let Some(path) = paths.get(i) else { break };
                    let Some(pickup) = should_scan(path) else {
                        // Never read: it leaves every stage's total.
                        if let Some(p) = progress.as_ref() {
                            p.abandon(stages, 0, false);
                        }
                        let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                        task.progress(n as u64, paths.len() as u64);
                        continue;
                    };
                    let file = path
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if let Some(p) = progress.as_ref() {
                        p.pickup("read", lane, pickup.image_id, &file);
                    }
                    let step = |step: &'static str| {
                        let Some(p) = progress.as_ref() else { return };
                        match step {
                            "detect:wait" => {
                                p.waiting("read", lane, "detect", "detector", step, &file);
                            }
                            "detect" => p.busy("read", lane, "detect", step, &file),
                            "sharpness" => p.busy("read", lane, "sharpness", step, &file),
                            "tag_angles:wait" => {
                                p.waiting(
                                    "read",
                                    lane,
                                    conrod_core::progress::TAG_ANGLES,
                                    "tagger",
                                    step,
                                    &file,
                                );
                            }
                            "tag_angles" => {
                                p.busy("read", lane, conrod_core::progress::TAG_ANGLES, step, &file)
                            }
                            _ => p.busy("read", lane, "read", step, &file),
                        }
                    };
                    // Stages the frame has finished, and whether its thumbnail
                    // was written early, for the live view.
                    let passed = std::cell::Cell::new(0usize);
                    let thumb_saved = std::cell::Cell::new(false);
                    let live = |event: Live<'_>| {
                        let Some(p) = progress.as_ref() else { return };
                        match event {
                            Live::Picture(thumb) => {
                                if let Some(path) = &pickup.thumb {
                                    if crate::desktop::save_jpeg(thumb, path).is_ok() {
                                        thumb_saved.set(true);
                                        let url = path.to_string_lossy().into_owned();
                                        p.live("read", lane, |f| f.thumb_url = Some(url));
                                    }
                                }
                            }
                            Live::Af(area) => p.live("read", lane, |f| {
                                f.af = Some([area.x1, area.y1, area.x2, area.y2]);
                                f.af_kind = Some(crate::progress::af_kind(area.kind));
                            }),
                            Live::Boxes(boxes) => {
                                p.live("read", lane, |f| f.boxes = Some(boxes.to_vec()))
                            }
                            Live::Stage(stage) => {
                                passed.set(passed.get() + 1);
                                p.advance(stage, 1);
                            }
                            Live::Rated {
                                stars,
                                verdict,
                                panning,
                            } => p.live("read", lane, |f| {
                                f.stars = Some(stars);
                                f.verdict = Some(verdict.to_string());
                                f.panning = Some(panning);
                            }),
                        }
                    };
                    let detector =
                        (!detectors.is_empty()).then(|| &detectors[lane % detectors.len()]);
                    match cull_frame_live_with_dealer(
                        path,
                        detector,
                        settings,
                        profile,
                        models,
                        quality.as_ref(),
                        dealer.as_ref(),
                        step,
                        &live,
                    ) {
                        Ok(mut result) => {
                            result.thumb_saved = thumb_saved.get();
                            if let Some(p) = progress.as_ref() {
                                let last = stages[stages.len() - 1];
                                p.busy("read", lane, last, "persist", &file);
                            }
                            on_frame(Ok(result));
                        }
                        Err(e) => {
                            // It came to nothing in the first stage it had not
                            // finished: counted there, and out of what follows.
                            if let Some(p) = progress.as_ref() {
                                p.abandon(stages, passed.get().min(stages.len() - 1), true);
                            }
                            on_frame(Err((path.clone(), e.clone())));
                            let t = hub.start(format!("Skipped {}", path.display()), 0);
                            t.fail(e);
                        }
                    }
                    if let Some(p) = progress.as_ref() {
                        p.idle("read", lane);
                    }
                    let n = done.fetch_add(1, Ordering::Relaxed) + 1;
                    task.progress(n as u64, paths.len() as u64);
                });
            }
        });
        if flag.load(Ordering::Relaxed) {
            task.cancel();
        } else {
            task.finish();
        }
    });
    Scan {
        stop,
        finished,
        error,
        pause,
    }
}

/// The photographer's learned sharpness model, if one is saved and current.
pub fn load_sharp_model() -> Option<conrod_core::ridge::SharpModel> {
    load_region_model("vehicle")
}

pub fn load_region_model(region: &str) -> Option<conrod_core::ridge::SharpModel> {
    let name = if region == "vehicle" {
        "sharpness.json".to_string()
    } else {
        format!("sharpness-{region}.json")
    };
    let path = conrod_core::settings::data_root().join("models").join(name);
    let text = std::fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The whole lane against the real detector: the live slot fills while a
    /// frame is held and is empty after, the thumbnail is written once and early,
    /// and the stage counters add up with a corrupt file in the folder.
    #[test]
    #[ignore = "needs the detector model in the data directory"]
    fn a_real_scan_reports_live_frames_and_honest_counters() {
        let dir = std::env::temp_dir().join(format!("conrod-live-lane-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("thumbs")).unwrap();
        let mut paths = Vec::new();
        for i in 0..5usize {
            let pixels: Vec<u8> = (0..64 * 48 * 3).map(|n| (n * (i + 3)) as u8).collect();
            let path = dir.join(format!("frame-{i}.jpg"));
            crate::desktop::save_jpeg(&Rgb::new(64, 48, pixels), &path).unwrap();
            paths.push(path);
        }
        let bad = dir.join("frame-bad.jpg");
        std::fs::write(&bad, b"not a picture").unwrap();
        paths.push(bad);

        let settings = Settings::default();
        let progress = crate::progress::for_scan(1, &settings, true, crate::pace::Paces::default());
        let results = Arc::new(Mutex::new(Vec::new()));
        let sink = results.clone();
        let thumbs = dir.join("thumbs");
        let order = paths.clone();
        let scan = scan_files_filtered(
            paths,
            settings.clone(),
            ScanProfile::parse(&settings.scan_profile),
            TaskHub::new(),
            Some(progress.clone()),
            move |path| {
                let id = order.iter().position(|p| p == path)? as i64;
                Some(Pickup {
                    image_id: id,
                    thumb: Some(thumbs.join(format!("thumb-{id}.jpg"))),
                })
            },
            move |result| lock(&sink).push(result),
        );
        let mut held = 0;
        while !scan.is_finished() {
            for lane in progress.snapshot().pipeline.workers {
                if let Some(frame) = lane.current {
                    held += 1;
                    assert_eq!(Some(frame.file.as_str()), lane.file.as_deref());
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
        let snap = progress.snapshot();
        assert!(
            snap.pipeline.workers.iter().all(|w| w.current.is_none()),
            "a finished worker holds nothing: {held} frames were seen in flight"
        );
        let results = lock(&results);
        let good: Vec<_> = results.iter().filter_map(|r| r.as_ref().ok()).collect();
        assert_eq!(good.len(), 5);
        assert!(
            good.iter().all(|f| f.thumb_saved),
            "written early, by the lane"
        );
        for (id, _) in good.iter().enumerate() {
            assert!(thumbs_dir_has(&dir, id), "thumb-{id}.jpg is on disk");
        }
        let stage = |id: &str| snap.pipeline.stages.iter().find(|s| s.id == id).unwrap();
        assert_eq!((stage("read").done, stage("read").total), (5, 5));
        assert_eq!(stage("read").errors, 1, "the corrupt file failed reading");
        for id in ["detect", "sharpness"] {
            assert_eq!(
                (stage(id).done, stage(id).total, stage(id).errors),
                (5, 5, 0)
            );
        }
        std::fs::remove_dir_all(&dir).unwrap();

        fn thumbs_dir_has(dir: &Path, id: usize) -> bool {
            dir.join("thumbs").join(format!("thumb-{id}.jpg")).is_file()
        }
    }

    #[test]
    fn the_default_settings_cull_a_two_star_subject_and_keep_a_three_star_one() {
        let cfg = Settings::default();
        let reason = |stars: u8| subject_cull_reason(&cfg, false, stars, "fair", false, None);
        assert_eq!(reason(2), "2 stars");
        assert_eq!(reason(1), "1 star");
        assert_eq!(reason(3), "");
        assert_eq!(rider_cull_reason(2, &cfg), "2 stars");
        assert_eq!(rider_cull_reason(3, &cfg), "");
        let kept = Settings {
            auto_reject_below_stars: 2,
            ..Settings::default()
        };
        assert_eq!(
            subject_cull_reason(&kept, false, 2, "fair", false, None),
            ""
        );
        assert_eq!(
            subject_cull_reason(&cfg, true, 2, "fair", false, None),
            "",
            "a condition report ignores the star line"
        );
    }

    #[test]
    fn a_pool_says_when_a_lane_has_to_wait_for_a_session() {
        use std::sync::atomic::AtomicU32;
        let pool = Pool::new(vec![1u8]);
        let told = AtomicU32::new(0);
        let note = |waiting: bool| {
            told.fetch_add(if waiting { 1 } else { 10 }, Ordering::SeqCst);
        };
        drop(pool.lock_noting(&note));
        assert_eq!(told.load(Ordering::SeqCst), 0, "a free session is no wait");
        std::thread::scope(|s| {
            let held = pool.lock();
            let waiter = s.spawn(|| drop(pool.lock_noting(&note)));
            while told.load(Ordering::SeqCst) == 0 {
                std::thread::yield_now();
            }
            assert_eq!(told.load(Ordering::SeqCst), 1, "told before it blocks");
            drop(held);
            waiter.join().unwrap();
        });
        assert_eq!(told.load(Ordering::SeqCst), 11, "and told when it has one");
    }

    #[test]
    fn a_condition_report_culls_only_clearly_blurred_subjects() {
        let mut cfg = Settings {
            cull_blurred: true,
            auto_reject_below_stars: 3,
            ..Settings::default()
        };
        let reason = |cfg: &Settings, verdict: &str, panning: bool| {
            subject_cull_reason(cfg, true, 1, verdict, panning, None)
        };
        assert_eq!(reason(&cfg, "poor", false), "too blurred");
        assert_eq!(reason(&cfg, "fair", false), "", "soft is kept");
        assert_eq!(reason(&cfg, "good", false), "");
        cfg.cull_blurred = false;
        assert_eq!(reason(&cfg, "poor", false), "", "culling off");
        cfg.cull_blurred = true;
        assert_eq!(reason(&cfg, "poor", true), "", "a held pan stays");
    }

    #[test]
    fn a_scanned_frame_carries_the_files_size_and_a_bare_jpeg_names_no_lens() {
        let dir = std::env::temp_dir().join(format!("conrod-frame-details-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bare.jpg");
        // A real file on disk, encoded the way a scan's thumbnail is: the size
        // comes from its metadata, not from anything the JPEG carries.
        let pixels: Vec<u8> = (0..8 * 8 * 3).map(|i| (i * 7) as u8).collect();
        crate::desktop::save_jpeg(&Rgb::new(8, 8, pixels), &path).unwrap();
        let frame = raw::read(&path).expect("a written JPEG reads back");
        assert_eq!(frame.exposure.lens, None, "a synthetic JPEG names no lens");
        assert_eq!(frame.exposure.iso, None);
        let (lens, file_size) = source_details(&path, &frame);
        assert_eq!(lens, None);
        assert_eq!(file_size, std::fs::metadata(&path).unwrap().len() as i64);
        assert!(file_size > 0, "the frame records the file it came from");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    /// Deterministic value noise, for a synthetic background.
    fn hash(x: usize, y: usize) -> u32 {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B9) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
        h ^= h >> 13;
        h = h.wrapping_mul(0xC2B2_AE35);
        h ^ (h >> 16)
    }

    /// A smooth background of blurred value noise with one small checkerboard
    /// patch left sharp: the detail shot a whole-frame score calls blurred. A
    /// straight gradient cannot stand in for it: every one of its tiles is a
    /// coherent ramp, which the pan measure reads as a pan.
    fn detail_shot(edge: usize, fraction: f64) -> Gray {
        let noise = |x: usize, y: usize| 20.0 + 215.0 * f64::from(hash(x, y) % 256) / 255.0;
        let mut cur: Vec<f64> = (0..edge * edge)
            .map(|i| noise((i % edge) / 2, (i / edge) / 2))
            .collect();
        // Two 7x7 box passes: out of focus, cheaply.
        for _ in 0..2 {
            let mut next = cur.clone();
            for y in 0..edge {
                for x in 0..edge {
                    let mut sum = 0.0;
                    for dy in 0..7 {
                        for dx in 0..7 {
                            let px = (x + dx).saturating_sub(3).min(edge - 1);
                            let py = (y + dy).saturating_sub(3).min(edge - 1);
                            sum += cur[py * edge + px];
                        }
                    }
                    next[y * edge + x] = sum / 49.0;
                }
            }
            cur = next;
        }
        let mut data: Vec<u8> = cur.iter().map(|v| v.clamp(0.0, 255.0) as u8).collect();
        let side = (edge as f64 * fraction.sqrt()) as usize;
        let corner = (edge - side) / 2;
        for y in corner..corner + side {
            for x in corner..corner + side {
                let on = ((x - corner) / 6 + (y - corner) / 6).is_multiple_of(2);
                data[y * edge + x] = if on { 235 } else { 20 };
            }
        }
        Gray::new(edge, edge, data)
    }

    #[test]
    fn a_pan_rating_is_capped_by_how_much_of_the_frame_is_sharp() {
        assert_eq!(
            pan_capped(0.95, false, Some(0.1)),
            0.95,
            "a still frame is not capped"
        );
        assert_eq!(
            pan_capped(0.95, true, None),
            0.95,
            "a pan with no share is not capped"
        );
        let capped = pan_capped(0.95, true, Some(0.1));
        assert_eq!(capped, sharpness::pan_share_cap(0.1));
        assert_eq!(sharpness::stars_for(capped), 3);
        assert_eq!(
            pan_capped(0.60, true, Some(0.1)),
            0.60,
            "a cap never raises a rating"
        );
    }

    #[test]
    fn a_bare_frame_keeps_its_sharp_detail_but_reads_soft_as_a_whole() {
        let shot = detail_shot(768, 0.06);
        let bare = bare_frame(&shot, "critical", None);
        let score = bare.score.expect("a measurable frame");
        let whole = bare.whole.expect("a measurable frame");
        assert!(
            score >= whole,
            "the in-focus area is never the harder judge: {score} vs {whole}"
        );
        assert!(
            score >= sharpness::KEEPER_MIN_RATING,
            "a sharp detail clears the keeper bar: {score}"
        );
        assert!(
            whole < score,
            "the whole frame reads softer than its detail: {whole} vs {score}"
        );
    }

    #[test]
    fn a_bare_frame_rates_the_focus_area_not_a_sharp_detail_elsewhere() {
        // A sharp badge against a thrown-out background, and the camera focused
        // on a different, soft part of the frame: the sharp badge is not the
        // intended subject.
        let shot = detail_shot(768, 0.06);
        let detail = bare_frame(&shot, "critical", None)
            .score
            .expect("a measurable frame");
        let focused = bare_frame(&shot, "critical", Some(0.40))
            .score
            .expect("the focus area is the subject");
        assert_eq!(focused, 0.40);
        assert!(
            detail > focused,
            "the old rescue found the sharp detail: {detail} vs {focused}"
        );
    }

    #[test]
    fn files_finds_frames_in_subfolders_only_by_extension_sorted() {
        let root = std::env::temp_dir().join(format!("conrod-files-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("b/deep")).unwrap();
        for name in [
            "z.CR3",
            "a.jpg",
            "a.xmp",
            "b/m.cr2",
            "b/deep/n.JPEG",
            "b/notes.txt",
            "b/o.NEF",
            "b/p.arw",
            "b/q.dng",
        ] {
            std::fs::write(root.join(name), b"").unwrap();
        }
        let found: Vec<_> = files(&root)
            .iter()
            .map(|p| {
                p.strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/")
            })
            .collect();
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(
            found,
            [
                "a.jpg",
                "b/deep/n.JPEG",
                "b/m.cr2",
                "b/o.NEF",
                "b/p.arw",
                "z.CR3"
            ]
        );
    }

    #[cfg(unix)]
    #[test]
    fn discovery_keeps_utf8_frames_and_reports_non_utf8_ones_instead_of_their_lossy_spelling() {
        use std::os::unix::ffi::OsStrExt;
        let root =
            std::env::temp_dir().join(format!("conrod-files-nonutf8-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("good.jpg"), b"x").unwrap();
        // A JPEG name whose stem bytes are not UTF-8, as a card or another
        // OS can write it; the .jpg extension itself is plain ASCII.
        let bad_name = std::ffi::OsStr::from_bytes(b"bad\xffname.jpg");
        let bad = root.join(bad_name);
        std::fs::write(&bad, b"x").unwrap();
        let found = discover_files(&root, true);
        assert_eq!(
            found.paths,
            vec![root.join("good.jpg")],
            "UTF-8 files are unaffected"
        );
        assert_eq!(found.skipped, vec![bad.clone()]);
        let message = non_utf8_path_message(&bad);
        assert!(message.contains("not valid UTF-8"), "{message}");
        assert!(message.contains("not imported"), "{message}");
        assert!(message.contains("was not read"), "{message}");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_scan_of_only_non_utf8_paths_reports_each_as_an_error_and_no_frame() {
        use std::os::unix::ffi::OsStrExt;
        let bad = PathBuf::from(std::ffi::OsStr::from_bytes(b"/nonexistent/bad\xff.jpg"));
        let seen: Arc<Mutex<Vec<ScanResult>>> = Arc::new(Mutex::new(Vec::new()));
        let collect = seen.clone();
        let scan = scan_files(
            vec![bad.clone()],
            Settings::default(),
            ScanProfile::Motorsport,
            TaskHub::new(),
            None,
            move |result| lock(&collect).push(result),
        );
        for _ in 0..400 {
            if scan.is_finished() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            scan.is_finished(),
            "an all-refused scan finishes promptly, without loading a detector"
        );
        let seen = lock(&seen);
        assert_eq!(seen.len(), 1, "one honest per-file error: {seen:?}");
        match &seen[0] {
            Err((path, message)) => {
                assert_eq!(path, &bad);
                assert!(message.contains("not valid UTF-8"), "{message}");
            }
            Ok(frame) => {
                panic!("a non-UTF-8 path must not come back as a scanned frame: {frame:?}")
            }
        }
    }

    #[test]
    fn a_panning_frame_gets_lead_room_and_a_still_one_gets_none() {
        const FRAME: [f64; 2] = [6000.0, 4000.0];
        // The pan flag only fires on a measured pan; its axis is the line the
        // background is smeared along (0 = horizontal).
        let pan = conrod_vision::streaks::Pan {
            coherence: 0.91,
            axis_deg: 0.0,
            consistency: 0.97,
        };
        let motion = pan_motion(true, Some(pan));
        assert_eq!(motion, Some(vis_framing::Motion::AxisDeg(0.0)));

        // The car left of centre: the room ahead is the larger share, so lead
        // room is positive. Placed right of centre -- as a car travelling the
        // other way would be -- it is positive again, mirrored: a single frame
        // may not call either one "room behind".
        let car = [1000.0, 1000.0, 3000.0, 3000.0];
        let mirror = [3000.0, 1000.0, 5000.0, 3000.0];
        let left = vis_framing::framing(FRAME, car, &[], motion, None);
        let right = vis_framing::framing(FRAME, mirror, &[], motion, None);
        let (l, r) = (
            left.lead_room.expect("panned"),
            right.lead_room.expect("panned"),
        );
        assert!(l > 0.20 && r > 0.20, "left {l:.3}, right {r:.3}");
        assert!(
            (l - r).abs() < 1e-6,
            "mirrored pans read the same: {l} vs {r}"
        );
        let policy = vis_framing::FramingPolicy::sport();
        assert!(
            (vis_framing::framing_score(&left, &policy)
                - vis_framing::framing_score(&right, &policy))
            .abs()
                < 1e-6
        );

        // A still frame: no motion, so lead room is absent (not zero), and the
        // sport score is the one without a lead term.
        let still = pan_motion(false, Some(pan));
        assert_eq!(still, None);
        let held = vis_framing::framing(FRAME, car, &[], still, None);
        assert_eq!(held.lead_room, None);
        assert_eq!(
            vis_framing::framing_score(&held, &policy),
            vis_framing::framing_score(
                &held,
                &vis_framing::FramingPolicy {
                    lead_weight: 0.0,
                    ..policy
                }
            )
        );
    }

    fn album(preset: &str, overrides: &str) -> Settings {
        let patch: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&format!(
            r#"{{"scan_profile":"{preset}","overrides":{overrides}}}"#
        ))
        .unwrap();
        Settings::default().apply(&patch)
    }

    #[test]
    fn the_detector_is_asked_only_for_what_the_lanes_look_for() {
        let car = detect::VEHICLES;
        // Circuit racing: cars, bikes and trucks plus people; no animals.
        let o = detect_options(&album("motorsport", "{}"));
        assert!(car.iter().all(|c| o.classes.contains(c)));
        assert!(o.classes.contains(&detect::PERSON));
        assert!(!o.classes.contains(&detect::ANIMALS[1]));
        // A portrait session never asks for a car ...
        let o = detect_options(&album("portrait", "{}"));
        assert!(car.iter().all(|c| !o.classes.contains(c)));
        // ... unless the album switches vehicles on.
        let o = detect_options(&album("portrait", r#"{"vehicles":true}"#));
        assert!(car.iter().all(|c| o.classes.contains(c)));
        // Shows are not car shoots by default; the switch brings cars back.
        assert!(!detect_options(&album("event-shows", "{}"))
            .classes
            .contains(&2));
        assert!(
            detect_options(&album("event-shows", r#"{"vehicles":true}"#))
                .classes
                .contains(&2)
        );
        // Switching vehicles off on a car shoot drops every vehicle class.
        let o = detect_options(&album("motorsport-track", r#"{"vehicles":false}"#));
        assert!(car.iter().all(|c| !o.classes.contains(c)));
        assert!(o.classes.contains(&detect::PERSON));
        // Even with trucks switched off, a motorsport album still asks for bus
        // and truck: the detector may label a race car either one, and a
        // vehicle is a vehicle whatever the label says.
        let patch: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(r#"{"scan_profile":"motorsport","include_trucks":false}"#)
                .unwrap();
        let o = detect_options(&Settings::default().apply(&patch));
        for class in [2, 5, 7] {
            assert!(
                o.classes.contains(&class),
                "class {class} is asked for on a motorsport album"
            );
        }
        // People and animals switch both ways too.
        let o = detect_options(&album("wedding", r#"{"people":false}"#));
        assert!(!o.classes.contains(&detect::PERSON));
        let o = detect_options(&album("wildlife-birds", r#"{"animals":false}"#));
        assert!(o.classes.is_empty());
        // Aircraft and bicycles name their own classes, never cars. Aviation
        // also looks for the crew the cockpit-pilot moment asks about.
        assert_eq!(
            detect_options(&album("aviation", "{}")).classes,
            vec![4, detect::PERSON]
        );
        assert_eq!(detect_options(&album("sport-cycling", "{}")).classes[0], 1);
        assert!(!detect_options(&album("sport-cycling", "{}"))
            .classes
            .contains(&2));
    }

    /// A rodeo is a bull and the rider on it: the detector is asked for people and
    /// animals, never for a car, and the identify run it starts is the moments judge.
    #[test]
    fn a_rodeo_asks_for_the_rider_and_the_animal_not_for_cars() {
        let settings = album("sport-rodeo", "{}");
        let o = detect_options(&settings);
        assert!(o.classes.contains(&detect::PERSON));
        for class in detect::ANIMALS {
            assert!(
                o.classes.contains(&class),
                "class {class} is asked for on a rodeo album"
            );
        }
        assert!(
            detect::VEHICLES.iter().all(|c| !o.classes.contains(c)),
            "a rodeo asks for no vehicle class"
        );
        let lanes = settings.lanes();
        assert!(!lanes.identifies() && lanes.moments_detect);
    }

    #[test]
    fn the_readers_a_preset_does_not_need_are_off_in_the_resolved_settings() {
        let on = |s: &Settings| (s.read_plates, s.read_numbers, s.identify_make_model);
        // Circuit racing: numbers and livery, no plates.
        assert_eq!(
            on(&album("motorsport", "{}").resolved()),
            (false, true, true)
        );
        // Car meets: plates and model, no race numbers.
        assert_eq!(
            on(&album("motorsport-meet", "{}").resolved()),
            (true, false, true)
        );
        // Weddings read nothing from vehicles.
        assert_eq!(
            on(&album("wedding", "{}").resolved()),
            (false, false, false)
        );
        // Either direction is the album's to choose.
        assert_eq!(
            on(&album("motorsport-meet", r#"{"numbers":true}"#).resolved()),
            (true, true, true)
        );
        assert_eq!(
            on(&album("motorsport", r#"{"vehicles":false}"#).resolved()),
            (false, false, false)
        );
        // The global master switch still wins.
        let mut s = album("motorsport-meet", "{}");
        s.read_plates = false;
        assert!(!s.resolved().read_plates);
    }

    fn portrait_lanes() -> conrod_core::profile::Lanes {
        conrod_core::profile::Lanes::defaults(ShootPreset::Portrait)
    }

    #[test]
    fn a_frame_takes_its_sharpest_subject() {
        // Every other kind still takes its sharpest subject.
        let people = [
            ("person", [0.0, 0.0, 10.0, 10.0], 0.91),
            ("person", [0.0, 0.0, 50.0, 50.0], 0.99),
        ];
        assert_eq!(frame_rating(&portrait_lanes(), &people, None), 0.99);
    }

    /// The frame the two subject-blur tests share.
    const SUBJECT_FRAME: (usize, usize) = (4000, 1800);
    const CAR_BOX: [f64; 4] = [1000.0, 400.0, 2600.0, 1400.0];
    const CAR: [usize; 4] = [1100, 450, 2500, 1350];

    /// Hash-driven two-level blocks of `cell` px: edges lie far apart, which is
    /// the one pattern `edgeblur` reads honestly. A fine periodic checkerboard
    /// is not: the re-blur barely attenuates a pattern that repeats every 16 px,
    /// so the ratio reads it as blurred.
    fn blocks(w: usize, h: usize, cell: usize, lo: f32, hi: f32, seed: usize) -> Vec<f32> {
        (0..w * h)
            .map(|i| {
                let (x, y) = (i % w, i / w);
                let on = hash(x / cell + seed, y / cell).is_multiple_of(2);
                if on {
                    hi
                } else {
                    lo
                }
            })
            .collect()
    }

    /// A separable box blur of radius `r`, edge-clamped, sliding window.
    fn box_blur(src: &[f32], w: usize, h: usize, r: usize) -> Vec<f32> {
        let win = (2 * r + 1) as f32;
        let mut tmp = vec![0f32; w * h];
        for y in 0..h {
            let row = &src[y * w..(y + 1) * w];
            let mut acc: f32 = (0..=r).map(|i| row[i.min(w - 1)]).sum::<f32>()
                + (1..=r).map(|_| row[0]).sum::<f32>();
            for x in 0..w {
                tmp[y * w + x] = acc / win;
                acc += row[(x + r + 1).min(w - 1)] - row[x.saturating_sub(r)];
            }
        }
        let mut out = vec![0f32; w * h];
        for x in 0..w {
            let mut acc: f32 = (0..=r).map(|i| tmp[i.min(h - 1) * w + x]).sum::<f32>()
                + (1..=r).map(|_| tmp[x]).sum::<f32>();
            for y in 0..h {
                out[y * w + x] = acc / win;
                acc += tmp[(y + r + 1).min(h - 1) * w + x] - tmp[y.saturating_sub(r) * w + x];
            }
        }
        out
    }

    /// The frame the two subject-blur tests share: a bright sharp background
    /// with a dark car of coarse blocks in the middle of `CAR_BOX`, its own
    /// 1400x900 rectangle inside the detection box so the margins are
    /// background. `bg_blur`/`car_blur` are box-blur passes (radius 4, about
    /// 2.6 px of sigma per pass).
    fn subject_frame(bg_blur: usize, car_blur: usize) -> Gray {
        let (w, h) = SUBJECT_FRAME;
        let mut data = blocks(w, h, 32, 25.0, 235.0, 1);
        for _ in 0..bg_blur {
            data = box_blur(&data, w, h, 4);
        }
        let [x0, y0, x1, y1] = CAR;
        let (cw, ch) = (x1 - x0, y1 - y0);
        let mut car = blocks(cw, ch, 60, 12.0, 112.0, 2);
        for _ in 0..car_blur {
            car = box_blur(&car, cw, ch, 4);
        }
        for y in 0..ch {
            for x in 0..cw {
                data[(y0 + y) * w + x0 + x] = car[y * cw + x];
            }
        }
        Gray::new(
            w,
            h,
            data.iter()
                .map(|v| v.round().clamp(0.0, 255.0) as u8)
                .collect(),
        )
    }

    #[test]
    fn a_blurred_subject_is_not_rescued_by_a_sharp_background_in_its_box() {
        let strict = sharpness::BlurStrictness::Strict;
        let long = SUBJECT_FRAME.0.max(SUBJECT_FRAME.1);
        let frame = subject_frame(0, 3);
        // The old reading, inside the whole box: the sharp banner in the
        // margins is what it sees, so a heavily blurred car passes as sharp.
        let whole = conrod_vision::edgeblur::measure(&frame, Some([1000, 400, 2600, 1400]))
            .sigma_worst_at_reference(long);
        let old = sharpness::rating_from_blur(whole, strict).unwrap();
        assert!(
            sharpness::stars_for(old) >= 4,
            "the sharp background should read sharp on its own: sigma {whole:.3} -> {old:.3}"
        );
        // The worse of the box and its centre sees the car.
        let blur = subject_blur(&frame, CAR_BOX, long);
        assert!(
            blur.centre.is_finite() && blur.centre > blur.whole,
            "the centre must be the blurred part: whole {:.3}, centre {:.3}",
            blur.whole,
            blur.centre
        );
        let score = sharpness::rating_from_blur(blur.worst, strict).unwrap();
        assert!(
            score < sharpness::KEEPER_MIN_RATING,
            "a blurred subject must not be a keeper: sigma {:.3} -> {score:.3}",
            blur.worst
        );
        // The same frame with a sharp car: the change is not a blanket penalty.
        let sharp = subject_blur(&subject_frame(0, 0), CAR_BOX, long);
        let score = sharpness::rating_from_blur(sharp.worst, strict).unwrap();
        assert!(
            sharpness::stars_for(score) >= 4,
            "a sharp car on the same background stays above four stars: sigma {:.3} -> {score:.3}",
            sharp.worst
        );
    }

    /// A frame shaken all over (CHB_7122): everything heavily blurred, with
    /// faint one-pixel diagonal streaks left on top, which is what the edge
    /// census finds and calls crisp.
    fn shaken_frame() -> Gray {
        let (w, h) = SUBJECT_FRAME;
        // The shake moves the whole picture: the car's outline smears with it.
        let sharp = subject_frame(0, 0);
        // Overcast and flat, as the real frame was: a third of the tonal range.
        let mut data: Vec<f32> = sharp
            .data
            .iter()
            .map(|&v| 128.0 + (v as f32 - 128.0) * 0.3)
            .collect();
        // Heavy enough that the smeared edges are fainter than the streaks,
        // as on the real frame (car contrast 8.1, sigma read 0.84 px).
        for _ in 0..16 {
            data = box_blur(&data, w, h, 4);
        }
        for y in 0..h {
            for x in 0..w {
                if (x + y) % 23 == 0 {
                    data[y * w + x] += 6.0;
                }
            }
        }
        Gray::new(
            w,
            h,
            data.iter()
                .map(|v| v.round().clamp(0.0, 255.0) as u8)
                .collect(),
        )
    }

    #[test]
    fn a_subject_shaken_all_over_is_smeared_however_crisp_its_streaks_read() {
        let long = SUBJECT_FRAME.0.max(SUBJECT_FRAME.1);
        let shaken = subject_blur(&shaken_frame(), CAR_BOX, long);
        assert!(
            smeared(&shaken),
            "faint streaks over a smeared car are not focus: contrast {:.1}, sigma {:.2}",
            shaken.contrast,
            shaken.worst
        );
        for (name, frame) in [
            ("sharp car", subject_frame(0, 0)),
            ("sharp car, blurred background", subject_frame(2, 0)),
        ] {
            let blur = subject_blur(&frame, CAR_BOX, long);
            assert!(
                !smeared(&blur),
                "{name} must not be smeared: contrast {:.1}",
                blur.contrast
            );
        }
    }

    #[test]
    fn a_sharp_subject_over_a_blurred_background_stays_sharp() {
        let strict = sharpness::BlurStrictness::Strict;
        let long = SUBJECT_FRAME.0.max(SUBJECT_FRAME.1);
        let frame = subject_frame(2, 0);
        // The margins really are blurred and still measurable: a strip of the
        // box outside the car measures as a blur miss.
        let strip = conrod_vision::edgeblur::measure(&frame, Some([1000, 400, 1100, 1400]))
            .sigma_worst_at_reference(long);
        let margin = sharpness::rating_from_blur(strip, strict).unwrap();
        assert!(
            margin < sharpness::KEEPER_MIN_RATING,
            "the background in the margins should read blurred: sigma {strip:.3} -> {margin:.3}"
        );
        // The centre is the sharp subject, so the worse of the two stays sharp.
        let blur = subject_blur(&frame, CAR_BOX, long);
        let centre = sharpness::rating_from_blur(blur.centre, strict).unwrap();
        assert!(
            sharpness::stars_for(centre) >= 4,
            "the centre must read sharp on its own: sigma {:.3} -> {centre:.3}",
            blur.centre
        );
        let score = sharpness::rating_from_blur(blur.worst, strict).unwrap();
        assert!(
            sharpness::stars_for(score) >= 4,
            "a sharp subject over a blurred background stays above four stars: sigma {:.3} -> {score:.3}",
            blur.worst
        );
    }

    #[test]
    fn rate_detected_caps_obliterated_flat_blur_instead_of_keeping_tile_score() {
        // Near-flat washed-out subject (contrast < MIN_CONTRAST) with an
        // artificially high 1024 px tile score must be capped at BLURRED_CAP,
        // not left at 4 stars.
        let (w, h) = (1000, 700);
        let mut data = vec![128u8; w * h];
        for y in 0..h {
            for x in 0..w {
                data[y * w + x] = 128 + ((x / 64 + y / 64) % 2) as u8 * 2;
            }
        }
        let frame = Gray::new(w, h, data);
        let mut focus = sharpness::Sharpness {
            measured: true,
            score: 0.86,
            ..Default::default()
        };
        assert!(rate_detected(
            &mut focus,
            &frame,
            [100.0, 100.0, 900.0, 600.0],
            None,
            "moderate"
        ));
        assert!(
            focus.score <= flaw::BLURRED_CAP,
            "obliterated flat subject must not keep its tile score: {:.3}",
            focus.score
        );
    }

    #[test]
    fn upright_lines_behind_a_close_up_do_not_make_it_a_smeared_car() {
        // Upright streaks behind the box give a steady axis of 90 degrees. The
        // subject has crisp upright lines too, like a grille: it is soft only
        // along that guessed axis, and nothing in it is smeared sideways.
        let (w, h) = (1800, 1200);
        let (x0, y0, x1, y1) = (450usize, 420usize, 1350usize, 780usize);
        let base = subject_frame(0, 0);
        let car = |x: usize, y: usize| {
            u32::from(base.data[(y + 400) % base.height * base.width + (x + 900) % base.width])
        };
        let mut data = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                data[y * w + x] = if (x0..x1).contains(&x) && (y0..y1).contains(&y) {
                    ((y - 8..=y + 8).map(|sy| car(x, sy)).sum::<u32>() / 17) as u8
                } else {
                    (128.0 + 70.0 * (x as f64 * 0.45).sin()) as u8
                };
            }
        }
        let grey = Gray::new(w, h, data);
        let bbox = [x0 as f64, y0 as f64, x1 as f64, y1 as f64];
        let axis = conrod_vision::streaks::background_pan(&grey, bbox)
            .filter(|p| p.consistency >= 0.5)
            .map(|p| p.axis_deg);
        assert!(
            axis.is_some_and(|a| (a.abs() - 90.0).abs() < 10.0),
            "{axis:?}"
        );
        let mut focus = sharpness::Sharpness {
            measured: true,
            score: 0.85,
            ..Default::default()
        };
        finalize_detected_focus(
            &mut focus,
            &grey,
            bbox,
            "vehicle",
            true,
            &Settings::default(),
            "moderate",
        );
        assert_eq!(focus.score, 0.85);
    }

    #[test]
    fn finalize_detected_focus_culls_heavy_motion_smear_and_reads_pan_sharp_end() {
        // Build a synthetic pan: horizontally streaked background outside the
        // car box, and a car box with either (a) heavy horizontal motion smear
        // all over or (b) sharp left end + smeared right end.
        let (w, h) = (1800, 1200);
        let base = subject_frame(0, 0);
        let crop_base = |x: usize, y: usize| -> u8 {
            let sx = x % base.width;
            let sy = y % base.height;
            base.data[sy * base.width + sx]
        };
        let bbox = [450.0, 420.0, 1350.0, 780.0];
        let (x0, y0, x1, y1) = (450usize, 420usize, 1350usize, 780usize);

        // Background: strong horizontal streaks (sinusoidal y-stripes -> coherence ~1.0, axis 0 deg).
        let mut bg = vec![0u8; w * h];
        for y in 0..h {
            let v = (128.0 + 70.0 * (y as f64 * 0.45).sin()) as u8;
            for x in 0..w {
                bg[y * w + x] = v;
            }
        }

        // Sharp car texture inside bbox.
        let mut car = vec![0u8; w * h];
        for y in y0..y1 {
            for x in x0..x1 {
                car[y * w + x] = crop_base(x + 900, y + 400);
            }
        }
        // Horizontally smeared version of the car (17 px horizontal box blur).
        let mut smeared_car = car.clone();
        for y in y0..y1 {
            for x in x0..x1 {
                let mut acc = 0u32;
                for d in -8isize..=8 {
                    let sx = (x as isize + d).clamp(x0 as isize, (x1 - 1) as isize) as usize;
                    acc += u32::from(car[y * w + sx]);
                }
                smeared_car[y * w + x] = (acc / 17) as u8;
            }
        }

        // Case 1: completely smeared car on a streaked background must drop
        // below BLURRED_BELOW and MUST NOT be excused as a 3-star pan.
        let mut badly_smeared = bg.clone();
        for y in y0..y1 {
            for x in x0..x1 {
                badly_smeared[y * w + x] = smeared_car[y * w + x];
            }
        }
        let grey_bad = Gray::new(w, h, badly_smeared);
        let cfg = Settings::default();
        let mut focus_bad = sharpness::Sharpness {
            measured: true,
            score: 0.85,
            sharp_end: "right",
            ..Default::default()
        };
        finalize_detected_focus(
            &mut focus_bad,
            &grey_bad,
            bbox,
            "vehicle",
            true,
            &cfg,
            "moderate",
        );
        assert!(
            focus_bad.score < cfg.blurred_below,
            "heavily motion-smeared car must drop below BLURRED_BELOW: {:.3}",
            focus_bad.score
        );
        assert!(
            !focus_bad.panning,
            "heavily motion-smeared car must not be flagged as a held pan"
        );

        // Case 2: sharp left end, smeared right end on a streaked background
        // must be flagged panning with sharp_end == "left" (overriding wrong
        // tile-based "right").
        let mut partial = bg;
        let split = x0 + (x1 - x0) / 3 + 30;
        for y in y0..y1 {
            for x in x0..x1 {
                partial[y * w + x] = if x < split {
                    car[y * w + x]
                } else {
                    smeared_car[y * w + x]
                };
            }
        }
        let grey_partial = Gray::new(w, h, partial);
        let mut focus_partial = sharpness::Sharpness {
            measured: true,
            score: 0.88,
            sharp_end: "right",
            ..Default::default()
        };
        finalize_detected_focus(
            &mut focus_partial,
            &grey_partial,
            bbox,
            "vehicle",
            true,
            &cfg,
            "moderate",
        );
        assert!(focus_partial.panning, "partial sharp pan must be panning");
        assert_eq!(
            focus_partial.sharp_end, "left",
            "native pan_sharp_end must override wrong tile sharp_end"
        );
    }

    /// Separable Gaussian blur on a grayscale buffer for deterministic blur tests.
    fn gaussian_blur(src: &Gray, sigma: f64) -> Gray {
        let r = (sigma * 3.0).ceil() as isize;
        let kernel: Vec<f64> = (-r..=r)
            .map(|i| (-((i * i) as f64) / (2.0 * sigma * sigma)).exp())
            .collect();
        let sum: f64 = kernel.iter().sum();
        let kernel: Vec<f64> = kernel.into_iter().map(|v| v / sum).collect();
        let (w, h) = (src.width, src.height);
        let mut tmp = vec![0.0f64; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut acc = 0.0;
                for (ki, &wt) in kernel.iter().enumerate() {
                    let sx = (x as isize + ki as isize - r).clamp(0, w as isize - 1) as usize;
                    acc += f64::from(src.data[y * w + sx]) * wt;
                }
                tmp[y * w + x] = acc;
            }
        }
        let mut out = vec![0u8; w * h];
        for y in 0..h {
            for x in 0..w {
                let mut acc = 0.0;
                for (ki, &wt) in kernel.iter().enumerate() {
                    let sy = (y as isize + ki as isize - r).clamp(0, h as isize - 1) as usize;
                    acc += tmp[sy * w + x] * wt;
                }
                out[y * w + x] = acc.round().clamp(0.0, 255.0) as u8;
            }
        }
        Gray::new(w, h, out)
    }

    #[test]
    fn frame_focal_rates_shallow_dof_closeup_sharp_and_blurred_frame_blurred() {
        // Sharp high-contrast detail in ~15% of frame over smooth bokeh rest of frame.
        let closeup = detail_shot(768, 0.15);
        let sharp = rate_frame_focal(&closeup, sharpness::BlurStrictness::Moderate, None);
        let sharp_score = sharp.score.expect("shallow-DOF close-up is measurable");
        assert!(
            sharp_score >= sharpness::SHARP_AT,
            "shallow-DOF close-up must rate Sharp (>= {}): got {sharp_score:.4}",
            sharpness::SHARP_AT
        );

        // AF box may rescue a softer frame, but NEVER lowers a crisp FrameFocal frame.
        let with_soft_af =
            rate_frame_focal(&closeup, sharpness::BlurStrictness::Moderate, Some(0.35));
        assert!(
            with_soft_af.score.unwrap() >= sharp_score,
            "soft AF box must never lower a crisp FrameFocal frame: {:?} vs {sharp_score}",
            with_soft_af.score
        );

        // Genuinely Gaussian-blurred frame (heavy uniform defocus across entire frame)
        // must rate Blurred (< BLURRED_BELOW).
        let blurred_frame = gaussian_blur(&closeup, 7.0);
        let blurred = rate_frame_focal(&blurred_frame, sharpness::BlurStrictness::Moderate, None);
        let blurred_score = blurred.score.unwrap_or(0.0);
        assert!(
            blurred_score < sharpness::BLURRED_BELOW,
            "uniformly Gaussian-blurred frame must rate Blurred (< {}): got {blurred_score:.4}",
            sharpness::BLURRED_BELOW
        );
    }

    #[test]
    fn dealership_scan_skips_yolo_and_emits_zero_detections() {
        let dir =
            std::env::temp_dir().join(format!("conrod-dealer-no-yolo-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let gray = detail_shot(768, 0.15);
        let mut rgb = Vec::with_capacity(gray.width * gray.height * 3);
        for &v in &gray.data {
            rgb.extend_from_slice(&[v, v, v]);
        }
        let path = dir.join("wheel.jpg");
        crate::desktop::save_jpeg(&Rgb::new(gray.width, gray.height, rgb), &path).unwrap();

        // Point CONROD_HOME to an empty temp dir so neither YOLO nor DealerTagger exists.
        let _guard = HOME_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let old_home = std::env::var_os("CONROD_HOME");
        let empty_home = dir.join("empty-home");
        std::fs::create_dir_all(empty_home.join("models")).unwrap();
        std::env::set_var("CONROD_HOME", &empty_home);

        let settings = Settings {
            scan_profile: "auto-dealer".into(),
            use_dealer_tagger: true,
            ..Settings::default()
        };
        let progress =
            crate::progress::for_scan(9, &settings, false, crate::pace::Paces::default());
        let seen: Arc<Mutex<Vec<ScanResult>>> = Arc::new(Mutex::new(Vec::new()));
        let sink = seen.clone();
        let scan = scan_files(
            vec![path],
            settings.clone(),
            ScanProfile::parse(&settings.scan_profile),
            TaskHub::new(),
            Some(progress.clone()),
            move |res| lock(&sink).push(res),
        );
        while !scan.is_finished() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }

        match old_home {
            Some(v) => std::env::set_var("CONROD_HOME", v),
            None => std::env::remove_var("CONROD_HOME"),
        }
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(
            *lock(&scan.error),
            None,
            "scan must succeed without YOLO on disk"
        );
        let results = lock(&seen);
        assert_eq!(results.len(), 1);
        let frame = results[0].as_ref().expect("frame scanned cleanly");
        assert!(
            frame.subjects.is_empty(),
            "DetectMode::None emits 0 detections"
        );
        assert!(
            frame.rating >= sharpness::SHARP_AT,
            "shallow-DOF detail shot scanned under FrameFocal must rate Sharp: {}",
            frame.rating
        );
        assert!(
            frame.census.obstructed.is_none(),
            "FrameFocal never flags Obstruction"
        );
        let snap = progress.snapshot();
        let stage_ids: Vec<&str> = snap.pipeline.stages.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            stage_ids,
            [
                "read",
                "sharpness",
                conrod_core::progress::TAG_ANGLES,
                conrod_core::progress::READ_PLATES,
                "group",
                "pick"
            ]
        );
    }
}
