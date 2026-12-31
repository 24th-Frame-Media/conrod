//! The review model: what a card needs to know about one frame, the facet
//! lists, the filtered photo list and the burst ranks.
//!
//! Port of `frontend/src/lib/review.ts` and `frontend/src/review.mjs`. Every
//! function works on plain frames and a facts map, so the Slint grid, the
//! inspector and the keyboard all read the same numbers the React tree did.

use std::borrow::Borrow;
use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use serde_json::Value;

/// How a photo is judged, as the engine judges it for the files, the statistics
/// and Lightroom.
pub use conrod_engine::verdict::{
    empty_view, focus_sharp, frame_excluded, frame_flaw, frame_rejected, frame_stars, obstructed,
    stars_for, subject_excluded,
};

use crate::entry_check::{entry_state, number_cars, number_key, number_who, vehicle_name};
use crate::i18n::{t, tn};
use crate::moments::sure_tags;
use crate::stacks::{decision_of, group_key_of, is_rejected, keeper_ids, FrameFact};
use crate::taste::taste_order;
use crate::types::{Attributes, Detection, Frame, Review};

/// The filename, whatever separator the album path uses.
pub fn filename(path: &str) -> &str {
    path.rsplit(['\\', '/'])
        .next()
        .filter(|name| !name.is_empty())
        .unwrap_or(path)
}

/// The number a camera gives a file, for a row of frames whose names differ
/// only there: "20261011_B1000_0020.CR3" is "0020". A name that does not end
/// in a number of three digits or more is itself, without the extension.
pub fn frame_number(path: &str) -> &str {
    let name = filename(path);
    let stem = name.rsplit_once('.').map_or(name, |(stem, _)| stem);
    let digits = stem.trim_end_matches(|c: char| c.is_ascii_digit()).len();
    if stem.len() - digits >= 3 {
        &stem[digits..]
    } else {
        stem
    }
}

/// One plain sentence for a frame's own fault.
pub fn flaw_words(flaw: &str) -> Option<String> {
    match flaw {
        "blurred" => Some(t("Nothing in this photo is in focus.", None, None)),
        "overexposed" => Some(t(
            "Blown out: the highlights are clipped beyond recovery.",
            None,
            None,
        )),
        "underexposed" => Some(t(
            "Too dark: the shadows are crushed beyond recovery.",
            None,
            None,
        )),
        _ => None,
    }
}

fn rating_of(frame: &Frame) -> f64 {
    frame
        .rating
        .filter(|rating| rating.is_finite())
        .unwrap_or(-1.0)
}

/// Candidate rank 1..`top` per frame id for one burst; the keeper is always
/// rank 1. Frames beyond `top` are absent. Manual stars first, then not
/// rejected, then rating, then the engine's pick on ties. A frame the engine
/// set aside (`auto_rejected`) never ranks.
pub fn burst_top_ranks<B: std::borrow::Borrow<Frame>>(
    group: &[B],
    is_pick: impl Fn(&Frame) -> bool,
    auto_rejected: impl Fn(&Frame) -> bool,
    top: usize,
) -> Vec<(i64, i64)> {
    let mut eligible: Vec<&Frame> = group
        .iter()
        .map(std::borrow::Borrow::borrow)
        .filter(|frame: &&Frame| {
            (frame.rejected == 0 || frame.manual_stars.is_some()) && !auto_rejected(frame)
        })
        .collect();
    eligible.sort_by(|a, b| {
        b.manual_stars
            .is_some()
            .cmp(&a.manual_stars.is_some())
            .then_with(|| {
                b.manual_stars
                    .unwrap_or(0)
                    .cmp(&a.manual_stars.unwrap_or(0))
            })
            .then_with(|| rating_of(b).total_cmp(&rating_of(a)))
            .then_with(|| (is_pick(b) as i64).cmp(&(is_pick(a) as i64)))
    });
    let pick = eligible.iter().copied().find(|frame| is_pick(frame));
    let mut list: Vec<&Frame> = Vec::with_capacity(eligible.len());
    if let Some(pick) = pick {
        list.push(pick);
        list.extend(eligible.iter().copied().filter(|frame| frame.id != pick.id));
    } else {
        list.extend(eligible);
    }
    list.into_iter()
        .take(top)
        .enumerate()
        .map(|(index, frame)| (frame.id, index as i64 + 1))
        .collect()
}

/// Frames that survive a plain search, star floor and reject choice.
pub fn filter_frames(frames: &[Frame], search: &str, min_stars: i64, rejected: &str) -> Vec<Frame> {
    let needle = search.trim().to_lowercase();
    frames
        .iter()
        .filter(|frame| {
            (needle.is_empty() || frame.path.to_lowercase().contains(&needle))
                && frame_stars(frame) >= min_stars
                && (rejected == "all" || (frame.rejected != 0) == (rejected == "rejected"))
        })
        .cloned()
        .collect()
}

/// Frames the scan could not read: it recorded an error in place of a measurement.
pub fn failed_frames(frames: &[Frame]) -> Vec<Frame> {
    frames
        .iter()
        .filter(|frame| frame.status == "error")
        .cloned()
        .collect()
}

/// Every frame in the album failed to read, so filters and groupings have
/// nothing to work with.
pub fn all_frames_failed(frames: &[Frame]) -> bool {
    !frames.is_empty() && frames.iter().all(|frame| frame.status == "error")
}

/// What a card, facet list and search need to know about one frame, read once
/// per review load.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ReviewFrameFacts {
    pub dets: Vec<Detection>,
    pub plates: Vec<String>,
    pub numbers: Vec<String>,
    /// Make and model, team, and subject classes seen in the frame.
    pub makes: Vec<String>,
    pub teams: Vec<String>,
    pub subjects: Vec<String>,
    /// The shoot's moments the judge was sure of.
    pub moments: Vec<String>,
    pub plate: Option<String>,
    pub number: Option<String>,
    pub vehicle: Option<String>,
    /// The local make/model classifier's answer, for the inspector line; none
    /// when it abstained or named another marque than the make already read.
    pub classifier: Option<ClassifierFacts>,
    pub colour: Option<String>,
    pub colour_css: Option<String>,
    pub team: Option<String>,
    pub panned: bool,
    pub pick: bool,
    pub cull: Option<String>,
    pub cull_detail: Option<String>,
    /// A pan whose main subject is sharp at one end only, the other soft.
    pub sharp_end: Option<String>,
    /// A frame the detector found no vehicle in that the camera's focus keeps.
    pub keep_note: Option<String>,
    /// One plain sentence: the main car and why this frame was kept or set aside.
    pub why: Option<String>,
    pub text: String,
    pub reviewed: bool,
}

/// The vehicle classifier's read of one frame: the class it named and how
/// sure it was.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ClassifierFacts {
    pub label: String,
    pub confidence: Option<f64>,
}

impl FrameFact for ReviewFrameFacts {
    fn pick(&self) -> bool {
        self.pick
    }

    fn cull(&self) -> Option<&str> {
        self.cull.as_deref()
    }
}

/// One line in a facet list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FacetItem {
    pub value: String,
    pub count: i64,
    /// The car or subject it names.
    pub who: String,
    pub thumb: Option<String>,
    /// Every subject behind it has a number the entry list does not have.
    pub unsure: bool,
    pub note: Option<String>,
}

/// One facet choice: a kind and the value to keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Facet {
    pub kind: String,
    pub value: String,
}

/// The photo views the Show section offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    All,
    Keepers,
    /// The best frame of each burst among the newest session's photos
    /// (frames with an id above the album's boundary; see
    /// [`crate::stacks::newest_pick_ids`]).
    Newest,
    Undecided,
    Rejected,
    Top3,
    NeedsLook,
}

impl View {
    pub fn parse(id: &str) -> View {
        match id {
            "keepers" => View::Keepers,
            "newest" => View::Newest,
            "undecided" => View::Undecided,
            "rejected" => View::Rejected,
            "top3" => View::Top3,
            "needsLook" => View::NeedsLook,
            _ => View::All,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            View::All => "all",
            View::Keepers => "keepers",
            View::Newest => "newest",
            View::Undecided => "undecided",
            View::Rejected => "rejected",
            View::Top3 => "top3",
            View::NeedsLook => "needsLook",
        }
    }
}

/// The orders the toolbar offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sort {
    Review,
    Best,
    Worst,
    Frame,
    Pick,
    Taste,
    /// By the car's number, each burst in one piece ([`cars_of_bursts`]).
    Car,
}

impl Sort {
    pub fn parse(id: &str) -> Sort {
        match id {
            "review" => Sort::Review,
            "best" => Sort::Best,
            "worst" => Sort::Worst,
            "pick" => Sort::Pick,
            "taste" => Sort::Taste,
            "car" => Sort::Car,
            _ => Sort::Frame,
        }
    }

    pub fn id(self) -> &'static str {
        match self {
            Sort::Review => "review",
            Sort::Best => "best",
            Sort::Worst => "worst",
            Sort::Frame => "frame",
            Sort::Pick => "pick",
            Sort::Taste => "taste",
            Sort::Car => "car",
        }
    }
}

/// Everything the toolbar sends to the one filtered list.
#[derive(Debug, Clone, PartialEq)]
pub struct Filters {
    pub search: String,
    pub min_stars: i64,
    pub view: View,
    pub sort: Sort,
    pub facet: Option<Facet>,
    /// A Lightroom colour label the photos must carry.
    pub label: Option<String>,
    /// The newest session's edge for [`View::Newest`]: frames with an id
    /// above it are the newest import. 0 is the whole album (a first import
    /// or an album saved before the boundary existed).
    pub newest_after_id: i64,
}

impl Default for Filters {
    fn default() -> Self {
        Filters {
            search: String::new(),
            min_stars: 0,
            view: View::All,
            sort: Sort::Frame,
            facet: None,
            label: None,
            newest_after_id: 0,
        }
    }
}

/// Values a measured star count reads as.
pub fn verdict_of(stars: i64) -> &'static str {
    if stars >= 4 {
        "good"
    } else if stars == 3 {
        "fair"
    } else if stars > 0 {
        "poor"
    } else {
        "none"
    }
}

fn attr_str(attrs: &Attributes, key: &str) -> Option<String> {
    attrs.get(key).and_then(Value::as_str).map(str::to_string)
}

/// The parsed `attributes` column with `plate` and `race_number` filled from
/// the detection's own columns when the blob does not carry them.
pub fn parse_attributes(detection: &Detection) -> Attributes {
    let mut attrs = match detection.attributes.as_deref() {
        Some(raw) if !raw.trim().is_empty() => match serde_json::from_str::<Value>(raw) {
            Ok(Value::Object(map)) => map,
            _ => Attributes::new(),
        },
        _ => Attributes::new(),
    };
    let or_column = |attrs: &Attributes, key: &str, column: Option<&String>| match attrs.get(key) {
        None | Some(Value::Null) => column.map(|value| Value::String(value.clone())),
        Some(value) => Some(value.clone()),
    };
    if let Some(plate) = or_column(&attrs, "plate", detection.plate.as_ref()) {
        attrs.insert("plate".into(), plate);
    }
    if let Some(number) = or_column(&attrs, "race_number", detection.number.as_ref()) {
        attrs.insert("race_number".into(), number);
    }
    attrs
}

fn first_present(attrs: &[Attributes], key: &str) -> Option<String> {
    attrs
        .iter()
        .find_map(|attrs| attr_str(attrs, key).filter(|value| !value.is_empty()))
}

/// One name for a make, so a badge read and a classifier class can be
/// compared: letters only, lowercased, with the browser's aliases
/// (`makeKey` in `frontend/src/review.mjs`).
fn make_key(make: &str) -> String {
    let key: String = make
        .to_lowercase()
        .chars()
        .filter(char::is_ascii_alphabetic)
        .collect();
    match key.as_str() {
        "vw" => "volkswagen".into(),
        "chevy" => "chevrolet".into(),
        "merc" | "mercedesbenz" => "mercedes".into(),
        _ => key,
    }
}

/// Whether a classifier's make can stand beside a make the model already
/// read (`makesAgree` in `frontend/src/review.mjs`): either name may be the
/// other's prefix, and a blank one agrees with anything.
fn makes_agree(a: Option<&str>, b: Option<&str>) -> bool {
    let left = make_key(a.unwrap_or_default());
    let right = make_key(b.unwrap_or_default());
    if left.is_empty() || right.is_empty() {
        return true;
    }
    left == right || left.starts_with(&right) || right.starts_with(&left)
}

fn unique(values: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for value in values {
        if value.is_empty() || out.contains(&value) {
            continue;
        }
        out.push(value);
    }
    out
}

fn region_is(detection: &Detection, kind: &str) -> bool {
    detection.region_type.as_deref().unwrap_or("vehicle") == kind
}

fn bystander(detection: &Detection) -> bool {
    detection.bystander.unwrap_or(0) != 0
}

fn blank(value: Option<&str>) -> bool {
    value.is_none_or(|value| value.is_empty())
}

/// Readable "why flagged" text for a tooltip: the cull reason plus the scores
/// behind it.
pub fn cull_detail(frame: &Frame, dets: &[Detection]) -> Option<String> {
    if frame.rejected != 0 {
        return Some(t("Manually rejected", None, None));
    }
    if let Some(flaw) = frame_flaw(frame) {
        return Some(match frame.rating {
            Some(rating) => t(
                "{reason} · rating {rating}",
                Some(&[("reason", flaw), ("rating", format!("{rating:.2}"))]),
                None,
            ),
            None => flaw,
        });
    }
    let culled = dets.iter().find(|detection| {
        detection
            .cull_reason
            .as_deref()
            .is_some_and(|r| !r.is_empty())
    })?;
    let mut bits = vec![culled.cull_reason.clone().unwrap_or_default()];
    if let Some(rating) = culled.rating {
        bits.push(format!(
            "rating {rating:.2} ({})",
            culled.rating_verdict.as_deref().unwrap_or("unrated")
        ));
    }
    if let Some(end) = culled.sharp_end.as_deref().filter(|end| !end.is_empty()) {
        bits.push(format!("sharp end: {end}"));
    }
    if let Some(quality) = culled.quality {
        bits.push(format!("quality {quality:.2}"));
    }
    Some(bits.join(" · "))
}

/// The detection the frame is about: a vehicle, the burst pick first, then the
/// sharpest.
pub fn main_detection<D: Borrow<Detection>>(dets: &[D]) -> Option<&Detection> {
    if dets.is_empty() {
        return None;
    }
    let dets: Vec<&Detection> = dets.iter().map(Borrow::borrow).collect();
    let vehicles: Vec<&Detection> = dets
        .iter()
        .copied()
        .filter(|detection| region_is(detection, "vehicle") && !bystander(detection))
        .collect();
    let pool: Vec<&Detection> = if vehicles.is_empty() {
        dets.iter()
            .copied()
            .filter(|detection| !bystander(detection))
            .collect()
    } else {
        vehicles
    };
    let candidates: Vec<&Detection> = if pool.is_empty() { dets } else { pool };
    if let Some(pick) = candidates
        .iter()
        .find(|detection| detection.burst_pick.unwrap_or(0) != 0)
    {
        return Some(pick);
    }
    let mut sorted = candidates;
    sorted.sort_by(|a, b| {
        let key =
            |detection: &Detection| detection.rating.or(detection.sharpness).unwrap_or(f64::NAN);
        key(b).partial_cmp(&key(a)).unwrap_or(Ordering::Equal)
    });
    sorted.first().copied()
}

/// The name a subject was read as, or `None` when nothing identified it.
pub fn read_subject_name(detection: &Detection) -> Option<String> {
    let attrs = parse_attributes(detection);
    let number = attr_str(&attrs, "race_number").or_else(|| detection.number.clone());
    if let Some(number) = number.filter(|number| !number.is_empty()) {
        return Some(t("the #{number} car", Some(&[("number", number)]), None));
    }
    let make = vehicle_name(
        attr_str(&attrs, "make").as_deref(),
        attr_str(&attrs, "model").as_deref(),
    );
    if !make.is_empty() {
        return Some(t("the {make}", Some(&[("make", make)]), None));
    }
    let plate = attr_str(&attrs, "plate").or_else(|| detection.plate.clone());
    if let Some(plate) = plate.filter(|plate| !plate.is_empty()) {
        return Some(t(
            "the car with plate {plate}",
            Some(&[("plate", plate)]),
            None,
        ));
    }
    None
}

/// "the #32 car" / "the Porsche 911" / "the car", from what was read.
pub fn subject_name(detection: &Detection) -> String {
    read_subject_name(detection).unwrap_or_else(|| {
        if region_is(detection, "vehicle") {
            t("the car", None, None)
        } else {
            t("the subject", None, None)
        }
    })
}

fn capitalised(name: &str) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// One plain sentence for a culled subject's stored reason; never says "culled".
pub fn cull_words(reason: &str, name: &str, detection: &Detection, frame: &Frame) -> String {
    let r = reason.trim().to_lowercase();
    // `/^\d star/`: exactly one digit, then a space and "star".
    let star_reason =
        r.len() > 6 && r.as_bytes()[0].is_ascii_digit() && r[1..].starts_with(" star");
    if r == "too blurred" || r.ends_with(" soft") || star_reason {
        let soft = detection
            .rating
            .or(detection.sharpness)
            .is_some_and(|score| score < 0.606);
        if soft && focus_sharp(frame) {
            return t(
                "Soft: focus landed elsewhere, not on {name}.",
                Some(&[("name", name.to_string())]),
                None,
            );
        }
        return t(
            "Soft: {name} is out of focus.",
            Some(&[("name", name.to_string())]),
            None,
        );
    }
    let name = capitalised(name);
    if r.contains("edge") || r.contains("cut off") {
        return t(
            "{name} is cut off at the edge of the photo.",
            Some(&[("name", name)]),
            None,
        );
    }
    t(
        "{name}: {reason}.",
        Some(&[("name", name), ("reason", reason.trim().to_string())]),
        None,
    )
}

/// The inspector's one plain line: which car the frame is about, and why it was
/// kept or set aside.
pub fn why_note(frame: &Frame, dets: &[Detection], burst_size: usize) -> Option<String> {
    if frame.rejected != 0 {
        return Some(t("You rejected this photo.", None, None));
    }
    if let Some(flaw) = frame_flaw(frame) {
        return flaw_words(&flaw);
    }
    if empty_view(frame) {
        return Some(t(
            "Nothing in it: other photos show the same view with a subject there.",
            None,
            None,
        ));
    }
    let main = main_detection(dets);
    if frame_excluded(frame, dets) {
        let culled = dets
            .iter()
            .find(|detection| {
                detection
                    .cull_reason
                    .as_deref()
                    .is_some_and(|r| !r.is_empty())
                    && !bystander(detection)
            })
            .or_else(|| {
                dets.iter().find(|detection| {
                    detection
                        .cull_reason
                        .as_deref()
                        .is_some_and(|r| !r.is_empty())
                })
            });
        if let Some(detection) = culled {
            let reason = detection.cull_reason.clone().unwrap_or_default();
            return Some(cull_words(
                &reason,
                &subject_name(detection),
                detection,
                frame,
            ));
        }
        return Some(match main {
            Some(main) => t(
                "No sharp subject in this photo: {name}.",
                Some(&[("name", subject_name(main))]),
                None,
            ),
            None => t("Nothing in this photo is sharp enough.", None, None),
        });
    }
    let Some(main) = main else {
        return if dets.is_empty() {
            None
        } else {
            Some(t(
                "Kept: no subject found, but the focus is sharp.",
                None,
                None,
            ))
        };
    };
    let mut note = kept_words(frame, main, dets, burst_size);
    if obstructed(frame) {
        note = format!(
            "{note} {}",
            t(
                "Something in front crosses it: three stars at most.",
                None,
                None
            )
        );
    }
    // A pan is sharp along part of the car at most: say which end, whatever
    // the verdict was.
    let end = main
        .sharp_end
        .as_deref()
        .filter(|end| main.panning.unwrap_or(0) != 0 && matches!(*end, "left" | "right"));
    Some(match end {
        Some(end) => format!(
            "{note} {}",
            t(
                "Sharp only at its {end} end.",
                Some(&[("end", end_word(end))]),
                None,
            )
        ),
        None => note,
    })
}

/// Why a kept frame was kept, in one sentence, from its main subject.
fn kept_words(frame: &Frame, main: &Detection, dets: &[Detection], burst_size: usize) -> String {
    let named = read_subject_name(main);
    let name = named.clone().unwrap_or_else(|| subject_name(main));
    let panned = dets
        .iter()
        .any(|detection| detection.panning.unwrap_or(0) != 0);
    let verdict = main.rating_verdict.as_deref().unwrap_or("");
    let pick = main.burst_pick.unwrap_or(0) != 0 || frame.burst_pick.unwrap_or(0) != 0;
    let stars = subject_stars(main);
    let under_keeper = verdict != "good" && (stars > 0 && stars < 3 || verdict == "poor");
    // The pick of a burst is only "sharp" when its subject was judged good:
    // a fair pick is the best of what was there, and says so below.
    if pick && !under_keeper && (verdict == "good" || verdict.is_empty()) {
        return if burst_size > 1 {
            match named {
                Some(named) => t(
                    "Sharp photo: {name}, best of its burst.",
                    Some(&[("name", named)]),
                    None,
                ),
                None => t("Sharp photo, best of its burst.", None, None),
            }
        } else {
            match named {
                Some(named) => t("Sharp photo: {name}.", Some(&[("name", named)]), None),
                None => t("Sharp photo.", None, None),
            }
        };
    }
    if verdict == "good" {
        return match named {
            Some(named) => t("Sharp photo: {name}.", Some(&[("name", named)]), None),
            None => t("Sharp photo.", None, None),
        };
    }
    if under_keeper {
        // Kept only because the reject line sits below it: say how soft it
        // is rather than call it sharp.
        let count = stars.max(1);
        let stars = tn(
            "{n} star",
            "{n} stars",
            count as f64,
            Some(&[("n", count.to_string())]),
            None,
        );
        let vars = [("name", name), ("stars", stars)];
        let blurred = verdict == "poor" || count == 1;
        return if panned {
            t(
                "Kept: {name} is blurred against a panning background ({stars}), but not under your reject line.",
                Some(&vars),
                None,
            )
        } else if blurred {
            t(
                "Kept: {name} is blurred ({stars}), but not under your reject line.",
                Some(&vars),
                None,
            )
        } else {
            t(
                "Kept: {name} is a little soft ({stars}), but not under your reject line.",
                Some(&vars),
                None,
            )
        };
    }
    if panned {
        return t(
            "Kept: a panned shot of {name}, sharp enough.",
            Some(&[("name", name)]),
            None,
        );
    }
    t(
        "Kept: {name} is sharp enough.",
        Some(&[("name", name)]),
        None,
    )
}

/// The stars a subject earned: its own count, else what its rating reads as.
/// 0 when neither was measured.
fn subject_stars(detection: &Detection) -> i64 {
    detection
        .stars
        .filter(|stars| *stars > 0)
        .unwrap_or_else(|| stars_for(detection.rating))
}

const GROUP_AGREEMENT_LOW: f64 = 0.5;

/// A vehicle detection with neither number nor plate read, or a shaky group
/// match: worth a second look.
pub fn needs_look(facts: Option<&ReviewFrameFacts>) -> bool {
    facts.is_some_and(|facts| {
        facts.dets.iter().any(|detection| {
            if !region_is(detection, "vehicle") || bystander(detection) {
                return false;
            }
            let unread = blank(detection.number.as_deref()) && blank(detection.plate.as_deref());
            let shaky = detection
                .group_agreement
                .is_some_and(|agreement| agreement < GROUP_AGREEMENT_LOW);
            unread || shaky
        })
    })
}

const NOT_SUBJECT: [&str; 4] = ["person", "face", "eye", "plate"];

/// The side a pan is sharp on, in the reader's language.
pub fn end_word(end: &str) -> String {
    if end == "left" {
        t("left", None, None)
    } else {
        t("right", None, None)
    }
}

fn sharp_end_of(frame: &Frame, dets: &[Detection]) -> Option<String> {
    let main = main_detection(dets)?;
    if main.panning.unwrap_or(0) == 0 || frame_excluded(frame, dets) {
        return None;
    }
    match main.sharp_end.as_deref() {
        Some(end @ ("left" | "right")) => Some(end.to_string()),
        _ => None,
    }
}

/// One frame's derived facts, from its detections and the size of its burst.
/// Used with `build_facts` by hosts that keep an album's fact map current
/// after a local mark without rebuilding every frame.
pub fn facts_for_frame(frame: &Frame, dets: &[Detection], burst_size: usize) -> ReviewFrameFacts {
    facts_for(frame, dets, burst_size)
}

fn facts_for(frame: &Frame, dets: &[Detection], burst_size: usize) -> ReviewFrameFacts {
    let attrs: Vec<Attributes> = dets.iter().map(parse_attributes).collect();
    let pick = |key: &str| first_present(&attrs, key);
    let plates = unique(attrs.iter().filter_map(|a| attr_str(a, "plate")));
    let numbers = unique(attrs.iter().filter_map(|a| attr_str(a, "race_number")));
    let vehicle = {
        let name = vehicle_name(pick("make").as_deref(), pick("model").as_deref());
        if name.is_empty() {
            None
        } else {
            Some(name)
        }
    };
    let colour = pick("colour");
    let team = pick("team");
    // The classifier's answer, beside the make the model read: `raw` is the
    // first non-empty attribute, as `factsFor` in `review.ts` reads it.
    let raw = |key: &str| {
        attrs.iter().find_map(|attrs| {
            attr_str(attrs, key)
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
        })
    };
    let classifier = raw("class_label")
        .filter(|_| makes_agree(pick("make").as_deref(), raw("class_make").as_deref()))
        .map(|label| ClassifierFacts {
            label,
            confidence: attrs
                .iter()
                .find_map(|attrs| attrs.get("class_conf").and_then(Value::as_f64)),
        });
    let makes = unique(attrs.iter().map(|attrs| {
        vehicle_name(
            attr_str(attrs, "make").as_deref(),
            attr_str(attrs, "model").as_deref(),
        )
    }));
    let teams = unique(attrs.iter().filter_map(|attrs| attr_str(attrs, "team")));
    let subjects = unique(
        dets.iter()
            .filter(|detection| {
                !NOT_SUBJECT.contains(
                    &detection
                        .cls
                        .clone()
                        .unwrap_or_default()
                        .to_lowercase()
                        .as_str(),
                )
            })
            .map(|detection| detection.cls.clone().unwrap_or_default().to_lowercase()),
    );
    let active: Vec<&Detection> = dets.iter().filter(|d| !bystander(d)).collect();
    let kept_by_focus = frame.rejected == 0
        && focus_sharp(frame)
        && !dets.is_empty()
        && dets
            .iter()
            .all(|detection| subject_excluded(frame, detection));
    let mut text_bits: Vec<String> = vec![frame.path.clone()];
    text_bits.extend(plates.iter().cloned());
    text_bits.extend(numbers.iter().cloned());
    if let Some(vehicle) = &vehicle {
        text_bits.push(vehicle.clone());
    }
    if let Some(colour) = &colour {
        text_bits.push(colour.clone());
    }
    if let Some(team) = &team {
        text_bits.push(team.clone());
    }
    for attrs in &attrs {
        text_bits.push(attr_str(attrs, "driver").unwrap_or_default());
    }
    for attrs in &attrs {
        text_bits.push(attr_str(attrs, "country").unwrap_or_default());
    }
    ReviewFrameFacts {
        dets: dets.to_vec(),
        plates: plates.clone(),
        numbers: numbers.clone(),
        makes,
        teams,
        subjects,
        moments: sure_tags(frame.moments.as_deref(), crate::moments::DEFAULT_THRESHOLD),
        plate: plates.first().cloned(),
        number: numbers.first().cloned(),
        vehicle,
        classifier,
        colour: colour.clone(),
        colour_css: pick("colour_hex").or(colour),
        team,
        panned: dets
            .iter()
            .any(|detection| detection.panning.unwrap_or(0) != 0),
        pick: dets
            .iter()
            .any(|detection| detection.burst_pick.unwrap_or(0) != 0)
            || frame.burst_pick.unwrap_or(0) != 0,
        reviewed: !active.is_empty() && active.iter().all(|detection| detection.reviewed != 0),
        cull: if frame_excluded(frame, dets) {
            Some("Rejected · not used to learn your taste".to_string())
        } else {
            None
        },
        cull_detail: cull_detail(frame, dets),
        sharp_end: sharp_end_of(frame, dets),
        keep_note: if kept_by_focus {
            Some(t(
                "Kept: no subject found, but the focus is sharp.",
                None,
                None,
            ))
        } else {
            None
        },
        why: why_note(frame, dets, burst_size),
        text: text_bits.join(" ").to_lowercase(),
    }
}

/// Every frame's facts, read once per review load.
pub fn build_facts(review: &Review) -> HashMap<i64, ReviewFrameFacts> {
    let mut by_frame: HashMap<i64, Vec<Detection>> = HashMap::new();
    for detection in &review.detections {
        by_frame
            .entry(detection.image_id)
            .or_default()
            .push(detection.clone());
    }
    // How many frames share each burst: "best of its burst" only when there is
    // a burst to be best of.
    let mut burst_sizes: HashMap<i64, usize> = HashMap::new();
    for frame in &review.frames {
        if let Some(key) = frame.burst_key {
            *burst_sizes.entry(key).or_insert(0) += 1;
        }
    }
    review
        .frames
        .iter()
        .map(|frame| {
            let dets = by_frame.get(&frame.id).cloned().unwrap_or_default();
            let size = frame
                .burst_key
                .map(|key| burst_sizes.get(&key).copied().unwrap_or(1))
                .unwrap_or(1);
            (frame.id, facts_for(frame, &dets, size))
        })
        .collect()
}

/// The seven facet lists.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Facets {
    pub number: Vec<FacetItem>,
    pub plate: Vec<FacetItem>,
    pub person: Vec<FacetItem>,
    pub make: Vec<FacetItem>,
    pub team: Vec<FacetItem>,
    pub subject: Vec<FacetItem>,
    pub moment: Vec<FacetItem>,
}

fn bump(map: &mut Vec<FacetItem>, value: String, who: Option<&str>) {
    if let Some(item) = map.iter_mut().find(|item| item.value == value) {
        item.count += 1;
        if item.who.is_empty() {
            if let Some(who) = who {
                item.who = who.to_string();
            }
        }
    } else {
        map.push(FacetItem {
            value,
            count: 1,
            who: who.unwrap_or_default().to_string(),
            thumb: None,
            unsure: false,
            note: None,
        });
    }
}

fn item_mut<'a>(map: &'a mut [FacetItem], value: &str) -> Option<&'a mut FacetItem> {
    map.iter_mut().find(|item| item.value == value)
}

/// A JS `Number()` for a facet value: `NaN` when the text is not a number.
fn js_number(value: &str) -> f64 {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return 0.0;
    }
    trimmed.parse::<f64>().unwrap_or(f64::NAN)
}

/// The facet lists for these frames, in the order the sidebar shows them.
pub fn build_facets(frames: &[Frame], facts: &HashMap<i64, ReviewFrameFacts>) -> Facets {
    let mut bucket = Facets::default();
    // Makes seen only on numbers the entry list does not have are unsure.
    let mut make_listed: HashMap<String, bool> = HashMap::new();
    let mut rows: Vec<Attributes> = Vec::new();
    for frame in frames {
        let Some(facts) = facts.get(&frame.id) else {
            continue;
        };
        let mut seen: HashSet<String> = HashSet::new();
        for number in facts.numbers.iter().filter_map(|number| number_key(number)) {
            if seen.insert(number.clone()) {
                bump(&mut bucket.number, number, facts.vehicle.as_deref());
            }
        }
        for plate in &facts.plates {
            bump(&mut bucket.plate, plate.clone(), facts.vehicle.as_deref());
        }
        for make in &facts.makes {
            bump(&mut bucket.make, make.clone(), None);
        }
        for team in &facts.teams {
            bump(&mut bucket.team, team.clone(), None);
        }
        for subject in &facts.subjects {
            bump(&mut bucket.subject, subject.clone(), None);
        }
        for moment in &facts.moments {
            bump(&mut bucket.moment, moment.clone(), None);
        }
        for detection in &facts.dets {
            if !region_is(detection, "vehicle")
                && detection.region_type.as_deref() != Some("person")
            {
                continue;
            }
            let attrs = parse_attributes(detection);
            let name = vehicle_name(
                attr_str(&attrs, "make").as_deref(),
                attr_str(&attrs, "model").as_deref(),
            );
            if !name.is_empty() {
                let listed = entry_state(&attrs) != Some("not_listed");
                make_listed
                    .entry(name)
                    .and_modify(|seen| *seen = *seen || listed)
                    .or_insert(listed);
            }
            rows.push(attrs);
        }
    }
    // One number can be read on several cars: the entry-list car comes first,
    // and the others are said to be outside the list rather than hidden.
    for (number, info) in number_cars(&rows) {
        let Some(item) = item_mut(&mut bucket.number, &number) else {
            continue;
        };
        let who = number_who(&info);
        if !who.is_empty() {
            item.who = who;
        }
        if info.unsure {
            item.unsure = true;
            item.note = Some(t("Not in the entry list", None, None));
        } else if info.listed.is_some() && !info.others.is_empty() {
            item.note = Some(t(
                "Also read as {cars}, not in the entry list",
                Some(&[("cars", info.others.join(", "))]),
                None,
            ));
        }
    }
    for (name, listed) in make_listed {
        if let Some(item) = item_mut(&mut bucket.make, &name) {
            if !listed {
                item.unsure = true;
                item.note = Some(t("Only on numbers not in the entry list", None, None));
            }
        }
    }
    bucket.number.sort_by(|a, b| {
        let diff = js_number(&a.value) - js_number(&b.value);
        if diff.is_nan() || diff == 0.0 {
            cmp_locale(&a.value, &b.value)
        } else if diff < 0.0 {
            Ordering::Less
        } else {
            Ordering::Greater
        }
    });
    bucket.plate.sort_by(|a, b| cmp_locale(&a.value, &b.value));
    bucket.person.sort_by(|a, b| {
        b.count.cmp(&a.count).then_with(|| {
            let diff = js_number(&a.value) - js_number(&b.value);
            if diff.is_nan() || diff == 0.0 {
                Ordering::Equal
            } else if diff < 0.0 {
                Ordering::Less
            } else {
                Ordering::Greater
            }
        })
    });
    for list in [
        &mut bucket.make,
        &mut bucket.team,
        &mut bucket.subject,
        &mut bucket.moment,
    ] {
        list.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| cmp_locale(&a.value, &b.value))
        });
    }
    bucket
}

fn facet_values<'a>(facts: Option<&'a ReviewFrameFacts>, kind: &str) -> Option<&'a [String]> {
    let facts = facts?;
    Some(match kind {
        "number" => &facts.numbers,
        "plate" => &facts.plates,
        "make" => &facts.makes,
        "team" => &facts.teams,
        "subject" => &facts.subjects,
        "moment" => &facts.moments,
        _ => return None,
    })
}

/// The colour a frame carries: rating-driven Lightroom label.
pub fn frame_label(frame: &Frame, keeper: bool, pick_label: Option<&str>) -> Option<String> {
    crate::side_filters::rating_label(frame, keeper, pick_label).map(str::to_string)
}

/// The colour a frame carries under a custom [`crate::side_filters::LabelPalette`].
pub fn frame_label_with_palette(
    frame: &Frame,
    keeper: bool,
    palette: crate::side_filters::LabelPalette<'_>,
) -> Option<String> {
    crate::side_filters::rating_label_with_palette(frame, keeper, false, palette)
        .map(str::to_string)
}

fn palette_for_pick(pick_label: Option<&str>) -> crate::side_filters::LabelPalette<'static> {
    crate::side_filters::LabelPalette {
        pick: crate::side_filters::normalize_label(pick_label).or(Some("blue")),
        ..crate::side_filters::LabelPalette::default()
    }
}

/// The resolved inputs every visible pass shares: the keeper set, the search
/// needle and, for the Top3 view, its rank map. Resolved once per pass so the
/// ordered model and the counting APIs apply exactly the same predicate.
struct VisibleSetup {
    keepers: HashSet<i64>,
    needle: String,
    top3: Option<HashMap<i64, i64>>,
    newest: Option<HashSet<i64>>,
}

fn visible_setup(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
) -> VisibleSetup {
    let keepers = match keepers {
        Some(keepers) => keepers.clone(),
        None => keeper_ids(frames, facts),
    };
    let top3 = if filters.view == View::Top3 {
        Some(burst_rank_map(frames, &keepers, facts))
    } else {
        None
    };
    let newest = if filters.view == View::Newest {
        Some(crate::stacks::newest_pick_ids(
            frames,
            facts,
            filters.newest_after_id,
        ))
    } else {
        None
    };
    VisibleSetup {
        keepers,
        needle: filters.search.trim().to_lowercase(),
        top3,
        newest,
    }
}

/// Whether one frame survives the toolbar. This is the whole predicate behind
/// [`visible_frames`] and the counting APIs below: the star floor that
/// `filter_frames` applied, then search, facet, colour label and view.
fn frame_passes(
    frame: &Frame,
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    setup: &VisibleSetup,
    palette: crate::side_filters::LabelPalette<'_>,
) -> bool {
    if frame_stars(frame) < filters.min_stars {
        return false;
    }
    let facts = facts.get(&frame.id);
    if !setup.needle.is_empty() && !facts.is_some_and(|facts| facts.text.contains(&setup.needle)) {
        return false;
    }
    if let Some(facet) = &filters.facet {
        let wanted =
            facet_values(facts, &facet.kind).is_some_and(|values| values.contains(&facet.value));
        if !wanted {
            return false;
        }
    }
    if let Some(label) = &filters.label {
        let culled = facts.is_some_and(|facts| facts.cull.is_some());
        if crate::side_filters::rating_label_with_palette(
            frame,
            setup.keepers.contains(&frame.id),
            culled,
            palette,
        ) != Some(label.as_str())
        {
            return false;
        }
    }
    match filters.view {
        View::Rejected => is_rejected(frame, facts),
        // Keepers includes the engine's suggestions; the two views must not
        // both count a frame.
        View::Undecided => {
            !setup.keepers.contains(&frame.id) && decision_of(frame, facts) == "undecided"
        }
        View::Keepers => setup.keepers.contains(&frame.id),
        View::Newest => setup
            .newest
            .as_ref()
            .is_some_and(|picks| picks.contains(&frame.id)),
        View::Top3 => setup
            .top3
            .as_ref()
            .is_some_and(|ranks| ranks.contains_key(&frame.id)),
        View::NeedsLook => facts.is_none_or(|facts| facts.cull.is_none()) && needs_look(facts),
        View::All => true,
    }
}

/// Frames that survive the toolbar under a custom [`crate::side_filters::LabelPalette`],
/// in display order.
pub fn visible_frames_with_palette(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    palette: crate::side_filters::LabelPalette<'_>,
) -> Vec<Frame> {
    let setup = visible_setup(frames, facts, filters, keepers);
    let shown: Vec<Frame> = frames
        .iter()
        .filter(|frame| frame_passes(frame, facts, filters, &setup, palette))
        .cloned()
        .collect();
    let mut shown = sort_frames(shown, filters.sort, &setup.keepers);
    if filters.view == View::Newest {
        // Keepers first, like the keeper view under the Pick order: a burst
        // whose own keeper made the newest session leads a burst represented
        // only by its best new frame. Stable, so the chosen order stands
        // within each half.
        shown.sort_by_key(|frame| !setup.keepers.contains(&frame.id));
    }
    if filters.sort == Sort::Car {
        let cars = cars_of_bursts(frames, facts);
        shown.sort_by_cached_key(|frame| {
            let car = cars.get(&group_key_of(frame, false));
            (car.is_none(), car)
        });
    }
    shown
}

/// Frames that survive the toolbar, in display order. This is the one filtered
/// model: stacks, the filmstrip, counts and keyboard steps all come from it.
pub fn visible_frames(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    pick_label: Option<&str>,
) -> Vec<Frame> {
    visible_frames_with_palette(
        frames,
        facts,
        filters,
        keepers,
        palette_for_pick(pick_label),
    )
}

/// The frames that survive the toolbar under a custom
/// [`crate::side_filters::LabelPalette`], in album order and by reference.
pub fn visible_refs_with_palette<'a>(
    frames: &'a [Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    palette: crate::side_filters::LabelPalette<'_>,
) -> Vec<&'a Frame> {
    let setup = visible_setup(frames, facts, filters, keepers);
    frames
        .iter()
        .filter(|frame| frame_passes(frame, facts, filters, &setup, palette))
        .collect()
}

/// The frames that survive the toolbar, in album order and by reference: the
/// same predicate as [`visible_frames`], with no clones and no sort. For
/// callers that only read fields (the Show counts), never for display order.
pub fn visible_refs<'a>(
    frames: &'a [Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    pick_label: Option<&str>,
) -> Vec<&'a Frame> {
    visible_refs_with_palette(
        frames,
        facts,
        filters,
        keepers,
        palette_for_pick(pick_label),
    )
}

/// How many frames survive the toolbar under a custom
/// [`crate::side_filters::LabelPalette`].
pub fn visible_count_with_palette(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    palette: crate::side_filters::LabelPalette<'_>,
) -> usize {
    let setup = visible_setup(frames, facts, filters, keepers);
    frames
        .iter()
        .filter(|frame| frame_passes(frame, facts, filters, &setup, palette))
        .count()
}

/// How many frames survive the toolbar: [`visible_frames`] without the clones
/// or the sort, for lengths a sidebar chip only displays.
pub fn visible_count(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    pick_label: Option<&str>,
) -> usize {
    visible_count_with_palette(
        frames,
        facts,
        filters,
        keepers,
        palette_for_pick(pick_label),
    )
}

/// How many surviving frames carry each of `labels` under `palette`, in one pass.
pub fn visible_counts_by_label_with_palette(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    palette: crate::side_filters::LabelPalette<'_>,
    labels: &[&str],
) -> Vec<usize> {
    let setup = visible_setup(frames, facts, filters, keepers);
    let mut counts = vec![0usize; labels.len()];
    for frame in frames
        .iter()
        .filter(|frame| frame_passes(frame, facts, filters, &setup, palette))
    {
        let culled = facts
            .get(&frame.id)
            .is_some_and(|facts| facts.cull.is_some());
        let label = crate::side_filters::rating_label_with_palette(
            frame,
            setup.keepers.contains(&frame.id),
            culled,
            palette,
        );
        if let Some(at) =
            label.and_then(|label| labels.iter().position(|candidate| *candidate == label))
        {
            counts[at] += 1;
        }
    }
    counts
}

/// How many surviving frames carry each of `labels`, in one pass. The caller
/// passes the candidate filters (label unset) it counted before per label, so
/// the shared predicate runs once, not once per label. A label outside
/// `labels` counts nowhere, exactly as a per-label filter would not see it.
pub fn visible_counts_by_label(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
    filters: &Filters,
    keepers: Option<&HashSet<i64>>,
    pick_label: Option<&str>,
    labels: &[&str],
) -> Vec<usize> {
    visible_counts_by_label_with_palette(
        frames,
        facts,
        filters,
        keepers,
        palette_for_pick(pick_label),
        labels,
    )
}

fn uncertainty(frame: &Frame) -> i64 {
    if frame.manual_stars.is_some() {
        10
    } else {
        (frame_stars(frame) - 3).abs()
    }
}

/// `a.path` vs `b.path` by filename, then id.
pub fn by_name(a: &Frame, b: &Frame) -> Ordering {
    cmp_natural(filename(&a.path), filename(&b.path)).then_with(|| a.id.cmp(&b.id))
}

#[cfg(test)]
thread_local! {
    /// How often the sorted path ran on this test thread: the counting APIs
    /// must leave it at zero (see the counting regression tests below).
    static SORT_CALLS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn sort_frames(frames: Vec<Frame>, sort: Sort, keepers: &HashSet<i64>) -> Vec<Frame> {
    #[cfg(test)]
    SORT_CALLS.with(|calls| calls.set(calls.get() + 1));
    let mut list = frames;
    match sort {
        Sort::Review => list.sort_by_key(uncertainty),
        Sort::Best => list.sort_by(|a, b| {
            frame_stars(b)
                .cmp(&frame_stars(a))
                .then_with(|| by_name(a, b))
        }),
        Sort::Worst => list.sort_by(|a, b| {
            frame_stars(a)
                .cmp(&frame_stars(b))
                .then_with(|| by_name(a, b))
        }),
        Sort::Pick => list.sort_by(|a, b| {
            (keepers.contains(&b.id) as i64)
                .cmp(&(keepers.contains(&a.id) as i64))
                .then_with(|| frame_stars(b).cmp(&frame_stars(a)))
                .then_with(|| by_name(a, b))
        }),
        Sort::Taste => list = taste_order(&list),
        Sort::Frame | Sort::Car => list.sort_by(by_name),
    }
    list
}

/// A natural, case-insensitive comparison: digits compare as numbers, so
/// `IMG_9` sorts before `IMG_10`. `localeCompare(..., {numeric: true})`.
pub fn cmp_natural(a: &str, b: &str) -> Ordering {
    let (raw_a, raw_b) = (a, b);
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    loop {
        match (a.get(i), b.get(j)) {
            (None, None) => return raw_a.cmp(raw_b),
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ca), Some(cb)) => {
                if ca.is_ascii_digit() && cb.is_ascii_digit() {
                    let start_a = i;
                    while a.get(i).is_some_and(|c| c.is_ascii_digit()) {
                        i += 1;
                    }
                    let start_b = j;
                    while b.get(j).is_some_and(|c| c.is_ascii_digit()) {
                        j += 1;
                    }
                    let run_a: String = a[start_a..i].iter().collect();
                    let run_b: String = b[start_b..j].iter().collect();
                    let trimmed_a = run_a.trim_start_matches('0');
                    let trimmed_b = run_b.trim_start_matches('0');
                    let order = trimmed_a
                        .len()
                        .cmp(&trimmed_b.len())
                        .then_with(|| trimmed_a.cmp(trimmed_b))
                        .then_with(|| run_a.len().cmp(&run_b.len()));
                    if order != Ordering::Equal {
                        return order;
                    }
                } else {
                    let lower_a = ca.to_lowercase().next().unwrap_or(*ca);
                    let lower_b = cb.to_lowercase().next().unwrap_or(*cb);
                    let order = lower_a.cmp(&lower_b);
                    if order != Ordering::Equal {
                        return order;
                    }
                    i += 1;
                    j += 1;
                }
            }
        }
    }
}

/// An English-locale string comparison: case-insensitive first, then the raw
/// bytes, so the order is stable.
pub fn cmp_locale(a: &str, b: &str) -> Ordering {
    a.to_lowercase()
        .cmp(&b.to_lowercase())
        .then_with(|| a.cmp(b))
}

/// Pixels of the full frame, or already fractions; both come out as 0..1.
fn to_fraction(box_: [f64; 4], width: Option<i64>, height: Option<i64>) -> Option<[f64; 4]> {
    let [x1, y1, x2, y2] = box_;
    let fractional = x2 <= 1.0001 && y2 <= 1.0001;
    let (w, h) = if fractional {
        (1.0, 1.0)
    } else {
        (width? as f64, height? as f64)
    };
    if w == 0.0 || h == 0.0 {
        return None;
    }
    let clamp = |value: f64| value.clamp(0.0, 1.0);
    Some([clamp(x1 / w), clamp(y1 / h), clamp(x2 / w), clamp(y2 / h)])
}

/// Detection boxes are pixels of the full frame, or already fractions; both
/// come out as 0..1.
pub fn box_of(detection: &Detection, frame: &Frame) -> Option<[f64; 4]> {
    to_fraction(
        [detection.x1?, detection.y1?, detection.x2?, detection.y2?],
        frame.width,
        frame.height,
    )
}

/// What a viewer box label says: the plate when one was read, else the class
/// with the race number, else just the class. The review loupe draws one label
/// per detection; the inspector's list keeps its own longer words.
pub fn detection_label(detection: &Detection) -> String {
    let text = |value: Option<&str>| {
        value
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_owned)
    };
    if let Some(plate) = text(detection.plate.as_deref()) {
        return format!("plate {plate}");
    }
    let cls = text(detection.cls.as_deref()).unwrap_or_else(|| "subject".to_string());
    match text(detection.number.as_deref()) {
        Some(number) => format!("{cls} {number}"),
        None => cls,
    }
}

/// The plate box a vehicle detection's `attributes` carries (full-frame
/// pixels), or `None` when none was found.
pub fn plate_box_of(detection: &Detection, frame: &Frame) -> Option<[f64; 4]> {
    let attrs =
        serde_json::from_str::<Value>(detection.attributes.as_deref().unwrap_or("{}")).ok()?;
    let box_ = attrs.get("plate_bbox")?.as_array()?;
    if box_.len() != 4 {
        return None;
    }
    let mut values = [0.0; 4];
    for (at, value) in values.iter_mut().enumerate() {
        *value = box_[at].as_f64()?;
    }
    to_fraction(values, frame.width, frame.height)
}

/// The car a burst is of, as far as it can be told from the others: its race
/// number, else its number plate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Car {
    pub name: String,
    pub plate: bool,
}

/// Race numbers first, in counting order, then the plates.
impl Ord for Car {
    fn cmp(&self, other: &Car) -> Ordering {
        self.plate
            .cmp(&other.plate)
            .then_with(|| cmp_natural(&self.name, &other.name))
    }
}

impl PartialOrd for Car {
    fn partial_cmp(&self, other: &Car) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The car of each burst that has one, by [`group_key_of`]: the one read on the
/// most of its frames, as a number seldom shows on all of them and the car
/// behind may show its own.
pub fn cars_of_bursts(
    frames: &[Frame],
    facts: &HashMap<i64, ReviewFrameFacts>,
) -> HashMap<String, Car> {
    let mut reads: HashMap<String, Vec<(Car, usize)>> = HashMap::new();
    for frame in frames {
        let Some(fact) = facts.get(&frame.id) else {
            continue;
        };
        let numbers = fact
            .numbers
            .iter()
            .filter_map(|number| number_key(number))
            .map(|name| Car { name, plate: false });
        let plates = fact.plates.iter().map(|plate| Car {
            name: plate.clone(),
            plate: true,
        });
        for car in numbers.chain(plates) {
            let seen = reads.entry(group_key_of(frame, false)).or_default();
            match seen.iter_mut().find(|(other, _)| *other == car) {
                Some((_, count)) => *count += 1,
                None => seen.push((car, 1)),
            }
        }
    }
    reads
        .into_iter()
        .filter_map(|(burst, seen)| {
            let most = seen.into_iter().min_by(|(a, times_a), (b, times_b)| {
                a.plate
                    .cmp(&b.plate)
                    .then_with(|| times_b.cmp(times_a))
                    .then_with(|| a.cmp(b))
            });
            Some((burst, most?.0))
        })
        .collect()
}

/// Candidate ranks for every burst in `frames`, keyed by frame id.
pub fn burst_rank_map(
    frames: &[Frame],
    keepers: &HashSet<i64>,
    facts: &HashMap<i64, ReviewFrameFacts>,
) -> HashMap<i64, i64> {
    let mut ranks = HashMap::new();
    for (_, group) in crate::stacks::group_by(frames, |frame| crate::stacks::unit_of(frame, false))
    {
        let ranked = burst_top_ranks(
            &group,
            |frame| keepers.contains(&frame.id),
            |frame| frame.rejected == 0 && is_rejected(frame, facts.get(&frame.id)),
            3,
        );
        for (id, rank) in ranked {
            ranks.insert(id, rank);
        }
    }
    ranks
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: i64) -> Frame {
        Frame {
            id,
            path: format!("C:\\Photos\\{id}.CR3"),
            rating: None,
            manual_stars: None,
            rejected: 0,
            ..Frame::default()
        }
    }

    fn ranks_sorted(ranks: Vec<(i64, i64)>) -> Vec<(i64, i64)> {
        let mut ranks = ranks;
        ranks.sort_by_key(|(_, rank)| *rank);
        ranks
    }

    fn detection(cls: Option<&str>, number: Option<&str>, plate: Option<&str>) -> Detection {
        Detection {
            cls: cls.map(str::to_owned),
            number: number.map(str::to_owned),
            plate: plate.map(str::to_owned),
            ..Detection::default()
        }
    }

    /// The wall works out what became of a photo from its facts; a write, the
    /// statistics and Lightroom's package go by the engine's rule. They say the
    /// same of every photo, whatever mix of marks and measures it carries, and
    /// give it the same colour.
    #[test]
    fn the_wall_and_the_files_judge_every_photo_alike() {
        use conrod_engine::verdict::{verdicts, Verdict};
        let subject = |culled: bool, bystander, rejected, stars, pick| Detection {
            cull_reason: culled.then(|| "blurred".into()),
            bystander: Some(bystander),
            rejected,
            stars,
            burst_pick: Some(pick),
            ..Detection::default()
        };
        let subjects = [
            vec![],
            vec![subject(false, 0, 0, None, 0)],
            vec![subject(false, 0, 0, None, 1)],
            vec![subject(true, 0, 0, None, 1)],
            vec![subject(true, 0, 0, Some(4), 1)],
            vec![subject(false, 1, 0, None, 0)],
            vec![subject(false, 0, 1, None, 0)],
            vec![subject(true, 0, 0, None, 0), subject(false, 1, 0, None, 0)],
            vec![subject(true, 0, 0, None, 0), subject(false, 0, 0, None, 0)],
        ];
        let flaws = [
            None,
            Some("blurred"),
            Some("overexposed"),
            Some("obstructed"),
        ];
        let kinds = 2usize.pow(6) * flaws.len() * subjects.len();
        let mut review = Review::default();
        for at in 0..kinds {
            // A stride that shares no factor with the count visits every kind
            // and mixes them, so a burst holds photos that differ.
            let mut rest = at * 1009 % kinds;
            let mut choose = |of: usize| {
                let one = rest % of;
                rest /= of;
                one
            };
            let id = at as i64 + 1;
            review.frames.push(Frame {
                rejected: i64::from(choose(2) == 1),
                picked: i64::from(choose(2) == 1),
                manual_stars: (choose(2) == 1).then_some(2),
                burst_pick: Some(choose(2) as i64),
                set_id: (choose(2) == 1).then_some(1),
                af_sharpness: (choose(2) == 1).then_some(0.9),
                flaw: flaws[choose(flaws.len())].map(str::to_owned),
                burst_key: (at % 7 != 0).then_some(at as i64 / 5),
                rating: Some([0.5, 0.75, 0.9][at % 3]),
                ..frame(id)
            });
            for detection in &subjects[choose(subjects.len())] {
                review.detections.push(Detection {
                    image_id: id,
                    ..detection.clone()
                });
            }
        }
        let facts = build_facts(&review);
        let keepers = keeper_ids(&review.frames, &facts);
        let mut by_frame: HashMap<i64, Vec<Detection>> = HashMap::new();
        for detection in &review.detections {
            by_frame
                .entry(detection.image_id)
                .or_default()
                .push(detection.clone());
        }
        let settings = conrod_core::settings::Settings::default();
        let palette = crate::side_filters::LabelPalette::from_options(
            Some(&settings.pick_label),
            Some(&settings.high_star_label),
            Some(&settings.mid_star_label),
            Some(&settings.low_star_label),
        );
        let mut seen = [0; 3];
        for (frame, verdict) in review
            .frames
            .iter()
            .zip(verdicts(&review.frames, &by_frame))
        {
            let facts = facts.get(&frame.id);
            let keeper = keepers.contains(&frame.id);
            let wall = if is_rejected(frame, facts) {
                Verdict::Rejected
            } else if keeper {
                Verdict::Keeper
            } else {
                Verdict::Undecided
            };
            assert_eq!(wall, verdict, "{frame:?} {:?}", by_frame.get(&frame.id));
            seen[verdict as usize] += 1;
            let culled = facts.is_some_and(|facts| facts.cull.is_some());
            let stars = Some(frame_stars(frame));
            assert_eq!(
                crate::side_filters::rating_label_with_palette(frame, keeper, culled, palette),
                conrod_engine::metadata::label_for(verdict, stars, &settings)
                    .map(str::to_ascii_lowercase)
                    .as_deref(),
                "{frame:?}"
            );
        }
        assert!(seen.iter().all(|count| *count > 100), "{seen:?}");
    }

    #[test]
    fn a_viewer_box_label_prefers_the_plate_then_the_class_with_its_number() {
        assert_eq!(
            detection_label(&detection(Some("car"), Some("1234"), None)),
            "car 1234"
        );
        assert_eq!(
            detection_label(&detection(Some("car"), Some("1234"), Some("AB-12-CD"))),
            "plate AB-12-CD",
            "a plate outranks the number: it is what the overlay is read for"
        );
        assert_eq!(
            detection_label(&detection(Some("horse"), None, None)),
            "horse"
        );
        assert_eq!(
            detection_label(&detection(None, None, None)),
            "subject",
            "an unclassified detection still reads as something"
        );
        assert_eq!(
            detection_label(&detection(Some("car"), Some("  "), Some(" "))),
            "car",
            "blank reads are treated as absent"
        );
    }

    #[test]
    fn top_3_ranks_follow_manual_stars_rejects_rating_and_the_engine_pick_wins_rank_1() {
        let group = vec![
            Frame {
                rating: Some(0.9),
                ..frame(1)
            },
            Frame {
                rating: Some(0.95),
                rejected: 1,
                ..frame(2)
            },
            Frame {
                rating: Some(0.7),
                ..frame(3)
            },
            Frame {
                rating: Some(0.8),
                ..frame(4)
            },
            Frame {
                manual_stars: Some(2),
                rating: Some(0.1),
                ..frame(5)
            },
        ];
        let ranks = burst_top_ranks(&group, |f| f.id == 3, |_| false, 3);
        assert_eq!(ranks_sorted(ranks), vec![(3, 1), (5, 2), (1, 3)]);
    }

    #[test]
    fn without_an_engine_pick_the_ordering_alone_decides_and_ties_prefer_the_pick() {
        let group = vec![
            Frame {
                rating: Some(0.8),
                ..frame(1)
            },
            Frame {
                rating: Some(0.8),
                ..frame(2)
            },
            Frame {
                rating: Some(0.8),
                ..frame(3)
            },
            Frame {
                rating: Some(0.5),
                ..frame(4)
            },
        ];
        let ranks = burst_top_ranks(&group, |f| f.id == 3, |_| false, 3);
        assert_eq!(ranks_sorted(ranks), vec![(3, 1), (1, 2), (2, 3)]);
    }

    #[test]
    fn small_bursts_get_fewer_ranks_and_nothing_is_ranked_beyond_three() {
        assert_eq!(
            burst_top_ranks(&[frame(1)], |_| false, |_| false, 3).len(),
            1
        );
        let group = vec![
            frame(1),
            Frame {
                manual_stars: Some(5),
                ..frame(2)
            },
            frame(3),
            frame(4),
        ];
        let ranks: Vec<i64> = burst_top_ranks(&group, |_| false, |_| false, 3)
            .into_iter()
            .map(|(id, _)| id)
            .collect();
        assert!(!ranks.contains(&4));
    }

    #[test]
    fn rejected_frames_are_not_candidates_unless_rated_by_hand_and_missing_ratings_sort_last() {
        let group = vec![
            Frame {
                rating: Some(f64::NAN),
                ..frame(1)
            },
            Frame {
                rating: Some(0.9),
                rejected: 1,
                ..frame(2)
            },
            Frame {
                rating: Some(0.4),
                ..frame(3)
            },
            frame(4),
            Frame {
                rating: Some(0.1),
                rejected: 1,
                manual_stars: Some(3),
                ..frame(5)
            },
        ];
        let ranks = burst_top_ranks(&group, |_| false, |_| false, 3);
        assert_eq!(ranks_sorted(ranks), vec![(5, 1), (3, 2), (1, 3)]);
        assert_eq!(
            burst_top_ranks(
                &[Frame {
                    rejected: 1,
                    ..frame(1)
                }],
                |_| true,
                |_| false,
                3
            )
            .len(),
            0
        );
    }

    #[test]
    fn why_note_names_the_main_car_and_why_it_was_kept() {
        let rejected = Frame {
            id: 1,
            rejected: 1,
            ..Frame::default()
        };
        assert_eq!(
            why_note(&rejected, &[], 1).as_deref(),
            Some("You rejected this photo.")
        );

        let kept = Frame {
            id: 2,
            burst_pick: Some(1),
            af_sharpness: Some(0.8),
            ..Frame::default()
        };
        let detection = Detection {
            id: 1,
            image_id: 2,
            region_type: Some("vehicle".into()),
            number: Some("32".into()),
            burst_pick: Some(1),
            rating: Some(0.8),
            rating_verdict: Some("good".into()),
            ..Detection::default()
        };
        assert_eq!(
            why_note(&kept, std::slice::from_ref(&detection), 2).as_deref(),
            Some("Sharp photo: the #32 car, best of its burst.")
        );
        assert_eq!(
            why_note(&kept, &[detection], 1).as_deref(),
            Some("Sharp photo: the #32 car.")
        );
    }

    fn kept_note(stars: i64, verdict: &str, panning: i64, pick: i64) -> Option<String> {
        let frame = Frame {
            id: 2,
            ..Frame::default()
        };
        let detection = Detection {
            id: 1,
            image_id: 2,
            region_type: Some("vehicle".into()),
            stars: Some(stars),
            rating_verdict: Some(verdict.into()),
            panning: Some(panning),
            burst_pick: Some(pick),
            ..Detection::default()
        };
        why_note(&frame, &[detection], 1)
    }

    #[test]
    fn a_kept_two_star_subject_is_called_soft_not_sharp() {
        assert_eq!(
            kept_note(2, "fair", 0, 0).as_deref(),
            Some("Kept: the car is a little soft (2 stars), but not under your reject line.")
        );
        assert_eq!(
            kept_note(1, "poor", 0, 0).as_deref(),
            Some("Kept: the car is blurred (1 star), but not under your reject line.")
        );
    }

    #[test]
    fn a_kept_three_star_subject_is_sharp_enough_and_a_good_one_is_a_sharp_photo() {
        assert_eq!(
            kept_note(3, "fair", 0, 0).as_deref(),
            Some("Kept: the car is sharp enough.")
        );
        assert_eq!(kept_note(4, "good", 0, 0).as_deref(), Some("Sharp photo."));
    }

    #[test]
    fn a_panned_keeper_says_its_stars_when_they_are_under_three() {
        assert_eq!(
            kept_note(2, "fair", 1, 0).as_deref(),
            Some("Kept: the car is blurred against a panning background (2 stars), but not under your reject line.")
        );
        assert_eq!(
            kept_note(3, "fair", 1, 0).as_deref(),
            Some("Kept: a panned shot of the car, sharp enough.")
        );
    }

    #[test]
    fn a_panned_subject_says_which_end_is_sharp_whatever_its_verdict() {
        let note = |stars: i64, verdict: &str, pick: i64| {
            let detection = Detection {
                id: 1,
                image_id: 2,
                region_type: Some("vehicle".into()),
                stars: Some(stars),
                rating_verdict: Some(verdict.into()),
                panning: Some(1),
                sharp_end: Some("left".into()),
                burst_pick: Some(pick),
                ..Detection::default()
            };
            let frame = Frame {
                id: 2,
                ..Frame::default()
            };
            why_note(&frame, &[detection], 1)
        };
        assert_eq!(
            note(3, "fair", 1).as_deref(),
            Some("Kept: a panned shot of the car, sharp enough. Sharp only at its left end.")
        );
        assert_eq!(
            note(4, "good", 1).as_deref(),
            Some("Sharp photo. Sharp only at its left end.")
        );
        assert_eq!(
            note(2, "fair", 0).as_deref(),
            Some("Kept: the car is blurred against a panning background (2 stars), but not under your reject line. Sharp only at its left end.")
        );
    }

    #[test]
    fn a_fair_burst_pick_is_sharp_enough_not_a_sharp_photo() {
        assert_eq!(
            kept_note(3, "fair", 0, 1).as_deref(),
            Some("Kept: the car is sharp enough.")
        );
    }

    #[test]
    fn a_burst_pick_under_three_stars_is_not_called_a_sharp_photo() {
        assert_eq!(
            kept_note(2, "fair", 0, 1).as_deref(),
            Some("Kept: the car is a little soft (2 stars), but not under your reject line.")
        );
        assert_eq!(kept_note(4, "good", 0, 1).as_deref(), Some("Sharp photo."));
    }

    #[test]
    fn facts_and_facets_read_numbers_plates_and_makes_from_one_detection() {
        let review = Review {
            frames: vec![Frame {
                id: 1,
                burst_key: Some(7),
                path: "D:\\photos\\a.CR3".into(),
                ..Frame::default()
            }],
            detections: vec![Detection {
                id: 1,
                image_id: 1,
                region_type: Some("vehicle".into()),
                number: Some("32".into()),
                plate: Some("ABC123".into()),
                attributes: Some("{\"make\":\"Porsche\",\"model\":\"911\"}".into()),
                ..Detection::default()
            }],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let facts = build_facts(&review);
        let frame = &facts[&1];
        assert_eq!(frame.number.as_deref(), Some("32"));
        assert_eq!(frame.plate.as_deref(), Some("ABC123"));
        assert_eq!(frame.vehicle.as_deref(), Some("Porsche 911"));

        let facets = build_facets(&review.frames, &facts);
        assert_eq!(facets.number.len(), 1);
        assert_eq!(facets.number[0].value, "32");
        assert_eq!(facets.number[0].who, "Porsche 911");
        assert_eq!(facets.plate[0].value, "ABC123");
        assert_eq!(facets.make[0].value, "Porsche 911");
    }

    /// `review.ts` `factsFor`: the classifier line is kept only when its make
    /// agrees with the make already read, and carries the confidence it gave.
    #[test]
    fn facts_keep_the_classifier_only_when_its_make_agrees() {
        let frame = |attributes: &str| Review {
            frames: vec![Frame {
                id: 1,
                path: "D:\\photos\\a.CR3".into(),
                ..Frame::default()
            }],
            detections: vec![Detection {
                id: 1,
                image_id: 1,
                region_type: Some("vehicle".into()),
                attributes: Some(attributes.into()),
                ..Detection::default()
            }],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let facts = build_facts(&frame(
            "{\"make\":\"Ford\",\"class_label\":\"Ford Falcon FG\",\"class_make\":\"Ford\",\"class_conf\":0.91}",
        ));
        let classifier = facts[&1].classifier.clone().expect("the classifier line");
        assert_eq!(classifier.label, "Ford Falcon FG");
        assert_eq!(classifier.confidence, Some(0.91));

        // A class that names another marque is not evidence for this car.
        let facts = build_facts(&frame(
            "{\"make\":\"Ford\",\"class_label\":\"Holden Commodore\",\"class_make\":\"Holden\",\"class_conf\":0.8}",
        ));
        assert_eq!(facts[&1].classifier, None);

        // No label, nothing to show.
        let facts = build_facts(&frame("{\"class_conf\":0.8}"));
        assert_eq!(facts[&1].classifier, None);
    }

    #[test]
    fn visible_frames_keeps_only_the_chosen_view() {
        let frames = vec![
            Frame {
                id: 1,
                rejected: 1,
                ..Frame::default()
            },
            Frame {
                id: 2,
                ..Frame::default()
            },
        ];
        let facts: HashMap<i64, ReviewFrameFacts> = HashMap::new();
        let ids = |view: View| {
            visible_frames(
                &frames,
                &facts,
                &Filters {
                    view,
                    ..Filters::default()
                },
                None,
                None,
            )
            .iter()
            .map(|frame| frame.id)
            .collect::<Vec<_>>()
        };
        assert_eq!(ids(View::Rejected), vec![1]);
        assert_eq!(ids(View::All), vec![1, 2]);
        assert_eq!(ids(View::Undecided), vec![2]);
    }

    #[test]
    fn the_newest_view_shows_each_new_burst_s_best_keeper_first_and_counts_agree() {
        let frame = |id: i64, burst: i64, rating: f64| Frame {
            id,
            path: format!("C:\\Photos\\IMG_{id:04}.CR3"),
            burst_key: Some(burst),
            rating: Some(rating),
            ..Frame::default()
        };
        let frames = vec![
            frame(1, 10, 0.9),
            frame(2, 10, 0.6),
            frame(3, 10, 0.95),
            frame(4, 20, 0.8),
            frame(5, 20, 0.99),
            Frame {
                rejected: 1,
                ..frame(6, 30, 0.5)
            },
            frame(7, 40, 0.7),
        ];
        // Burst 10's engine pick is its older frame 1; burst 20's is the new
        // frame 4. Burst 30 is a rejected lone frame.
        let facts: HashMap<i64, ReviewFrameFacts> = [1, 4]
            .into_iter()
            .map(|id| {
                (
                    id,
                    ReviewFrameFacts {
                        pick: true,
                        ..ReviewFrameFacts::default()
                    },
                )
            })
            .collect();
        let newest = |after_id: i64| Filters {
            view: View::Newest,
            newest_after_id: after_id,
            ..Filters::default()
        };
        let ids = |filters: &Filters| {
            visible_frames(&frames, &facts, filters, None, None)
                .iter()
                .map(|frame| frame.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(View::parse("newest"), View::Newest);
        assert_eq!(View::Newest.id(), "newest");
        // After id 1: burst 10 straddles, so its sharpest new frame (3)
        // stands in; burst 20's keeper (4) leads the view; the rejected
        // burst has no pick; the lone new frame (7) is its own pick.
        assert_eq!(ids(&newest(1)), vec![4, 3, 7]);
        assert_eq!(
            visible_count(&frames, &facts, &newest(1), None, None),
            ids(&newest(1)).len(),
            "the count is the view, not a second counting"
        );
        // Boundary 0 is the legacy album: the whole album's keepers, plus a
        // lone frame as its own pick.
        assert_eq!(ids(&newest(0)), vec![1, 4, 7]);
        // Nothing arrived after the last frame.
        assert!(ids(&newest(99)).is_empty());
        assert_eq!(visible_count(&frames, &facts, &newest(99), None, None), 0);
    }

    /// An album exercising every clause the sidebar counts over: hand marks,
    /// a culled (rejected) frame whose facts carry the cull, engine picks, a
    /// vehicle unread (needs-look) and one with a plate (search + facet).
    fn counting_album() -> (Vec<Frame>, HashMap<i64, ReviewFrameFacts>) {
        let frames = vec![
            Frame {
                id: 1,
                path: "C:\\Photos\\Alpha1.CR3".into(),
                picked: 1,
                manual_stars: Some(5),
                catalog_label: Some("Blue".into()),
                burst_key: Some(10),
                ..Frame::default()
            },
            Frame {
                id: 2,
                path: "C:\\Photos\\Alpha2.CR3".into(),
                rejected: 1,
                manual_stars: Some(1),
                catalog_label: Some("red".into()),
                burst_key: Some(10),
                ..Frame::default()
            },
            Frame {
                id: 3,
                path: "C:\\Photos\\Beta3.CR3".into(),
                manual_stars: Some(3),
                burst_key: Some(10),
                ..Frame::default()
            },
            Frame {
                id: 4,
                path: "C:\\Photos\\Beta4.CR3".into(),
                manual_stars: Some(4),
                burst_pick: Some(1),
                catalog_label: Some("GREEN".into()),
                burst_key: Some(20),
                ..Frame::default()
            },
            Frame {
                id: 5,
                path: "C:\\Photos\\Gamma5.CR3".into(),
                manual_stars: Some(2),
                catalog_label: Some("purple".into()),
                burst_key: Some(20),
                ..Frame::default()
            },
            Frame {
                id: 6,
                path: "C:\\Photos\\Gamma6.CR3".into(),
                manual_stars: Some(0),
                ..Frame::default()
            },
            Frame {
                id: 7,
                path: "C:\\Photos\\Delta7.CR3".into(),
                manual_stars: Some(5),
                catalog_label: Some("yellow".into()),
                ..Frame::default()
            },
            Frame {
                id: 8,
                path: "C:\\Photos\\Delta8.CR3".into(),
                manual_stars: Some(3),
                catalog_label: Some("orange".into()),
                ..Frame::default()
            },
        ];
        let vehicle =
            |id: i64, image_id: i64, number: Option<&str>, plate: Option<&str>| Detection {
                id,
                image_id,
                cls: Some("car".into()),
                number: number.map(str::to_owned),
                plate: plate.map(str::to_owned),
                region_type: Some("vehicle".into()),
                ..Detection::default()
            };
        let review = Review {
            frames: frames.clone(),
            detections: vec![
                vehicle(101, 6, None, None),
                vehicle(102, 7, None, Some("ABC123")),
                vehicle(103, 1, Some("77"), None),
            ],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let facts = build_facts(&review);
        (frames, facts)
    }

    #[test]
    fn counting_apis_match_visible_frames_across_toolbar_combinations() {
        let (frames, facts) = counting_album();
        let labels = ["blue", "red", "yellow", "green", "purple"];
        let views = [
            View::All,
            View::Keepers,
            View::Undecided,
            View::Rejected,
            View::Top3,
            View::NeedsLook,
        ];
        let keeper_options: [Option<HashSet<i64>>; 2] = [None, Some(HashSet::from([1, 4]))];
        let facets: [Option<Facet>; 2] = [
            None,
            Some(Facet {
                kind: "plate".into(),
                value: "ABC123".into(),
            }),
        ];
        let sorted_ids = |ids: &[i64]| {
            let mut ids = ids.to_vec();
            ids.sort_unstable();
            ids
        };
        for keepers in &keeper_options {
            let resolved = match keepers {
                Some(keepers) => keepers.clone(),
                None => keeper_ids(&frames, &facts),
            };
            for view in views {
                for search in ["", "alpha", "abc123", "77", "zzz-nomatch"] {
                    for min_stars in [0, 3, 5] {
                        for facet in &facets {
                            for label in [None, Some("blue"), Some("purple")] {
                                let filters = Filters {
                                    search: search.into(),
                                    min_stars,
                                    view,
                                    sort: Sort::Frame,
                                    facet: facet.clone(),
                                    label: label.map(str::to_owned),
                                    newest_after_id: 0,
                                };
                                let ordered = visible_frames(
                                    &frames,
                                    &facts,
                                    &filters,
                                    keepers.as_ref(),
                                    None,
                                );
                                let context = format!(
                                    "view={view:?} search={search:?} min_stars={min_stars} \
                                     facet={facet:?} label={label:?} keepers={keepers:?}"
                                );
                                assert_eq!(
                                    visible_count(
                                        &frames,
                                        &facts,
                                        &filters,
                                        keepers.as_ref(),
                                        None,
                                    ),
                                    ordered.len(),
                                    "count diverged: {context}"
                                );
                                let refs =
                                    visible_refs(&frames, &facts, &filters, keepers.as_ref(), None);
                                assert_eq!(
                                    sorted_ids(
                                        &refs.iter().map(|frame| frame.id).collect::<Vec<_>>()
                                    ),
                                    sorted_ids(
                                        &ordered.iter().map(|frame| frame.id).collect::<Vec<_>>()
                                    ),
                                    "refs diverged: {context}"
                                );
                                // The label buckets over the label-free candidate
                                // set must equal the old per-label filter counts.
                                let candidate = Filters {
                                    label: None,
                                    ..filters.clone()
                                };
                                let by_label = visible_counts_by_label(
                                    &frames,
                                    &facts,
                                    &candidate,
                                    keepers.as_ref(),
                                    None,
                                    &labels,
                                );
                                let wanted = visible_frames(
                                    &frames,
                                    &facts,
                                    &candidate,
                                    keepers.as_ref(),
                                    None,
                                );
                                for (at, wanted_label) in labels.iter().enumerate() {
                                    assert_eq!(
                                        by_label[at],
                                        wanted
                                            .iter()
                                            .filter(|frame| frame_label(
                                                frame,
                                                resolved.contains(&frame.id),
                                                None,
                                            )
                                            .as_deref()
                                                == Some(*wanted_label))
                                            .count(),
                                        "label {wanted_label} diverged: {context}"
                                    );
                                }
                            }
                        }
                    }
                }
            }
            // With a pick label, keepers carry it where no colour was read.
            let candidate = Filters::default();
            let by_label = visible_counts_by_label(
                &frames,
                &facts,
                &candidate,
                keepers.as_ref(),
                Some("yellow"),
                &labels,
            );
            let wanted = visible_frames(&frames, &facts, &candidate, keepers.as_ref(), None);
            for (at, wanted_label) in labels.iter().enumerate() {
                assert_eq!(
                    by_label[at],
                    wanted
                        .iter()
                        .filter(|frame| frame_label(
                            frame,
                            resolved.contains(&frame.id),
                            Some("yellow"),
                        )
                        .as_deref()
                            == Some(*wanted_label))
                        .count(),
                    "pick-label {wanted_label} diverged"
                );
            }
        }
    }

    #[test]
    fn counting_apis_never_sort_on_a_4k_album() {
        let labels = ["blue", "red", "yellow", "green", "purple"];
        let frames: Vec<Frame> = (1..=4000)
            .map(|id| Frame {
                id,
                path: format!("C:\\Photos\\IMG_{id:04}.CR3"),
                manual_stars: Some(id % 6),
                picked: i64::from(id % 11 == 0),
                rejected: i64::from(id % 7 == 0),
                burst_pick: (id % 13 == 0).then_some(1),
                burst_key: Some(id / 5),
                catalog_label: Some(
                    match id % 5 {
                        0 => "blue",
                        1 => "red",
                        2 => "yellow",
                        3 => "green",
                        _ => "purple",
                    }
                    .into(),
                ),
                ..Frame::default()
            })
            .collect();
        let review = Review {
            frames: frames.clone(),
            detections: Vec::new(),
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let facts = build_facts(&review);
        SORT_CALLS.with(|calls| calls.set(0));
        let all = visible_count(&frames, &facts, &Filters::default(), None, None);
        let top3 = visible_count(
            &frames,
            &facts,
            &Filters {
                view: View::Top3,
                ..Filters::default()
            },
            None,
            None,
        );
        let by_label =
            visible_counts_by_label(&frames, &facts, &Filters::default(), None, None, &labels);
        assert_eq!(
            visible_refs(&frames, &facts, &Filters::default(), None, None).len(),
            all
        );
        assert_eq!(
            SORT_CALLS.with(|calls| calls.get()),
            0,
            "the counting APIs must not sort"
        );
        assert_eq!(by_label.iter().sum::<usize>(), all);
        // The ordered model is unchanged: same length, frame order by name.
        let ordered = visible_frames(&frames, &facts, &Filters::default(), None, None);
        assert_eq!(SORT_CALLS.with(|calls| calls.get()), 1);
        assert_eq!(ordered.len(), all);
        assert_eq!(
            ordered.iter().map(|frame| frame.id).collect::<Vec<_>>(),
            (1..=4000).collect::<Vec<_>>()
        );
        assert!(top3 <= all);
    }

    #[test]
    fn rating_driven_label_filter_and_counts_match_all_four_bands() {
        let frames = vec![
            Frame {
                id: 1,
                path: "IMG_0001.CR3".into(),
                picked: 1,
                rating: Some(0.96),
                ..Frame::default()
            },
            Frame {
                id: 2,
                path: "IMG_0002.CR3".into(),
                rating: Some(0.96), // 5 stars -> green
                ..Frame::default()
            },
            Frame {
                id: 3,
                path: "IMG_0003.CR3".into(),
                manual_stars: Some(4), // 4 stars -> green
                ..Frame::default()
            },
            Frame {
                id: 4,
                path: "IMG_0004.CR3".into(),
                rating: Some(0.75), // 3 stars -> yellow
                ..Frame::default()
            },
            Frame {
                id: 5,
                path: "IMG_0005.CR3".into(),
                rating: Some(0.62), // 2 stars -> red
                ..Frame::default()
            },
            Frame {
                id: 6,
                path: "IMG_0006.CR3".into(),
                rejected: 1,
                manual_stars: Some(5), // rejected -> red
                ..Frame::default()
            },
            Frame {
                id: 7,
                path: "IMG_0007.CR3".into(),
                catalog_label: Some("Purple".into()), // unrated fallback -> purple
                ..Frame::default()
            },
        ];
        let review = Review {
            frames: frames.clone(),
            detections: Vec::new(),
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let facts = build_facts(&review);
        let keepers = HashSet::from([1]);
        let counts = visible_counts_by_label(
            &frames,
            &facts,
            &Filters::default(),
            Some(&keepers),
            None,
            &crate::side_filters::LABELS,
        );
        // LABELS = ["blue", "red", "yellow", "green", "purple"]
        assert_eq!(counts, vec![1, 2, 1, 2, 1]);

        let ids_for = |colour: &str, pick: Option<&str>| -> Vec<i64> {
            visible_frames(
                &frames,
                &facts,
                &Filters {
                    label: Some(colour.into()),
                    ..Filters::default()
                },
                Some(&keepers),
                pick,
            )
            .into_iter()
            .map(|f| f.id)
            .collect()
        };
        assert_eq!(ids_for("blue", None), vec![1]);
        assert_eq!(ids_for("green", None), vec![2, 3]);
        assert_eq!(ids_for("yellow", None), vec![4]);
        assert_eq!(ids_for("red", None), vec![5, 6]);
        assert_eq!(ids_for("purple", None), vec![7]);
        assert_eq!(ids_for("purple", Some("Purple")), vec![1, 7]);

        // Custom palette remaps all four bands consistently across counts and filtering.
        let custom = crate::side_filters::LabelPalette::from_options(
            Some("Purple"),
            Some("Blue"),
            Some("None"),
            Some("Yellow"),
        );
        let custom_counts = visible_counts_by_label_with_palette(
            &frames,
            &facts,
            &Filters::default(),
            Some(&keepers),
            custom,
            &crate::side_filters::LABELS,
        );
        // LABELS = ["blue", "red", "yellow", "green", "purple"]
        // blue: frames 2,3 (4-5★); red: 0; yellow: frames 5,6 (2★ & rejected);
        // green: 0; purple: frames 1 (keeper) & 7 (unrated catalog_label).
        assert_eq!(custom_counts, vec![2, 0, 2, 0, 2]);
        let blue_ids: Vec<i64> = visible_frames_with_palette(
            &frames,
            &facts,
            &Filters {
                label: Some("blue".into()),
                ..Filters::default()
            },
            Some(&keepers),
            custom,
        )
        .into_iter()
        .map(|f| f.id)
        .collect();
        assert_eq!(blue_ids, vec![2, 3]);
    }

    fn failed(id: i64, status: &str) -> Frame {
        Frame {
            id,
            status: status.to_string(),
            path: format!("/photos/{id}.jpg"),
            ..Frame::default()
        }
    }

    #[test]
    fn an_album_where_every_frame_failed_is_the_all_failed_case() {
        let frames = [failed(1, "error"), failed(2, "error"), failed(3, "error")];
        assert!(all_frames_failed(&frames));
        assert_eq!(failed_frames(&frames).len(), 3);
    }

    #[test]
    fn one_readable_frame_means_the_album_is_not_all_failed() {
        assert!(!all_frames_failed(&[failed(1, "error"), failed(2, "done")]));
        assert!(!all_frames_failed(&[
            failed(1, "error"),
            failed(2, "queued")
        ]));
    }

    #[test]
    fn an_empty_album_is_not_the_all_failed_case() {
        assert!(!all_frames_failed(&[]));
        assert!(failed_frames(&[]).is_empty());
    }

    #[test]
    fn failed_frames_keeps_every_failed_path_in_album_order() {
        let frames = [
            failed(1, "done"),
            failed(2, "error"),
            failed(3, "error"),
            failed(4, "queued"),
        ];
        assert_eq!(
            failed_frames(&frames)
                .iter()
                .map(|frame| frame.path.as_str())
                .collect::<Vec<_>>(),
            vec!["/photos/2.jpg", "/photos/3.jpg"]
        );
    }

    #[test]
    fn manual_zero_stars_wins_over_an_automatic_keeper_and_filtering_preserves_rejects() {
        let frames = vec![
            Frame {
                path: "C:\\Photos\\A.CR3".into(),
                rating: Some(0.95),
                manual_stars: Some(0),
                rejected: 1,
                ..frame(1)
            },
            Frame {
                path: "C:\\Photos\\B.CR3".into(),
                rating: Some(0.85),
                ..frame(2)
            },
        ];
        assert_eq!(frame_stars(&frames[0]), 0);
        assert_eq!(frame_stars(&frames[1]), 4);
        assert_eq!(
            filter_frames(&frames, "", 1, "all")
                .iter()
                .map(|f| f.id)
                .collect::<Vec<_>>(),
            vec![2]
        );
        assert_eq!(
            filter_frames(&frames, "a.cr3", 0, "rejected")
                .iter()
                .map(|f| f.id)
                .collect::<Vec<_>>(),
            vec![1]
        );
        assert_eq!(filename(&frames[0].path), "A.CR3");
    }

    #[test]
    fn manual_ratings_rescue_automatic_culls_but_never_deliberate_rejects() {
        let plain = Frame {
            rejected: 0,
            manual_stars: None,
            ..Frame::default()
        };
        let automatic = Detection {
            rejected: 0,
            bystander: Some(0),
            cull_reason: Some("soft".into()),
            stars: None,
            ..Detection::default()
        };
        assert!(subject_excluded(&plain, &automatic));
        assert!(!subject_excluded(
            &plain,
            &Detection {
                stars: Some(3),
                ..automatic.clone()
            }
        ));
        assert!(subject_excluded(
            &plain,
            &Detection {
                rejected: 1,
                stars: Some(3),
                ..automatic.clone()
            }
        ));
        assert!(frame_excluded(&plain, std::slice::from_ref(&automatic)));
        assert!(!frame_excluded(
            &plain,
            &[
                automatic.clone(),
                Detection {
                    stars: Some(3),
                    ..automatic.clone()
                }
            ]
        ));
        assert!(frame_excluded(
            &Frame {
                rejected: 1,
                ..plain.clone()
            },
            &[Detection {
                stars: Some(3),
                ..automatic
            }]
        ));
    }

    #[test]
    fn a_sharp_focus_area_keeps_a_frame_the_detector_found_only_bystanders_in() {
        let frame = Frame {
            rejected: 0,
            manual_stars: None,
            af_sharpness: Some(0.90),
            ..Frame::default()
        };
        let bystander = Detection {
            rejected: 0,
            bystander: Some(1),
            cull_reason: None,
            stars: None,
            ..Detection::default()
        };
        assert!(!frame_excluded(&frame, std::slice::from_ref(&bystander)));
        assert!(frame_excluded(
            &Frame {
                af_sharpness: Some(0.50),
                ..frame.clone()
            },
            std::slice::from_ref(&bystander)
        ));
        assert!(frame_excluded(
            &Frame {
                rejected: 1,
                ..frame.clone()
            },
            &[bystander]
        ));
    }

    #[test]
    fn a_frame_with_its_own_fault_is_excluded_unless_a_hand_star_or_a_bracket_excuses_it() {
        let blurred = Frame {
            id: 1,
            rejected: 0,
            flaw: Some("blurred".into()),
            manual_stars: None,
            set_id: None,
            ..Frame::default()
        };
        assert_eq!(frame_flaw(&blurred).as_deref(), Some("blurred"));
        assert!(frame_excluded(&blurred, &[]));
        assert_eq!(
            flaw_words("blurred").as_deref(),
            Some("Nothing in this photo is in focus.")
        );
        assert_eq!(
            frame_flaw(&Frame {
                manual_stars: Some(4),
                ..blurred.clone()
            }),
            None
        );
        let blown = Frame {
            id: 2,
            rejected: 0,
            flaw: Some("overexposed".into()),
            manual_stars: None,
            set_id: None,
            ..Frame::default()
        };
        assert_eq!(frame_flaw(&blown).as_deref(), Some("overexposed"));
        assert_eq!(
            frame_flaw(&Frame {
                set_id: Some(3),
                ..blown
            }),
            None
        );
        assert_eq!(
            frame_flaw(&Frame {
                set_id: Some(3),
                ..blurred
            })
            .as_deref(),
            Some("blurred")
        );
        assert_eq!(
            frame_flaw(&Frame {
                id: 3,
                rejected: 0,
                flaw: None,
                ..Frame::default()
            }),
            None
        );
    }

    #[test]
    fn the_car_order_goes_by_number_and_keeps_each_burst_in_one_piece() {
        let shot = |id: i64, burst: i64| Frame {
            burst_key: Some(burst),
            status: "done".into(),
            ..frame(id)
        };
        let read = |image: i64, number: Option<&str>, plate: Option<&str>| Detection {
            image_id: image,
            ..detection(Some("car"), number, plate)
        };
        let review = Review {
            frames: vec![
                shot(1, 1),
                shot(2, 1),
                shot(3, 2),
                shot(4, 3),
                shot(5, 3),
                shot(6, 3),
                shot(7, 4),
            ],
            detections: vec![
                // Burst 1: car 10, its number on the second photo only.
                read(2, Some("10"), None),
                // Burst 2: a road car.
                read(3, None, Some("ABC123")),
                // Burst 3: car 9 twice, and car 1 behind it once.
                read(4, Some("9"), None),
                read(5, Some("09"), None),
                read(5, Some("1"), None),
            ],
            taste_head: false,
            newest_after_id: 0,
            dealer_checklist: None,
        };
        let facts = build_facts(&review);
        let cars = cars_of_bursts(&review.frames, &facts);
        assert_eq!(
            cars["burst-3"].name, "9",
            "the one on the most of its photos"
        );
        assert!(cars["burst-2"].plate);
        assert!(!cars.contains_key("burst-4"));
        let by_car = Filters {
            sort: Sort::parse("car"),
            ..Filters::default()
        };
        let shown = visible_frames(&review.frames, &facts, &by_car, None, None);
        assert_eq!(
            shown.iter().map(|frame| frame.id).collect::<Vec<_>>(),
            vec![4, 5, 6, 1, 2, 3, 7],
            "9, 10, the plate, then the burst no car was read in"
        );
    }

    #[test]
    fn something_in_front_of_the_subject_is_a_note_and_no_reject() {
        let crossed = Frame {
            flaw: Some("obstructed".into()),
            rating: Some(0.75),
            ..frame(1)
        };
        let car = Detection {
            cls: Some("car".into()),
            rating_verdict: Some("good".into()),
            rating: Some(0.75),
            ..Detection::default()
        };
        assert_eq!(frame_flaw(&crossed), None);
        assert!(!frame_rejected(&crossed, std::slice::from_ref(&car)));
        assert_eq!(cull_detail(&crossed, std::slice::from_ref(&car)), None);
        let facts = facts_for(&crossed, std::slice::from_ref(&car), 1);
        assert_eq!(facts.cull, None);
        assert!(
            facts
                .why
                .as_deref()
                .is_some_and(|why| why.ends_with("three stars at most.")),
            "{:?}",
            facts.why
        );
        // A hand star is the person's own word on it.
        let starred = Frame {
            manual_stars: Some(5),
            ..crossed
        };
        assert!(!why_note(&starred, &[car], 1).unwrap().contains("in front"));
    }

    #[test]
    fn an_empty_view_says_why_it_has_one_star_and_is_no_reject() {
        let empty = Frame {
            flaw: Some("empty".into()),
            rating: Some(0.25),
            ..frame(1)
        };
        assert_eq!(frame_flaw(&empty), None);
        assert!(!frame_rejected(&empty, &[]));
        let facts = facts_for(&empty, &[], 4);
        assert_eq!(facts.cull, None);
        assert_eq!(
            facts.why.as_deref(),
            Some("Nothing in it: other photos show the same view with a subject there.")
        );
        // A marshal in the distance is not what it is of.
        let marshal = Detection {
            cls: Some("person".into()),
            region_type: Some("person".into()),
            bystander: Some(1),
            ..Detection::default()
        };
        assert!(why_note(&empty, &[marshal], 4)
            .unwrap()
            .starts_with("Nothing in it"));
        let starred = Frame {
            manual_stars: Some(4),
            ..empty
        };
        assert_eq!(why_note(&starred, &[], 4), None, "it was meant to be empty");
    }

    #[test]
    fn the_show_filters_and_counts_agree_on_an_engine_culled_frame() {
        let frames = vec![
            Frame {
                burst_key: Some(1),
                ..frame(1)
            },
            Frame {
                burst_key: Some(1),
                ..frame(2)
            },
            Frame {
                burst_key: Some(1),
                picked: 1,
                ..frame(3)
            },
            frame(4),
        ];
        let cull = |pick| ReviewFrameFacts {
            pick,
            cull: Some("Culled".into()),
            ..ReviewFrameFacts::default()
        };
        let facts = HashMap::from([(1, cull(true)), (3, cull(false))]);
        let ids = |view| -> Vec<i64> {
            let filters = Filters {
                view,
                ..Filters::default()
            };
            let mut ids: Vec<i64> = visible_frames(&frames, &facts, &filters, None, None)
                .iter()
                .map(|frame| frame.id)
                .collect();
            ids.sort();
            ids
        };
        assert_eq!(ids(View::Rejected), vec![1], "culled, not picked");
        assert_eq!(ids(View::Keepers), vec![3], "the hand pick only");
        assert_eq!(ids(View::Undecided), vec![2, 4]);
        // Top 3 never ranks a set-aside frame.
        assert_eq!(ids(View::Top3), vec![2, 3, 4]);
        let counts = crate::decisions::decision_counts(
            &frames,
            Some(&keeper_ids(&frames, &facts)),
            Some(&facts),
        );
        assert_eq!(counts.rejected as usize, ids(View::Rejected).len());
        assert_eq!(counts.keepers as usize, ids(View::Keepers).len());
        assert_eq!(counts.undecided as usize, ids(View::Undecided).len());
    }

    #[test]
    fn the_inspector_says_rejected_only_when_the_card_does() {
        let flawed = Frame {
            flaw: Some("blurred".into()),
            ..frame(1)
        };
        assert!(frame_rejected(&flawed, &[]));
        assert!(!frame_rejected(
            &Frame {
                picked: 1,
                ..flawed.clone()
            },
            &[]
        ));
        assert!(frame_rejected(
            &Frame {
                rejected: 1,
                picked: 1,
                ..flawed
            },
            &[]
        ));
    }
}
