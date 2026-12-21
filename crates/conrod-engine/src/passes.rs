//! Passes over a whole album that work from what is already stored and read no
//! photograph: which frame of each pass is the keeper (`pick_of_pass`), and which
//! vehicles are one car (`consolidate`, behind the Group action). Ports
//! `pipeline.pick_of_pass`, `pipeline.embed_missing` and `grouping.consolidate`.
use crate::desktop::{rows, Desktop, Result};
use crate::edits::attributes_of;
use crate::err;
use crate::library::require_job;
use crate::lock;
use crate::operations::{launch, ml_eligible, settings, ML_ELIGIBLE};
use conrod_core::{
    framing, grouping, models,
    profile::{ScanProfile, ShootPreset, Subject},
    settings::Settings,
    tasks::Task,
};
use conrod_vision::faces::{FaceEmbedder, IDENTITY_DIM, SAME_PERSON};
use conrod_vision::{detect::Device, imageops::Rgb, similarity};
use rayon::prelude::*;
use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The `region_type` a profile's subject kind is stored under.
pub(crate) fn region_name(kind: Subject) -> &'static str {
    match kind {
        Subject::Eye => "eye",
        Subject::Face => "face",
        Subject::Person => "person",
        Subject::Vehicle => "vehicle",
        Subject::WholeFrame => "",
    }
}

/// Ratings this close are the same rating: differences smaller than the
/// measurement noise of the sharpness score say nothing about which frame is
/// better, so the subject's prominence decides between them.
const RATING_BAND: f64 = 0.03;

/// A frame whose crop-tile score is below this share of its unit's best is the
/// blurred frame of the burst. Measured at scan on the same padded crop for
/// every frame, so it compares like with like; the edge census works on native
/// pixels and a sharp banner in the box can keep a smeared car looking sharp
/// (B1000_4218: tile 0.377 against its burst's 0.742, edge rating 0.857).
const SOFT_TILE_SHARE: f64 = 0.70;

/// ... and which is also below this absolute tile score: a plain but sharp
/// subject (a smooth body panel) reads low on tiles by nature, and it must not
/// lose to a busier frame for that alone.
const SOFT_TILE_FLOOR: f64 = 0.55;

/// The subject must fill at least this share of the frame for its tile score to
/// mean anything: a distant car is a few percent of the frame, and the padded
/// crop's tiles then read the tarmac around it.
const SOFT_TILE_MIN_AREA: f64 = 0.02;

/// The same band for a face or an eye. Their score is an edge-blur estimate,
/// not the tile ratio the band was measured on: a hundredth of it is a real
/// difference between two portraits, and the keeper must follow it.
const FACE_BAND: f64 = 0.005;

/// Bucket widths of the keeper order's soft keys. The order is one lexicographic
/// tuple (see [`Candidate::key`]) and each soft key is quantised, so that a
/// difference inside measurement noise ties and the comparison is a *total*
/// order: a pairwise "within 0.10" margin is not transitive, which made a
/// three-frame pass depend on the order its rows came back in.
///
/// Only the keys that used to compare by a pairwise margin are bucketed, and
/// each width is that margin:
///
/// - rodeo `buck_score`: 0.10 (the animal's rear, read coarsely).
/// - framing score: 0.10 (the margin the earlier A/B used).
/// - lowest eye-open: 0.10 (blendshape flicker between frames of one burst).
/// - smile: 0.10 (the margin the portrait case was tuned with).
///
/// The keys that were already compared exactly stay exact (the rating, the
/// subject's area, NIMA quality, the stored sharpness, the frame and the row
/// id): they are measurements, not margins, and quantising them ties frames
/// that genuinely differ. The one A/B that tried it lost a motorsport pick.
const BUCK_BUCKET: f64 = 0.10;
const FRAMING_BUCKET: f64 = 0.10;
const EYES_BUCKET: f64 = 0.10;
const SMILE_BUCKET: f64 = 0.10;

/// An exactly ordered measurement in a key tuple: `total_cmp`, with NaN (or an
/// absent value) sorted below every real one, so a missing measurement never
/// wins a comparison it has no evidence for.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Exact(f64);

impl Eq for Exact {}

impl Ord for Exact {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.0.total_cmp(&other.0)
    }
}

impl PartialOrd for Exact {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

fn exact(value: f64) -> Exact {
    Exact(if value.is_finite() {
        value
    } else {
        f64::NEG_INFINITY
    })
}

/// A value's bucket, floor-divided. Missing, non-finite and negative values
/// land at or below the first bucket, so "no measurement" ranks like the worst
/// real one and never beats it.
fn bucket(value: Option<f64>, width: f64) -> i64 {
    match value {
        Some(v) if v.is_finite() => (v / width).floor() as i64,
        _ => 0,
    }
}

/// The crop-tile score a scan stored as `features[0]`, if the row has features.
/// It is the same measurement for every frame (the padded crop, resized to the
/// album's crop limits), which is why it can rank one frame of a burst against
/// another when the native-pixel edge census cannot.
/// A frame's moment as ranking sees it: the lift bucket of its strongest
/// confident moment, and whether it won its burst's peak pick.
fn moment_signal(stored: Option<&str>, lanes: &conrod_core::profile::Lanes) -> (i64, bool) {
    let Some(text) = stored else {
        return (0, false);
    };
    let verdict = conrod_core::moments::MomentVerdict::from_json(text);
    // `lanes.moments()` is the album's ranking vocabulary: a meet's union of the
    // car and bike lists, so either vehicle's tag can lift a frame here.
    let lift = conrod_core::moments::lift(&verdict, lanes.moments(), lanes.moments_threshold);
    (
        lift.map_or(0, |l| conrod_core::moments::bucket(l.amount)),
        verdict.peak.is_some(),
    )
}

/// Whether a stored moment or burst peak can rank a frame: the preset's
/// ranking vocabulary and the album's Decision stage both have to be on.
/// With the Decider off, an old peak or moment tag no longer rescues a frame
/// and the pick falls back to sharpness, as it does with no peak at all.
fn moments_rank(lanes: &conrod_core::profile::Lanes, decision_on: bool) -> bool {
    lanes.moments_rank && decision_on
}

fn tile_of(r: &Value) -> Option<f64> {
    r["features"]
        .as_str()
        .and_then(|s| serde_json::from_str::<Vec<f64>>(s).ok())
        .and_then(|f| f.first().copied())
}

/// One candidate for the keeper of a unit: a subject, or a frame with no
/// subject the profile rates.
struct Candidate {
    /// The frame it sits on, so a tie still leaves the earlier frame in place.
    frame: i64,
    /// A detection id, or the image id when the candidate is the frame itself.
    row: i64,
    on_frame: bool,
    /// A frame the detector missed (or found only bystanders in) whose camera
    /// focus area is sharp: the AF box is its subject, so it competes for the
    /// keeper instead of being dropped as a missed shot.
    af_subject: bool,
    by_hand: i64,
    culled: bool,
    score: f64,
    /// The stored subject sharpness, which ranks an exact rating tie.
    sharpness: f64,
    quality: Option<f64>,
    /// How many frame edges the subject runs off; 0 for a frame with no subject.
    sides: u32,
    /// The subject's box as a share of the frame; 0 for a frame with no subject.
    area: f64,
    /// The rating distance that counts as the same score, per subject kind.
    band: f64,
    /// Exposure is a flag, not a cull: a clipped frame loses only to a clean one.
    bright: bool,
    /// Lift bucket of the frame's moment: 0 when none, not judged, or not confident.
    moment: i64,
    /// The one frame of its burst a peak judgement picked.
    peak: bool,
    /// The preset's framing score for this subject, 0..1.
    framing: Option<f64>,
    /// The lowest eye-open among the frame's faces, 0..1.
    eyes: Option<f64>,
    /// The highest smile among the frame's faces, 0..1.
    smile: Option<f64>,
    /// Rodeo: how much the animal is rearing under its rider, 0..1.
    buck: Option<f64>,
    /// The crop's tile score at scan time (`features[0]`). Every frame is cut
    /// and measured the same way, so it is comparable within one unit; the
    /// native-pixel edge census is not (a sharp banner in the box can hide a
    /// smeared car).
    tile: Option<f64>,
    /// 1 unless the tile score is far below the unit's best: the blurred frame
    /// of the burst. Set after all candidates are known.
    soft: i64,
    /// When the frame was shot (`images.taken_at`), to break an exact tie.
    taken: Option<f64>,
    /// A face or an eye: its `group_key` is a person, not a car, and it never
    /// joins a car's group.
    small: bool,
    /// The subject's box centre as a share of the frame, to tell which car a
    /// detection without a group belongs to.
    centre: Option<(f64, f64)>,
}

/// Which of the optional keys this preset ranks on.
#[derive(Debug, Clone, Copy)]
struct Ranking {
    quality: bool,
    framing: bool,
    eyes: bool,
    smile: bool,
    buck: bool,
    /// Confident moments (and a burst-peak pick) break ties among equally sharp frames.
    moments: bool,
}

/// The keeper order as one lexicographic tuple: every field to the left
/// dominates every field to the right, and every field is an integer bucket or
/// an exactly ordered value, so the comparison is a total order and a sort of
/// it cannot depend on the order the rows arrived in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Key {
    /// A hand star (or the star already in the file) wins outright.
    by_hand: i64,
    /// A frame no rule culled beats one that was culled.
    unculled: i64,
    /// A rated subject that clears the keeper bar beats a frame with no
    /// subject: that frame is rated on its sharpest patch, a different
    /// measure, and is usually a shot the detector missed.
    subject: i64,
    /// Rating in the candidate's band (the wider of the two kinds).
    rating_band: i64,
    /// A clean exposure beats a clipped one; never a cull.
    bright: i64,
    /// A frame whose crop-tile score is not far below its unit's best. This is
    /// the check a sharp background in the detection box cannot pass: a car
    /// smeared along its motion keeps the edge census sharp, but its own crop
    /// reads soft. It is a sharpness gate, so it sits above the moment keys: a
    /// moment tag (or a peak mark) never rescues a frame past sharpness
    /// (DESIGN section 4). It sits under the rating band and exposure, so it
    /// only takes over the keys that used to break a rating tie.
    soft: i64,
    /// A visible moment, among frames the sharpness gate accepted: it only
    /// ever breaks ties inside the same rating band, never lifts a frame over
    /// a sharper one, and never counts on a culled, unsharp or soft frame.
    moment: i64,
    /// The one frame of its burst a peak judgement picked clearly.
    peak: i64,
    /// Rodeo/equestrian only.
    buck: i64,
    /// Fewer frame edges run the subject off -- negated, so fewer wins. This
    /// sits above size: a cut-off subject never wins on size.
    cut_sides: i64,
    /// Larger subject, as a share of the frame. Size stays ahead of the soft
    /// composition keys: the readiness A/B that put framing above size lost
    /// motorsport picks (46.7 -> 33.3), and the same A/B on this ladder kept
    /// size ahead. Exact rather than bucketed: the area is a real measurement,
    /// not a margin, and quantising it tied subjects that differ.
    area: Exact,
    /// The preset's framing score (cut sides, size band, mode, occlusion,
    /// lead room, tilt), when the preset has a framing policy. Occlusion and
    /// lead room ride here, so the least-occluded composition wins between
    /// subjects of the same size.
    framing: i64,
    /// The lowest eye-open among the frame's faces, on people presets.
    eyes: i64,
    /// The highest smile among the frame's faces, on people presets.
    smile: i64,
    /// The exact rating, finer than its band.
    rating: Exact,
    /// NIMA quality, when the album asks for it.
    quality: Exact,
    /// The stored subject sharpness.
    sharpness: Exact,
    /// The frame shot first, as the negated capture time so the earlier one is
    /// the larger key; a frame with no capture time ranks last. Image ids are
    /// insertion order, which stops being shot order once files are added.
    earlier: Exact,
    /// Then the earlier frame, then the earlier row, as negative ids so the
    /// earlier one is the larger key: a full tie always keeps the same
    /// candidate, whatever order the rows came back in.
    frame: i64,
    row: i64,
}

impl Candidate {
    /// The whole keeper order in one tuple; the doc comment on [`Key`] lists
    /// the fields in the order they dominate. Readiness decided the order:
    /// stars, no cull, whether a rated subject is there at all, the rating
    /// band, a clean exposure and the subject's size before composition,
    /// because framing above size cost three cases' pick
    /// rates (motorsport 46.7 -> 33.3, car meet 67 -> 33.3, portrait 42.9 ->
    /// 35.7). Framing, eyes and the smile then refine same-size, same-band
    /// frames; a cut-off subject has already lost at `cut_sides`.
    ///
    /// The preset decides which soft keys apply ([`Ranking`]); where one does
    /// not, its bucket is the constant 0 and it cannot reorder anything.
    /// A moment counts only with ranking on, on a frame that clears the
    /// sharpness bar and that no rule culled.
    fn counts_moment(&self, r: &Ranking) -> bool {
        // A frame whose own crop reads soft is not "accepted by the sharpness
        // gate", whatever its moment says: the moment never rescues it.
        self.soft == 1
            && conrod_core::moments::counts_for_rank(
                r.moments,
                self.score >= conrod_vision::sharpness::KEEPER_MIN_RATING,
                self.culled,
            )
    }

    /// What a hand star means for the order. A star of three or more is the
    /// photographer's word that this frame is a keeper, and wins outright. A
    /// one or two is not a pick: it cannot lift a frame over a sharper
    /// unstarred one, and it can only count against its own frame (-1), so it
    /// loses to an unstarred frame of the same unit and is still the keeper
    /// when nothing else in the unit clears the bar.
    fn hand_rank(&self) -> i64 {
        match self.by_hand {
            3.. => self.by_hand,
            1 | 2 => -1,
            _ => 0,
        }
    }

    fn key(&self, r: &Ranking) -> Key {
        let band_width = self.band;
        Key {
            by_hand: self.hand_rank(),
            unculled: i64::from(!self.culled),
            subject: i64::from(
                !self.on_frame && self.score >= conrod_vision::sharpness::KEEPER_MIN_RATING,
            ),
            rating_band: bucket(Some(self.score), band_width),
            bright: i64::from(self.bright),
            soft: self.soft,
            moment: if self.counts_moment(r) {
                self.moment
            } else {
                0
            },
            peak: if self.counts_moment(r) {
                i64::from(self.peak)
            } else {
                0
            },
            buck: if r.buck {
                bucket(self.buck, BUCK_BUCKET)
            } else {
                0
            },
            cut_sides: -i64::from(self.sides),
            framing: if r.framing {
                bucket(self.framing, FRAMING_BUCKET)
            } else {
                0
            },
            eyes: if r.eyes {
                bucket(self.eyes, EYES_BUCKET)
            } else {
                0
            },
            smile: if r.smile {
                bucket(self.smile, SMILE_BUCKET)
            } else {
                0
            },
            area: exact(self.area),
            rating: exact(self.score),
            quality: if r.quality {
                exact(self.quality.unwrap_or(f64::NEG_INFINITY))
            } else {
                exact(f64::NEG_INFINITY)
            },
            sharpness: exact(self.sharpness),
            earlier: self.taken.map_or(exact(f64::NEG_INFINITY), |t| exact(-t)),
            frame: -self.frame,
            row: -self.row,
        }
    }

    /// Is this candidate the better keeper? A strict comparison of the key
    /// tuple: antisymmetric and transitive, and equal keys never beat each
    /// other, so the first frame held stays (the fold in `pick_of_pass`).
    fn beats(&self, other: &Self, r: &Ranking) -> bool {
        // The rating band is the wider of the two kinds' bands, as it always
        // was: one band has to decide, not each candidate's own.
        let band = self.band.max(other.band);
        let mut mine = self.key(r);
        let mut theirs = other.key(r);
        mine.rating_band = bucket(Some(self.score), band);
        theirs.rating_band = bucket(Some(other.score), band);
        mine > theirs
    }
}

/// A detection the Group pass never keyed -- found by a later detect run, un-culled
/// by a strictness change, or on a frame added since -- sits in its burst's
/// `(burst, None)` unit, a second contender beside the car's: a second keeper.
/// It joins the car group of its burst instead: the only one, or, when the
/// burst holds several cars, the nearest one (by box centre, over the frames
/// of the burst) among those with no member on its own frame -- two boxes of one
/// frame are two things, so one does not stand for the other. With no group in
/// the burst, or none to pick, it stays in the burst's ungrouped unit.
/// Faces and eyes are never joined: their `group_key` names a person.
fn join_ungrouped(units: &mut [((i64, Option<i64>), Candidate)]) {
    let mut cars: HashMap<i64, Vec<usize>> = HashMap::new();
    for (n, ((burst, group), c)) in units.iter().enumerate() {
        if group.is_some() && !c.small && !c.on_frame && !c.af_subject {
            cars.entry(*burst).or_default().push(n);
        }
    }
    let mut joins: Vec<(usize, i64)> = Vec::new();
    for (n, ((burst, group), c)) in units.iter().enumerate() {
        // A frame the camera focused (`af_subject`) is its own unit by design:
        // it has no detection of its own to say which car it belongs to.
        if group.is_some() || c.small || c.on_frame || c.af_subject {
            continue;
        }
        let Some(members) = cars.get(burst) else {
            continue;
        };
        let keys: BTreeSet<i64> = members.iter().filter_map(|&m| units[m].0 .1).collect();
        let target = if keys.len() == 1 {
            keys.first().copied()
        } else {
            let Some((x, y)) = c.centre else {
                continue;
            };
            let here: BTreeSet<i64> = members
                .iter()
                .filter(|&&m| units[m].1.frame == c.frame)
                .filter_map(|&m| units[m].0 .1)
                .collect();
            members
                .iter()
                .filter_map(|&m| {
                    let (unit, other) = &units[m];
                    let key = unit.1?;
                    let (ox, oy) = other.centre?;
                    (!here.contains(&key)).then_some((key, (ox - x).powi(2) + (oy - y).powi(2)))
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(key, _)| key)
        };
        if let Some(key) = target {
            joins.push((n, key));
        }
    }
    for (n, key) in joins {
        units[n].0 .1 = Some(key);
    }
}

/// Mark the one frame of each pass worth keeping.
///
/// The unit is the car in the pass: (burst, group), or the burst alone where
/// grouping has not run. A star given by hand (or already in the file) wins
/// outright; then a candidate no rule culled; otherwise the measured rating
/// decides. On a rating tie, NIMA quality breaks it when `use_quality_score` is
/// on and both frames have a score, then the sharper stored subject decides,
/// and a full tie leaves the earlier frame in place, so a re-run picks the same
/// one. Of a
/// frame's subjects only those of the kind the profile rates the frame by
/// compete, as they do for the frame's own rating. A frame with no subject
/// that competes is picked on the frame's own rating instead, so a pass of
/// frames the detector found nothing in still gets a keeper. A subject or
/// frame some rule culled (a stored cull reason) only wins when every
/// candidate of its unit is culled. A face or an eye competes on the frame's
/// own rating -- the softer eye of a portrait -- and on the tighter face band,
/// because one eye of the pair says nothing about the portrait.
pub fn pick_of_pass(
    conn: &Connection,
    job: i64,
    lanes: &conrod_core::profile::Lanes,
    use_quality_score: bool,
    decision_on: bool,
    auto_pick_min_stars: i64,
) -> Result<Value> {
    let rank = |main: Option<Subject>, region: &str| {
        let priority = lanes.frame_priority(main);
        priority
            .iter()
            .position(|k| region_name(*k) == region)
            .unwrap_or(priority.len())
    };
    // The album's settings: which preset it shoots, whether stacks are on, and
    // whether a rating a file already carries counts as the photographer's.
    let stored: Map<String, Value> = conn
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get::<_, String>(0)
        })
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default();
    // Stacking off: every frame is its own stack, so "the best frame of each
    // stack" would suggest every frame, which tells the photographer nothing.
    // No keeper at either level, from whichever pass runs (identify, rescore,
    // rerun, Group, Pick), exactly as `regroup` leaves it.
    if stored.get("grouping_stacks").and_then(Value::as_bool) == Some(false) {
        let tx = conn.unchecked_transaction().map_err(err)?;
        tx.execute(
            "UPDATE detections SET burst_pick=0 WHERE image_id IN (SELECT id FROM images WHERE job_id=?)",
            [job],
        )
        .map_err(err)?;
        tx.execute("UPDATE images SET burst_pick=0 WHERE job_id=?", [job])
            .map_err(err)?;
        tx.commit().map_err(err)?;
        return Ok(json!({"passes": 0, "picks": 0, "unpicked": 0, "considered": 0}));
    }
    let file_rating = if stored
        .get("import_existing_ratings")
        .and_then(Value::as_bool)
        .unwrap_or(true)
    {
        "i.rating_in_file"
    } else {
        "NULL"
    };
    let found = rows(
        conn,
        &"SELECT d.id, d.x1, d.y1, d.x2, d.y2, d.rating, d.sharpness, d.quality, d.group_key, d.cut_sides, d.framing_score, d.features, COALESCE(i.stars, d.stars, {FILE}, 0) AS by_hand, i.taken_at, COALESCE(d.cull_reason,'')<>'' AS culled, i.id AS image_id, i.burst_key, COALESCE(d.region_type,'vehicle') AS region, i.width, i.height, i.rating AS frame_rating, i.flaw, i.set_id, i.dark_frame, i.exposure_verdict, i.eye_open_min, i.smile_max, i.buck_score, i.moments, (COALESCE(d.region_type,'')='eye' AND EXISTS (SELECT 1 FROM detections f WHERE f.image_id=d.image_id AND f.region_type='face' AND COALESCE(f.cull_reason,'')=?2 AND (d.x1+d.x2)>=2*f.x1 AND (d.x1+d.x2)<=2*f.x2 AND (d.y1+d.y2)>=2*f.y1 AND (d.y1+d.y2)<=2*f.y2)) AS shut_eye FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=?1 AND COALESCE(d.rejected,0)=0 AND COALESCE(d.bystander,0)=0 AND COALESCE(i.rejected,0)=0 AND i.burst_key IS NOT NULL AND COALESCE(i.copy_of,0)=0 ORDER BY i.id, d.id"
        .replace("{FILE}", file_rating),
        params![job, crate::EYES_CLOSED],
    )?;
    // Which optional keys rank is the preset's decision; read it from the album
    // so every caller (scan end, regroup, re-pick) gets the same order.
    let preset = stored
        .get("scan_profile")
        .and_then(Value::as_str)
        .map(ShootPreset::parse)
        .unwrap_or(ShootPreset::Mix);
    let ranking = Ranking {
        quality: use_quality_score,
        framing: crate::framing_policy(preset).is_some(),
        // Eyes and smile decide between otherwise equal people frames: the
        // same presets as a smile, because eyes-open is a face judgement.
        eyes: matches!(
            preset,
            ShootPreset::Portrait
                | ShootPreset::PortraitGroup
                | ShootPreset::PortraitCouple
                | ShootPreset::Wedding
                | ShootPreset::Event
                | ShootPreset::EventShows
                | ShootPreset::EventParties
        ),
        smile: matches!(
            preset,
            ShootPreset::Portrait
                | ShootPreset::PortraitGroup
                | ShootPreset::PortraitCouple
                | ShootPreset::Wedding
                | ShootPreset::Event
                | ShootPreset::EventShows
                | ShootPreset::EventParties
        ),
        buck: matches!(
            preset,
            ShootPreset::SportRodeo | ShootPreset::SportEquestrian
        ),
        moments: moments_rank(lanes, decision_on),
    };
    let keeps_dark = preset.policy().dark_ok;
    // Each frame's main subject: its largest person or vehicle.
    let mut boxes: HashMap<i64, Vec<(Subject, f64)>> = HashMap::new();
    for r in &found {
        let kind = match r["region"].as_str() {
            Some("person") => Subject::Person,
            Some("vehicle") => Subject::Vehicle,
            _ => continue,
        };
        let c = |k: &str| r[k].as_f64().unwrap_or_default();
        boxes
            .entry(r["image_id"].as_i64().unwrap_or_default())
            .or_default()
            .push((kind, (c("x2") - c("x1")) * (c("y2") - c("y1"))));
    }
    let main: HashMap<i64, Subject> = boxes
        .into_iter()
        .filter_map(|(image, b)| conrod_core::profile::main_subject(b).map(|m| (image, m)))
        .collect();
    let region_of = |r: &Value| {
        let image = r["image_id"].as_i64().unwrap_or_default();
        rank(
            main.get(&image).copied(),
            r["region"].as_str().unwrap_or("vehicle"),
        )
    };
    let mut primary: HashMap<i64, usize> = HashMap::new();
    for r in &found {
        let best = primary
            .entry(r["image_id"].as_i64().unwrap_or_default())
            .or_insert(usize::MAX);
        *best = (*best).min(region_of(r));
    }
    // (burst, group) of the candidates, with the frame each sits on. Frames
    // whose subjects all lost the profile's region test still compete on the
    // frame's own rating, so a pass never goes unpicked for want of a subject.
    let mut units: Vec<((i64, Option<i64>), Candidate)> = Vec::new();
    let mut marked: HashSet<i64> = HashSet::new();
    for r in &found {
        let image = r["image_id"].as_i64().unwrap_or_default();
        if primary[&image] != region_of(r) {
            continue;
        }
        let region = r["region"].as_str().unwrap_or("vehicle");
        // A face or an eye competes on the frame's own rating: the portrait's
        // softer eye, which is what `frame_rating` stores and what the album
        // shows. Its own detection rating is one eye of the pair.
        let score = if matches!(region, "eye" | "face") {
            r["frame_rating"].as_f64().or_else(|| r["rating"].as_f64())
        } else {
            r["rating"].as_f64()
        };
        let Some(score) = score.or_else(|| r["sharpness"].as_f64()) else {
            continue;
        };
        let set_member = r["set_id"].as_i64().is_some();
        // The frame's own fault (nothing in focus anywhere, blown or crushed):
        // whatever its subjects read, it cannot be a keeper.
        let flaw = frame_flaw(r["flaw"].as_str(), set_member);
        let score = flaw.map_or(score, |f| score.min(f.cap()));
        let unit = (
            r["burst_key"].as_i64().unwrap_or_default(),
            r["group_key"].as_i64(),
        );
        let (width, height) = (
            r["width"].as_i64().unwrap_or_default(),
            r["height"].as_i64().unwrap_or_default(),
        );
        let bbox = match (
            r["x1"].as_f64(),
            r["y1"].as_f64(),
            r["x2"].as_f64(),
            r["y2"].as_f64(),
        ) {
            (Some(x1), Some(y1), Some(x2), Some(y2)) => Some([x1, y1, x2, y2]),
            _ => None,
        };
        let area = match bbox {
            Some([x1, y1, x2, y2]) if width > 0 && height > 0 => {
                (x2 - x1) * (y2 - y1) / (width as f64 * height as f64)
            }
            _ => 0.0,
        };
        // A bracket, focus stack or interval is meant to hold frames that look
        // wrong one by one: membership exempts it from the exposure and blur
        // cull, and from the exposure flag.
        let dark = r["dark_frame"].as_i64().unwrap_or(0) != 0;
        units.push((
            unit,
            Candidate {
                frame: image,
                row: r["id"].as_i64().unwrap_or_default(),
                on_frame: false,
                af_subject: false,
                by_hand: r["by_hand"].as_i64().unwrap_or(0),
                // An eye inside a face whose eyes are shut is not an open eye,
                // so it never wins a pass while an open-eyed frame competes.
                culled: (!set_member && r["culled"].as_i64().unwrap_or(0) != 0)
                    || r["shut_eye"].as_i64().unwrap_or(0) != 0
                    || (!set_member && !keeps_dark && dark)
                    || flaw.is_some_and(crate::flaw::Flaw::culls),
                // Only a truly dark frame loses here: a bright sky or a crushed
                // shadow is a flag, not a ranking fault. The readiness motorsport
                // case proved a clipped sky must not outrank sharpness.
                bright: set_member || keeps_dark || r["exposure_verdict"].as_str() != Some("dark"),
                moment: moment_signal(r["moments"].as_str(), lanes).0,
                peak: moment_signal(r["moments"].as_str(), lanes).1,
                score,
                sharpness: r["sharpness"].as_f64().unwrap_or(score),
                quality: r["quality"].as_f64(),
                sides: framing::assess(bbox, width, height).sides,
                area,
                framing: r["framing_score"].as_f64(),
                eyes: r["eye_open_min"].as_f64(),
                smile: r["smile_max"].as_f64(),
                buck: r["buck_score"].as_f64(),
                band: if matches!(region, "eye" | "face") {
                    FACE_BAND
                } else {
                    RATING_BAND
                },
                tile: tile_of(r),
                soft: 1,
                taken: r["taken_at"].as_f64(),
                small: matches!(region, "eye" | "face"),
                centre: match (bbox, width > 0 && height > 0) {
                    (Some([x1, y1, x2, y2]), true) => Some((
                        (x1 + x2) / 2.0 / width as f64,
                        (y1 + y2) / 2.0 / height as f64,
                    )),
                    _ => None,
                },
            },
        ));
        marked.insert(image);
    }
    // A frame with no competing subject: it is its own candidate, in the
    // burst's ungrouped unit, rated by the frame.
    let spare = rows(
        conn,
        &"SELECT id,burst_key,taken_at,COALESCE(stars,{FILE},0) AS by_hand,rating,flaw,sharpness,af_sharpness,af_x1,af_y1,af_x2,af_y2,width,height,set_id,dark_frame,exposure_verdict,eye_open_min,smile_max,buck_score,moments,(SELECT max(d.rating) FROM detections d WHERE d.image_id=images.id AND COALESCE(d.af_bystander,0)=1) AS parked FROM images WHERE job_id=? AND burst_key IS NOT NULL AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0 ORDER BY id"
        .replace("{FILE}", &file_rating.replace("i.", "")),
        [job],
    )?;
    for r in &spare {
        let image = r["id"].as_i64().unwrap_or_default();
        if marked.contains(&image) {
            continue;
        }
        let Some(mut score) = r["rating"].as_f64().or_else(|| r["sharpness"].as_f64()) else {
            continue;
        };
        // A frame the detector missed, or found only bystanders in, whose
        // camera focus area is sharp: the AF box is its subject. It competes
        // for the keeper instead of being dropped as a missed shot, so a sharp
        // frame is never demoted by the detector's miss (the same third-of-a-
        // star bar the rest of the pick uses).
        let bar = conrod_vision::sharpness::KEEPER_MIN_RATING;
        let af = r["af_sharpness"].as_f64();
        // A frame whose detections the camera parked (it focused off them, on
        // something soft) is rated `max(af, the car's own rating)`: that
        // rating is the car's, so the frame competes as a subject, not as a
        // shot the detector missed. Without a parked car a soft AF box is no
        // subject, and a rating that clears the bar came from the whole frame.
        let parked_car = af.is_some() && r["parked"].as_f64().is_some_and(|p| p >= bar);
        let af_subject = af.filter(|s| *s >= bar || (parked_car && score >= bar));
        if let Some(af) = af_subject {
            score = score.max(af);
        }
        let set_member = r["set_id"].as_i64().is_some();
        // The frame's own fault has the last word over the camera's rescue too.
        let flaw = frame_flaw(r["flaw"].as_str(), set_member);
        if let Some(flaw) = flaw {
            score = score.min(flaw.cap());
        }
        let dark = r["dark_frame"].as_i64().unwrap_or(0) != 0;
        let (width, height) = (
            r["width"].as_i64().unwrap_or_default(),
            r["height"].as_i64().unwrap_or_default(),
        );
        let area = match (
            r["af_x1"].as_f64(),
            r["af_y1"].as_f64(),
            r["af_x2"].as_f64(),
            r["af_y2"].as_f64(),
        ) {
            (Some(x1), Some(y1), Some(x2), Some(y2)) if width > 0 && height > 0 => {
                (x2 - x1) * (y2 - y1) / (width as f64 * height as f64)
            }
            _ => 0.0,
        };
        units.push((
            (r["burst_key"].as_i64().unwrap_or_default(), None),
            Candidate {
                frame: image,
                row: image,
                on_frame: af_subject.is_none(),
                af_subject: af_subject.is_some(),
                by_hand: r["by_hand"].as_i64().unwrap_or(0),
                culled: (!set_member && !keeps_dark && dark)
                    || flaw.is_some_and(crate::flaw::Flaw::culls),
                bright: set_member || keeps_dark || r["exposure_verdict"].as_str() != Some("dark"),
                moment: moment_signal(r["moments"].as_str(), lanes).0,
                peak: moment_signal(r["moments"].as_str(), lanes).1,
                score,
                sharpness: af_subject.unwrap_or_else(|| r["sharpness"].as_f64().unwrap_or(score)),
                quality: None,
                sides: 0,
                area,
                framing: None,
                eyes: r["eye_open_min"].as_f64(),
                smile: r["smile_max"].as_f64(),
                buck: r["buck_score"].as_f64(),
                band: RATING_BAND,
                tile: None,
                soft: 1,
                taken: r["taken_at"].as_f64(),
                small: false,
                centre: None,
            },
        ));
    }
    join_ungrouped(&mut units);
    // The blurred frame of a burst has a crop-tile score far below the best in
    // its unit, even when the edge census in its detection box was fooled by a
    // sharp background (a car smeared along its motion sits in front of a sharp
    // banner). Set the flag once every candidate of the unit is known.
    let mut unit_best: HashMap<(i64, Option<i64>), f64> = HashMap::new();
    for (unit, c) in &units {
        if let Some(tile) = c.tile {
            let best = unit_best.entry(*unit).or_insert(tile);
            *best = best.max(tile);
        }
    }
    for (unit, c) in &mut units {
        if let (Some(tile), Some(best)) = (c.tile, unit_best.get(unit).copied()) {
            if c.area >= SOFT_TILE_MIN_AREA
                && best > 0.0
                && tile < SOFT_TILE_SHARE * best
                && tile < SOFT_TILE_FLOOR
            {
                c.soft = 0;
            }
        }
    }
    // Earlier shot first, so an exact tie keeps it, as a re-run always has: by
    // capture time (a frame with none last), then by id.
    units.sort_by(|(_, a), (_, b)| {
        let when = |c: &Candidate| exact(c.taken.unwrap_or(f64::INFINITY));
        when(a)
            .cmp(&when(b))
            .then_with(|| (a.frame, a.row).cmp(&(b.frame, b.row)))
    });
    let mut seen: HashSet<(i64, Option<i64>)> = HashSet::new();
    let mut best: HashMap<(i64, Option<i64>), Candidate> = HashMap::new();
    let min_stars = auto_pick_min_stars.clamp(0, 5) as u8;
    for (unit, candidate) in units {
        seen.insert(unit);
        // A burst whose best frame is still below the configured star floor
        // has no keeper (0 disables the floor). Proposing the least-bad soft
        // frame of a bad set is worse than saying nothing: the photographer
        // asked for a pick only when there is one. A hand star is the
        // photographer's own word, so it always counts. Such a frame never
        // enters the fold, or it would win the ranking and be dropped, hiding
        // a bar-clearing frame of the same unit.
        if min_stars > 0
            && candidate.by_hand < 3
            && conrod_vision::sharpness::stars_for(candidate.score) < min_stars
        {
            continue;
        }
        if best
            .get(&unit)
            .is_none_or(|held| candidate.beats(held, &ranking))
        {
            best.insert(unit, candidate);
        }
    }
    // A frame with no subject sits in the burst's ungrouped unit, so once the
    // detections are grouped it would get a pick of its own beside the car's.
    // The car's is the keeper: the other is the shot the detector missed.
    let grouped: HashSet<i64> = best
        .iter()
        .filter(|((_, group), candidate)| group.is_some() && !candidate.on_frame)
        .map(|((burst, _), _)| *burst)
        .collect();
    let missed: HashSet<(i64, Option<i64>)> = best
        .iter()
        .filter(|((burst, group), candidate)| {
            group.is_none() && candidate.on_frame && grouped.contains(burst)
        })
        .map(|(unit, _)| *unit)
        .collect();
    for unit in &missed {
        best.remove(unit);
    }
    let passes = seen.len().saturating_sub(missed.len());
    let (mut picks, mut frame_picks): (Vec<i64>, Vec<i64>) = (Vec::new(), Vec::new());
    for candidate in best.values() {
        if candidate.on_frame || candidate.af_subject {
            frame_picks.push(candidate.frame);
        } else {
            picks.push(candidate.row);
        }
    }
    let tx = conn.unchecked_transaction().map_err(err)?;
    tx.execute(
        "UPDATE detections SET burst_pick=NULL WHERE image_id IN (SELECT id FROM images WHERE job_id=?)",
        [job],
    )
    .map_err(err)?;
    tx.execute("UPDATE images SET burst_pick=NULL WHERE job_id=?", [job])
        .map_err(err)?;
    for id in &picks {
        tx.execute("UPDATE detections SET burst_pick=1 WHERE id=?", [id])
            .map_err(err)?;
    }
    for id in &frame_picks {
        tx.execute("UPDATE images SET burst_pick=1 WHERE id=?", [id])
            .map_err(err)?;
    }
    let mut carried = 0usize;
    for ((burst, group), candidate) in &best {
        if let (Some(group), false) = (group, candidate.on_frame || candidate.af_subject) {
            carried += carry_reading(&tx, job, *burst, *group, candidate.row)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(json!({
        "passes": passes,
        "picks": picks.len() + frame_picks.len(),
        // Bursts where nothing cleared the keeper bar: the UI says "no keeper"
        // instead of showing a green suggestion on the least-bad frame.
        "unpicked": passes.saturating_sub(picks.len() + frame_picks.len()),
        "considered": found.len(),
        "carried": carried
    }))
}

/// When a burst's keeper moves to another frame of a car Identify has already
/// read, the reading moves with it, so a re-rate or a regroup never turns an
/// identified burst back into "new cars" (Challenge Bathurst Friday: 438 of
/// them). Only where the burst holds exactly one read car: with two or more,
/// the join that put the keeper in this group is a nearest-centre guess, and a
/// guessed number is worse than an honest unread one. The best reading wins: a
/// hand-settled one, then the most confident number. Returns 1 when it copied.
fn carry_reading(
    tx: &rusqlite::Transaction<'_>,
    job: i64,
    burst: i64,
    group: i64,
    keeper: i64,
) -> Result<usize> {
    const READ_IN_BURST: &str = "FROM detections r JOIN images ri ON ri.id=r.image_id \
         WHERE ri.job_id=?1 AND ri.burst_key=?2 AND r.read_at IS NOT NULL \
         AND COALESCE(r.region_type,'vehicle')='vehicle' AND COALESCE(ri.copy_of,0)=0";
    let groups: i64 = tx
        .query_row(
            &format!("SELECT count(DISTINCT r.group_key) {READ_IN_BURST}"),
            params![job, burst],
            |r| r.get(0),
        )
        .map_err(err)?;
    if groups != 1 {
        return Ok(0);
    }
    let changed = tx
        .execute(
            &format!(
                "UPDATE detections SET (number, number_source, number_conf, plate, plate_state, \
                 plate_conf, attributes, reviewed, read_at, group_key, group_size, group_agreement, \
                 group_colour_hex) = (SELECT r.number, r.number_source, r.number_conf, r.plate, \
                 r.plate_state, r.plate_conf, r.attributes, r.reviewed, r.read_at, r.group_key, \
                 r.group_size, r.group_agreement, r.group_colour_hex {READ_IN_BURST} \
                 AND r.group_key=?3 ORDER BY COALESCE(r.reviewed,0) DESC, \
                 COALESCE(r.number_conf,0) DESC, r.id LIMIT 1) \
                 WHERE id=?4 AND read_at IS NULL AND COALESCE(reviewed,0)=0 \
                 AND EXISTS (SELECT 1 {READ_IN_BURST} AND r.group_key=?3)"
            ),
            params![job, burst, group, keeper],
        )
        .map_err(err)?;
    Ok(changed)
}

/// The frame's own fault as the pick reads it (`images.flaw`). A keep-together
/// set (bracket, focus stack, interval) is meant to hold frames that look wrong
/// one by one, so its members are never faulted for exposure.
fn frame_flaw(reason: Option<&str>, set_member: bool) -> Option<crate::flaw::Flaw> {
    reason
        .and_then(crate::flaw::Flaw::parse)
        .filter(|flaw| !set_member || *flaw == crate::flaw::Flaw::Blurred)
}

/// A frame with no subject in a time burst where other frames have one is a shot
/// the detector missed, not a detail shot: rating it on its sharpest patch gave
/// almost every such frame a perfect score. A run of missed frames forms its own
/// moment (`burst_key`), so the time burst is what ties them back to the frames
/// the detector did see. Those take the whole frame's score; every other
/// subject-less frame keeps its in-focus-area score.
///
/// The camera's own autofocus area outranks both rules, but only upwards: it
/// says where the subject is, so a frame the detector missed but the camera
/// focused is lifted to the edge blur inside that box (`af_sharpness`) rather
/// than left on the whole frame, and a frame whose detections the camera parked
/// keeps whichever is higher, the AF score or the rating those detections had
/// (`afsubject::rescue`: the camera's word is evidence, never a veto).
/// Precedence, in order for a bare frame: `max(af_sharpness, ...)`, the
/// time-burst rule (`sharpness_whole`), the frame's own `sharpness`.
///
/// Returns how many frames took either subject-aware score.
pub(crate) fn rate_missed_frames(conn: &Connection, job: i64) -> Result<usize> {
    // Another visible frame of the same time burst whose subject says the
    // detector was looking at something: a hidden copy is not a burst mate.
    // `burst_key` is only the moment inside the time burst, and a run of
    // box-less frames gets a moment of its own. Where either frame has no
    // `time_burst` yet (not regrouped since it existed) both fall back to the
    // moment: a time-burst number never meets a moment number.
    const MISSED: &str = "images.burst_key IS NOT NULL AND images.sharpness_whole IS NOT NULL \
         AND EXISTS (SELECT 1 FROM images o JOIN detections d ON d.image_id=o.id \
                     WHERE o.job_id=images.job_id \
                       AND CASE WHEN o.time_burst IS NOT NULL AND images.time_burst IS NOT NULL \
                                THEN o.time_burst=images.time_burst \
                                ELSE o.burst_key=images.burst_key END \
                       AND o.id<>images.id AND COALESCE(o.copy_of,0)=0 \
                       AND COALESCE(d.bystander,0)=0 \
                        AND COALESCE(d.region_type,'vehicle') IN ('vehicle','person'))";
    // A measured frame the detector found nothing in, or whose detections are
    // all bystanders (the camera focused outside them).
    const BARE: &str = "WHERE images.job_id=?1 AND images.status='done' \
         AND (images.sharpness IS NOT NULL OR images.af_sharpness IS NOT NULL) \
         AND COALESCE(images.copy_of,0)=0 \
         AND NOT EXISTS (SELECT 1 FROM detections d WHERE d.image_id=images.id \
                         AND COALESCE(d.bystander,0)=0)";
    // The rating the detector path gave a frame whose detections the camera's
    // focus area parked: the best of the ratings this rule marked a bystander
    // (`af_bystander` 1). A person's own marks are not in it.
    const PARKED: &str = "SELECT max(d.rating) FROM detections d \
         WHERE d.image_id=images.id AND COALESCE(d.af_bystander,0)=1";
    let missed: i64 = conn
        .query_row(
            &format!(
                "SELECT count(*) FROM images {BARE} \
                 AND (images.af_sharpness IS NOT NULL OR {MISSED})"
            ),
            [job],
            |r| r.get(0),
        )
        .map_err(err)?;
    conn.execute(
        &format!(
            // The camera's word is a rescue, never a veto (`afsubject::rescue`):
            // a frame it rates lower than the detector did keeps the detector's
            // rating, and one the detector only found background in is lifted
            // onto the subject the camera focused on.
            "UPDATE images SET rating=CASE \
                 WHEN images.af_sharpness IS NOT NULL THEN max(images.af_sharpness, COALESCE( \
                     ({PARKED}), \
                     CASE WHEN {MISSED} THEN images.sharpness_whole ELSE images.sharpness END, \
                     0.0)) \
                 WHEN {MISSED} THEN images.sharpness_whole \
                 ELSE images.sharpness END {BARE}"
        ),
        [job],
    )
    .map_err(err)?;
    // The frame's own fault has the last word, over the camera's rescue and the
    // time-burst rule alike (`flaw`).
    crate::flaw::cap_ratings(conn, job)?;
    Ok(missed as usize)
}

/// The action: run the pick and report it as a task.
pub fn pick_keepers(d: &Desktop, job: i64) -> Result<Value> {
    require_job(d, job)?;
    let cfg = settings(d, job)?;
    let task = d.hub.start("Picking keepers", 0);
    match pick_of_pass(
        &lock(&d.db),
        job,
        &cfg.lanes(),
        cfg.use_quality_score,
        cfg.identify_decision,
        cfg.auto_pick_min_stars,
    ) {
        Ok(stats) => {
            task.detail(format!(
                "{} keepers from {} frames across {} passes",
                stats["picks"], stats["considered"], stats["passes"]
            ));
            task.finish();
            Ok(stats)
        }
        Err(e) => {
            task.fail(e.clone());
            Err(e)
        }
    }
}

/// The action: read the camera's autofocus area for every visible RAW of the
/// album, store it per frame, then settle what it means for each frame: put the
/// frames the detector missed back on their car, and where the camera focused
/// outside every detection make the AF area the subject (see `afsubject`).
/// One press fixes an existing album.
///
/// Every visible frame without an AF box is read, detected or not: the box
/// is the most reliable subject box a frame has, so a re-score measures a
/// detected subject inside it when it sits on the subject (see `rescore`'s
/// `measure_frame`). The pass is resumable: the query takes only frames whose
/// `af_x1` is still NULL, so an interrupted run picks up where it stopped and a
/// second run only fills the gaps.
///
/// The box is read natively from the RAW's Canon makernote
/// (`conrod_io::raw::af_header`): a header-only read, about 10 ms a frame where
/// exiftool took about 110. ExifTool is only the fallback, for the frames the
/// native reader finds no AF record in.
pub fn focus_points(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    let cfg = settings(d, job)?;
    launch(d, job, "Reading focus points", move |d, stop, task| {
        // The visible frames of the album that have no AF box yet; only RAW
        // carries maker AF tags.
        let images = rows(
            &lock(&d.reader),
            "SELECT id,path,width,height FROM images WHERE job_id=? AND status='done' \
             AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0 \
             AND af_x1 IS NULL ORDER BY id",
            [job],
        )?;
        let raws: Vec<(i64, std::path::PathBuf, u32, u32)> = images
            .iter()
            .filter_map(|v| {
                let path = std::path::PathBuf::from(v["path"].as_str()?);
                let raw = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| matches!(e.to_ascii_lowercase().as_str(), "cr3" | "cr2"));
                raw.then(|| {
                    (
                        v["id"].as_i64().unwrap_or_default(),
                        path,
                        v["width"].as_u64().unwrap_or_default() as u32,
                        v["height"].as_u64().unwrap_or_default() as u32,
                    )
                })
            })
            .collect();
        task.detail(format!(
            "Reading the focus area of {} RAW files from their makernotes",
            raws.len()
        ));
        task.progress(0, raws.len() as u64);
        let (mut with_point, mut without, mut native) = (0usize, 0usize, 0usize);
        let mut read = 0usize;
        let mut exiftool: Option<Option<std::path::PathBuf>> = None;
        for chunk in raws.chunks(100) {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            // The header read gives the orientation along with the AF record,
            // so the upright box needs no second look at the file.
            let headers: Vec<_> = chunk
                .par_iter()
                .map(|(_, path, w, h)| {
                    let header = conrod_io::raw::af_header(path).ok();
                    let orientation = header.as_ref().map_or(1, |h| h.orientation);
                    let area = header
                        .and_then(|h| h.af)
                        .and_then(|af| conrod_io::af::from_canon(&af, (*w, *h), orientation));
                    (orientation, area)
                })
                .collect();
            let mut areas: Vec<Option<conrod_io::af::AfArea>> =
                headers.iter().map(|(_, area)| *area).collect();
            native += areas.iter().flatten().count();
            // The frames the native reader found nothing in go to exiftool, if
            // it is installed; a body it does not know is not a failed pass.
            let misses: Vec<usize> = (0..chunk.len()).filter(|&i| areas[i].is_none()).collect();
            if !misses.is_empty() {
                let tool = exiftool.get_or_insert_with(|| exiftool_path().ok());
                if let Some(tool) = tool {
                    let frames: HashMap<_, _> = misses
                        .iter()
                        .map(|&i| {
                            let (_, path, w, h) = &chunk[i];
                            (path.clone(), (*w, *h, headers[i].0))
                        })
                        .collect();
                    let paths: Vec<_> = misses.iter().map(|&i| chunk[i].1.clone()).collect();
                    for (&i, (_, area)) in misses
                        .iter()
                        .zip(conrod_io::af::read(&paths, tool, &frames))
                    {
                        areas[i] = area;
                    }
                }
            }
            let stored: Vec<(i64, Option<conrod_io::af::AfArea>)> = chunk
                .iter()
                .zip(areas)
                .map(|((id, _, _, _), area)| {
                    if area.is_some() {
                        with_point += 1;
                    } else {
                        without += 1;
                    }
                    (*id, area)
                })
                .collect();
            store_af(&lock(&d.db), job, &stored)?;
            read += chunk.len();
            task.progress(read as u64, raws.len() as u64);
            task.detail(format!(
                "Reading focus points: {read}/{} RAW, {with_point} with a focus point",
                raws.len()
            ));
        }
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        // What the box means for each frame: where it sits off every detected
        // subject (or the frame has none) it is measured, rates the frame and
        // makes the detections bystanders. In this order, because each step
        // reads the one before: a rating needs a measurement, and the regroup
        // needs the rating for its keeper.
        let (measured, unmeasured) = crate::rescore::measure_af_frames(d, job, &cfg, task)?;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let rated = crate::passes::rate_missed_frames(&lock(&d.db), job)?;
        let counts = d.regroup(job)?;
        task.detail(format!(
            "{with_point} frames with a focus point ({native} from the makernote), {read} read, {without} without · \
             {measured} frames measured inside the focus area ({unmeasured} unread) · \
             {rated} frames rated on it · {} bursts · {} moments · {} keepers",
            counts["bursts"], counts["moments"], counts["keepers"]
        ));
        Ok(())
    })
}

/// Where the ExifTool `af::read` spawns lives. The app's own install first
/// (`models::exiftool`, which checks the bundled `resources/exiftool` and
/// `~/.conrod/tools/exiftool`), then the data directory's `bin`, then PATH.
pub(crate) fn exiftool_path() -> Result<std::path::PathBuf> {
    if let Some(path) = models::exiftool() {
        return Ok(path);
    }
    let data = conrod_core::settings::data_root();
    for dir in [
        data.join("bin"),
        data.join("tools"),
        data.join("tools/exiftool"),
    ] {
        for name in ["exiftool.exe", "exiftool(-k).exe", "exiftool"] {
            let path = dir.join(name);
            if path.is_file() {
                return Ok(path);
            }
        }
    }
    let found = std::process::Command::new("exiftool")
        .arg("-ver")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success());
    if found {
        return Ok("exiftool".into());
    }
    Err(format!(
        "ExifTool not found. Install it from Setup, or put exiftool on PATH (looked in {}).",
        data.join("bin").display()
    ))
}

/// Keep each frame's AF box, or clear it, in one transaction. Split out of the
/// pass so the write is testable without ExifTool: a second run with the same
/// rows rewrites the same values, and a frame that reads no AF area is NULLed
/// rather than left with an older box.
pub(crate) fn store_af(
    conn: &Connection,
    job: i64,
    rows: &[(i64, Option<conrod_io::af::AfArea>)],
) -> Result<()> {
    let tx = conn.unchecked_transaction().map_err(err)?;
    for (image, area) in rows {
        match area {
            Some(a) => tx.execute(
                "UPDATE images SET af_x1=?,af_y1=?,af_x2=?,af_y2=?,af_mode=? \
                 WHERE id=? AND job_id=?",
                params![a.x1, a.y1, a.x2, a.y2, a.mode.map(i64::from), image, job],
            ),
            None => tx.execute(
                "UPDATE images SET af_x1=NULL,af_y1=NULL,af_x2=NULL,af_y2=NULL,af_mode=NULL \
                 WHERE id=? AND job_id=?",
                params![image, job],
            ),
        }
        .map_err(err)?;
    }
    tx.commit().map_err(err)
}

/// The frames `redetect` may look at: visible, scanned, and with no subject
/// row at all. Split out so the eligibility is testable on its own.
const REDETECT_ELIGIBLE: &str = "SELECT id,path FROM images WHERE job_id=? AND status='done' \
     AND COALESCE(rejected,0)=0 AND COALESCE(copy_of,0)=0 \
     AND NOT EXISTS (SELECT 1 FROM detections d WHERE d.image_id=images.id) ORDER BY id";

fn frames_to_redetect(conn: &Connection, job: i64) -> Result<Vec<Value>> {
    rows(conn, REDETECT_ELIGIBLE, [job])
}

/// The action: run the detector again over the frames it found nothing in, at
/// a one-off lower bar (0.25 confidence, a 2% box), then re-rate and regroup.
/// Only a frame where it finds something is written, through the scan's own
/// `persist_frame`, so a detection row is exactly what a scan would have made.
/// The album's stored settings, and every global default, stay untouched.
pub fn redetect(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    let cfg = settings(d, job)?;
    launch(d, job, "Finding missed subjects", move |d, stop, task| {
        let frames = frames_to_redetect(&lock(&d.reader), job)?;
        if frames.is_empty() {
            task.detail("Every frame already has a subject");
            return Ok(());
        }
        let mut low = cfg.clone();
        low.detect_conf = low.detect_conf.min(0.25);
        low.min_box_fraction = low.min_box_fraction.min(0.02);
        let profile = ScanProfile::parse(&low.scan_profile);
        crate::setup::ensure(&d.hub, stop, crate::setup::SCAN)?;
        let lanes = usize::try_from(low.cull_workers())
            .unwrap_or(1)
            .clamp(1, 16)
            .min(frames.len());
        // The detector and face sessions below share the card with the decision model.
        let _gpu = crate::gpu::stage();
        let mut detectors = Vec::with_capacity(lanes);
        for _ in 0..lanes {
            let detector = conrod_vision::detect::Detector::load(
                &crate::detector_model(),
                conrod_vision::detect::Device::Auto,
            )?;
            detectors.push(std::sync::Mutex::new(detector));
        }
        // Faces and expression are extras: a frame with no detection has no
        // person box to put them in, so a failure here never fails the pass.
        let faces = low
            .lanes()
            .faces
            .then(|| crate::load_faces_pool(lanes).ok())
            .flatten();
        let expression = faces
            .is_some()
            .then(|| crate::load_expression_pool(lanes))
            .flatten();
        let models: HashMap<_, _> = ["vehicle", "person", "face", "eye"]
            .into_iter()
            .filter_map(|region| crate::load_region_model(region).map(|m| (region.to_string(), m)))
            .collect();
        let quality = low
            .use_quality_score
            .then(|| {
                let path = models::expected(models::QUALITY);
                path.is_file()
                    .then(|| conrod_vision::quality::QualityModel::load(&path, true).ok())
                    .flatten()
                    .map(std::sync::Mutex::new)
            })
            .flatten();
        let total = frames.len() as u64;
        task.progress(0, total);
        task.detail(format!(
            "{total} frames without a subject · a one-off 0.25 confidence and 2% box for this pass only"
        ));
        let next = std::sync::atomic::AtomicUsize::new(0);
        let done = std::sync::atomic::AtomicUsize::new(0);
        let inserted = std::sync::atomic::AtomicUsize::new(0);
        let empty = std::sync::atomic::AtomicUsize::new(0);
        let unread = std::sync::atomic::AtomicUsize::new(0);
        let failed = std::sync::atomic::AtomicUsize::new(0);
        let first_error = std::sync::Mutex::new(None::<String>);
        std::thread::scope(|scope| {
            for detector in detectors.iter().take(lanes) {
                let (frames, low, profile, models, faces, expression, quality) = (
                    &frames,
                    &low,
                    profile,
                    &models,
                    &faces,
                    &expression,
                    &quality,
                );
                let (next, done, inserted, empty, unread, failed) =
                    (&next, &done, &inserted, &empty, &unread, &failed);
                let first_error = &first_error;
                let (task, stop) = (task, stop);
                scope.spawn(move || loop {
                    let n = next.fetch_add(1, Ordering::Relaxed);
                    let Some(frame) = frames.get(n) else { break };
                    if stop.load(Ordering::Relaxed) {
                        break;
                    }
                    let path = std::path::Path::new(frame["path"].as_str().unwrap_or_default());
                    match crate::cull_frame(
                        path,
                        detector,
                        low,
                        profile,
                        models,
                        faces.as_ref(),
                        expression.as_ref(),
                        quality.as_ref(),
                        |_| {},
                    ) {
                        Ok(result) if result.subjects.is_empty() => {
                            empty.fetch_add(1, Ordering::Relaxed);
                        }
                        Ok(result) => {
                            // The scan's own write, so a row found here is
                            // exactly the row a scan would have stored. It is
                            // kept quiet: these frames are not a scan's feed.
                            match d.persist_frame(job, &result, low, false) {
                                Ok(()) => {
                                    inserted.fetch_add(1, Ordering::Relaxed);
                                }
                                Err(e) => {
                                    failed.fetch_add(1, Ordering::Relaxed);
                                    let mut slot = crate::lock(first_error);
                                    if slot.is_none() {
                                        *slot = Some(e);
                                    }
                                }
                            }
                        }
                        Err(_) => {
                            unread.fetch_add(1, Ordering::Relaxed);
                        }
                    }
                    task.progress(done.fetch_add(1, Ordering::Relaxed) as u64 + 1, total);
                });
            }
        });
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let (empty, unread, failed, inserted) = (
            empty.load(Ordering::Relaxed),
            unread.load(Ordering::Relaxed),
            failed.load(Ordering::Relaxed),
            inserted.load(Ordering::Relaxed),
        );
        let why = std::sync::Mutex::into_inner(first_error)
            .unwrap_or_default()
            .map_or(String::new(), |e| format!(" · first save error: {e}"));
        let rated = rate_missed_frames(&lock(&d.db), job)?;
        let counts = d.regroup(job)?;
        task.detail(format!(
            "{inserted} frames found a subject at the one-off lower bar ({empty} still none, {unread} unread, {failed} unsaved) · \
             {rated} missed frames re-rated · {} bursts · {} moments · {} keepers{why}",
            counts["bursts"],
            counts["moments"],
            counts["keepers"]
        ));
        Ok(())
    })
}

/// The action: sort an album into one pile per car, as a background operation.
pub fn group(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    launch(d, job, "Grouping vehicles", move |d, stop, task| {
        let looked = embed_missing(d, job, stop, task)?;
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        let (groups, vehicles) = consolidate(d, job, task)?;
        let dupes = near_duplicates(d, job, stop)?;
        task.detail(format!(
            "{groups} cars from {vehicles} vehicles ({looked} looked at for the first time), {dupes} frames re-shot elsewhere"
        ));
        Ok(())
    })
}

/// The action: hide the extra imports of one frame, as a background operation.
/// Nothing on disk is touched; the copies are marked `copy_of` and ignored by
/// bursts, picks, counts and XMP writes.
pub fn collapse_copies(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    if !d.status()["activeJob"].is_null() {
        return Err("A scan is running. Stop it first.".into());
    }
    launch(d, job, "Collapsing copies", move |d, stop, task| {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        crate::copies::collapse(d, job, stop, task)?;
        Ok(())
    })
}

/// The action: show the copies `collapse_copies` hid again, as a background
/// operation. The album is regrouped from all of its frames.
pub fn restore_copies(d: &Arc<Desktop>, job: i64) -> Result<Value> {
    require_job(d, job)?;
    if !d.status()["activeJob"].is_null() {
        return Err("A scan is running. Stop it first.".into());
    }
    launch(d, job, "Restoring copies", move |d, stop, task| {
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        crate::copies::restore(d, job, task)?;
        Ok(())
    })
}

/// The action: turn people on or off for an album. On, for a motorsport album
/// that skipped faces, finds the faces and eyes of the people already stored
/// as a background operation; off only saves the flag (the rows stay, hidden
/// by the window).
pub fn set_include_people(d: &Arc<Desktop>, job: i64, value: bool) -> Result<Value> {
    let mut cfg = settings(d, job)?;
    let faces_before = {
        let mut off = cfg.clone();
        off.include_people = false;
        off.lanes().faces
    };
    cfg.include_people = value;
    // Faces are already found at scan time wherever the flag is not needed.
    let operation = if value && !faces_before {
        let cfg = cfg.clone();
        launch(d, job, "Finding people", move |d, stop, task| {
            if crate::operations::wait_for_cull(d, stop, task) {
                find_people(d, job, &cfg, stop, task)?;
            }
            Ok(())
        })?["operation"]
            .clone()
    } else {
        Value::Null
    };
    let mut patch = Map::new();
    patch.insert("include_people".into(), json!(value));
    let mut saved = crate::library::update_job_settings(
        d,
        &crate::commands::UpdateJobSettingsArgs { job_id: job, patch },
    )?;
    saved["operation"] = operation;
    Ok(saved)
}

/// action: switch one detector or reader on or off for an album, or (with
/// `None`) back to the shoot type's default. Turning faces on after the scan
/// finds them in the background; turning a detector off hides its boxes from
/// the rating window and re-rates at once. Turning vehicles, people or
/// animals on needs the frames looked at again (`needsRescan`), because the
/// detector never asked for them.
pub fn set_feature(d: &Arc<Desktop>, job: i64, key: &str, value: Option<bool>) -> Result<Value> {
    let feature = conrod_core::profile::Feature::parse(key)
        .ok_or_else(|| format!("Unknown detector or reader: {key}"))?;
    let before = settings(d, job)?;
    let mut overrides = conrod_core::profile::Overrides::from_map(&before.overrides);
    overrides.set(feature, value);
    let mut after = before.clone();
    after.overrides = overrides.to_map();
    let (was, now) = (before.lanes(), after.lanes());
    let needs_rescan = [
        conrod_core::profile::Feature::Vehicles,
        conrod_core::profile::Feature::People,
        conrod_core::profile::Feature::Animals,
    ]
    .into_iter()
    .any(|f| now.on(f) && !was.on(f));
    let operation = if now.faces && !was.faces {
        let cfg = after.clone();
        launch(d, job, "Finding people", move |d, stop, task| {
            if crate::operations::wait_for_cull(d, stop, task) {
                find_people(d, job, &cfg, stop, task)?;
            }
            Ok(())
        })?["operation"]
            .clone()
    } else {
        Value::Null
    };
    let mut patch = Map::new();
    patch.insert("overrides".into(), Value::Object(after.overrides.clone()));
    let mut saved = crate::library::update_job_settings(
        d,
        &crate::commands::UpdateJobSettingsArgs { job_id: job, patch },
    )?;
    // The frame ratings were made under the old lanes: re-rate and re-pick.
    if operation.is_null() {
        rerate(d, job, &after)?;
    }
    saved["operation"] = operation;
    saved["needsRescan"] = json!(needs_rescan);
    saved["lanes"] = now.summary();
    Ok(saved)
}

/// Faces and eyes for every stored person of an album whose frame has none
/// yet; vehicles are neither re-detected nor touched. Then the frames are
/// re-rated by their main subject and the faces prepared for naming.
fn find_people(
    d: &Desktop,
    job: i64,
    cfg: &Settings,
    stop: &AtomicBool,
    task: &Task,
) -> Result<()> {
    let people = rows(
        &lock(&d.reader),
        "SELECT d.image_id, i.path, d.x1, d.y1, d.x2, d.y2 FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(i.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 AND d.region_type='person' AND NOT EXISTS (SELECT 1 FROM detections f WHERE f.image_id=i.id AND f.region_type IN ('face','eye')) ORDER BY i.id, d.id",
        [job],
    )?;
    let mut frames: BTreeMap<i64, (String, Vec<[f64; 4]>)> = BTreeMap::new();
    for r in &people {
        let c = |k: &str| r[k].as_f64().unwrap_or_default();
        frames
            .entry(r["image_id"].as_i64().unwrap_or_default())
            .or_insert_with(|| {
                (
                    r["path"].as_str().unwrap_or_default().to_owned(),
                    Vec::new(),
                )
            })
            .1
            .push([c("x1"), c("y1"), c("x2"), c("y2")]);
    }
    if !frames.is_empty() {
        crate::setup::ensure(&d.hub, stop, crate::setup::FACES)?;
        let detector = crate::load_faces_pool(1)?;
        let expression = crate::load_expression_pool(1);
        let region_models: HashMap<String, _> = ["face", "eye"]
            .into_iter()
            .filter_map(|r| crate::load_region_model(r).map(|m| (r.to_string(), m)))
            .collect();
        let total = frames.len() as u64;
        for (n, (image, (path, boxes))) in frames.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                return Ok(());
            }
            task.detail(format!("Looking for faces in {path}"));
            let raw = conrod_io::raw::read(std::path::Path::new(path))?;
            let rgb = Rgb::decode_jpeg(&raw.preview, 1)?.orient(raw.orientation);
            let grey = rgb.to_gray();
            let strictness = cfg.effective_blur();
            let found = crate::face_subjects(
                &rgb,
                &grey,
                boxes.iter().copied(),
                &detector,
                expression.as_ref(),
                cfg,
                &strictness,
                &region_models,
                &|_| {},
            )?;
            let db = lock(&d.db);
            let tx = db.unchecked_transaction().map_err(err)?;
            for s in &found.subjects {
                crate::desktop::insert_subject(&tx, *image, s)?;
            }
            tx.commit().map_err(err)?;
            task.progress(n as u64 + 1, total);
        }
    }
    rerate(d, job, cfg)?;
    let faces = embed_faces_missing(d, job, stop, task)?;
    task.detail(format!(
        "Found faces in {} frames; {faces} ready for naming",
        frames.len()
    ));
    Ok(())
}

/// Every frame's rating again from its stored subjects, and the keepers. The
/// frame is rated by the scan's own function (pan cap, AF rescue, missed
/// frames), not a private copy of it.
fn rerate(d: &Desktop, job: i64, cfg: &Settings) -> Result<()> {
    crate::rescore::rate_frames(d, job, cfg)?;
    pick_of_pass(
        &lock(&d.db),
        job,
        &cfg.lanes(),
        cfg.use_quality_score,
        cfg.identify_decision,
        cfg.auto_pick_min_stars,
    )?;
    Ok(())
}
/// Give every stored vehicle crop an embedding, for albums identified before
/// there were any. Skips crops that have one, so it is safe to run again.
fn embed_missing(d: &Desktop, job: i64, stop: &AtomicBool, task: &Task) -> Result<usize> {
    let todo = rows(
        &lock(&d.reader),
        &format!("SELECT d.id, d.crop_path FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND {ML_ELIGIBLE} AND d.crop_path IS NOT NULL AND (d.embedding IS NULL OR d.embedding='') AND COALESCE(d.region_type,'vehicle')='vehicle' AND COALESCE(i.copy_of,0)=0 ORDER BY d.id"),
        [job],
    )?;
    if todo.is_empty() {
        return Ok(0);
    }
    crate::setup::ensure(&d.hub, stop, crate::setup::SIMILARITY)?;
    let mut embedder =
        similarity::Embedder::load(&models::expected(models::SIMILARITY), Device::Cpu)?;
    let mut done = 0;
    for chunk in todo.chunks(50) {
        let mut found = Vec::new();
        for row in chunk {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            if !ml_eligible(d, row["id"].as_i64().ok_or("Invalid detection")?)? {
                continue;
            }
            let vector = row["crop_path"]
                .as_str()
                .and_then(|p| std::fs::read(p).ok())
                .and_then(|bytes| Rgb::decode_jpeg(&bytes, 1).ok())
                .and_then(|crop| embedder.embed(&crop).ok());
            if let (Some(id), Some(v)) = (row["id"].as_i64(), vector) {
                found.push((id, similarity::pack(&v)));
            }
            done += 1;
            task.progress(done as u64, todo.len() as u64);
        }
        let db = lock(&d.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        for (id, packed) in found {
            tx.execute(
                "UPDATE detections SET embedding=? WHERE id=?",
                params![packed, id],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
        if stop.load(Ordering::Relaxed) {
            break;
        }
    }
    Ok(done)
}

/// Hash every frame that has a thumbnail but no pHash yet (so older albums
/// backfill), then stack re-shoots of one picture across the whole shoot into
/// `images.dupe_key`. Returns how many frames landed in a stack.
pub(crate) fn near_duplicates(d: &Desktop, job: i64, stop: &AtomicBool) -> Result<usize> {
    let todo = rows(
        &lock(&d.reader),
        "SELECT id, thumb_path FROM images WHERE job_id=? AND phash IS NULL AND thumb_path IS NOT NULL AND COALESCE(copy_of,0)=0",
        [job],
    )?;
    // Opening and hashing a thumbnail is decode-bound: the rows are independent,
    // so they go through the pool and come back in the same order they went in.
    let hashed: Vec<(i64, i64)> = if stop.load(Ordering::Relaxed) {
        Vec::new()
    } else {
        todo.par_iter()
            .filter_map(|row| {
                let gray = row["thumb_path"].as_str().and_then(|p| {
                    conrod_vision::imageops::Gray::open(std::path::Path::new(p)).ok()
                })?;
                Some((row["id"].as_i64()?, similarity::phash(&gray) as i64))
            })
            .collect()
    };
    if stop.load(Ordering::Relaxed) {
        return Ok(0);
    }
    {
        let db = lock(&d.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        for (id, hash) in &hashed {
            tx.execute("UPDATE images SET phash=? WHERE id=?", params![hash, id])
                .map_err(err)?;
        }
        tx.commit().map_err(err)?;
    }
    let frames = rows(
        &lock(&d.reader),
        "SELECT id, phash, burst_key, taken_at FROM images WHERE job_id=? AND phash IS NOT NULL AND status='done' AND rejected=0 AND COALESCE(copy_of,0)=0",
        [job],
    )?;
    let looks = rows(
        &lock(&d.reader),
        "SELECT d.image_id, d.embedding FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle')='vehicle' AND d.embedding IS NOT NULL AND d.embedding!='' AND COALESCE(i.copy_of,0)=0",
        [job],
    )?;
    let mut by_image: HashMap<i64, Vec<Vec<f32>>> = HashMap::new();
    for r in &looks {
        if let (Some(id), Some(v)) = (
            r["image_id"].as_i64(),
            r["embedding"].as_str().and_then(similarity::unpack),
        ) {
            by_image.entry(id).or_default().push(v);
        }
    }
    let frames: Vec<_> = frames
        .iter()
        .filter_map(|r| {
            let id = r["id"].as_i64()?;
            Some(conrod_core::bursts::DupeFrame {
                id,
                phash: r["phash"].as_i64()? as u64,
                burst: r["burst_key"].as_i64(),
                taken: r["taken_at"].as_f64(),
                looks: by_image.remove(&id).unwrap_or_default(),
            })
        })
        .collect();
    let stacks = conrod_core::bursts::near_dupes(&frames, grouping::SAME_CAR as f32);
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    tx.execute("UPDATE images SET dupe_key=NULL WHERE job_id=?", [job])
        .map_err(err)?;
    for (id, key) in &stacks {
        tx.execute("UPDATE images SET dupe_key=? WHERE id=?", params![key, id])
            .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(stacks.len())
}

/// Identity vectors for detected faces: SFace on the face re-found in its
/// stored box and aligned by its landmarks. A face is (re)embedded when it has
/// no SFace vector yet, which is how the older DINOv2 face vectors (384 long,
/// not 128) are replaced. Without SFace it falls back to DINOv2 for faces that
/// have nothing at all. Matches are suggestions; a human click applies a name.
pub(crate) fn embed_faces_missing(
    d: &Desktop,
    job: i64,
    stop: &AtomicBool,
    task: &Task,
) -> Result<usize> {
    let todo: Vec<Value> = rows(
        &lock(&d.reader),
        &format!("SELECT d.id,d.x1,d.y1,d.x2,d.y2,i.path,d.embedding FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND {ML_ELIGIBLE} AND COALESCE(d.region_type,'')='face' AND COALESCE(i.copy_of,0)=0 ORDER BY i.id,d.id"),
        [job],
    )?
    .into_iter()
    .filter(|r| match r["embedding"].as_str().unwrap_or_default() {
        "" => true,
        text => similarity::unpack(text).is_some_and(|v| v.len() != IDENTITY_DIM),
    })
    .collect();
    if todo.is_empty() {
        cluster_people(d, job)?;
        return Ok(0);
    }
    // Optional: `ensure` reports a failed SFace install and carries on.
    crate::setup::ensure(&d.hub, stop, &[models::FACE_ID])?;
    let _gpu = crate::gpu::stage();
    let mut identity = models::find(models::FACE_ID)
        .and_then(|model| FaceEmbedder::load(&model).ok())
        .zip(crate::load_faces().ok());
    let (todo, mut dino) = if identity.is_some() {
        (todo, None)
    } else {
        let bare: Vec<Value> = todo
            .into_iter()
            .filter(|r| r["embedding"].as_str().is_none_or(str::is_empty))
            .collect();
        if bare.is_empty() {
            return Ok(0);
        }
        crate::setup::ensure(&d.hub, stop, crate::setup::SIMILARITY)?;
        let model = models::expected(models::SIMILARITY);
        (bare, Some(similarity::Embedder::load(&model, Device::Cpu)?))
    };
    let mut current: Option<(String, Rgb)> = None;
    let mut found = Vec::new();
    for (index, row) in todo.iter().enumerate() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        if !ml_eligible(d, row["id"].as_i64().ok_or("Invalid detection")?)? {
            continue;
        }
        let Some(path) = row["path"].as_str() else {
            continue;
        };
        task.detail(format!(
            "Matching face in {}",
            std::path::Path::new(path)
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
        ));
        if current.as_ref().is_none_or(|(loaded, _)| loaded != path) {
            let raw = conrod_io::raw::read(std::path::Path::new(path))?;
            current = Some((
                path.to_owned(),
                Rgb::decode_jpeg(&raw.preview, 1)?.orient(raw.orientation),
            ));
        }
        let image = &current.as_ref().unwrap().1;
        let coords = ["x1", "y1", "x2", "y2"]
            .map(|key| row[key].as_f64().unwrap_or_default().max(0.0) as usize);
        let [x1, y1, x2, y2] = coords;
        if x2 <= x1 || y2 <= y1 {
            continue;
        }
        let crop = image.crop(x1, y1, x2.min(image.width), y2.min(image.height));
        let id = row["id"].as_i64().unwrap_or_default();
        let crop_path = d.root.join(format!("cache/native/face-{id}.jpg"));
        crate::desktop::save_jpeg(&crop, &crop_path)?;
        let vector = match (&mut identity, &mut dino) {
            (Some((sface, yunet)), _) => {
                // The landmarks are not stored: find the face again in its box
                // with a margin, which YuNet needs to see a whole head.
                let (pw, ph) = ((x2 - x1) / 3, (y2 - y1) / 3);
                let (ox, oy) = (x1.saturating_sub(pw), y1.saturating_sub(ph));
                let area = image.crop(ox, oy, x2 + pw, y2 + ph);
                let Some(face) = yunet.detect(&area)?.into_iter().next() else {
                    continue;
                };
                sface.embed(&area, &face)?
            }
            (None, Some(dino)) => dino.embed(&crop)?,
            (None, None) => continue,
        };
        found.push((
            id,
            similarity::pack(&vector),
            crop_path.to_string_lossy().into_owned(),
        ));
        task.progress((index + 1) as u64, todo.len() as u64);
    }
    {
        let db = lock(&d.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        for (id, packed, crop_path) in &found {
            tx.execute(
                "UPDATE detections SET embedding=?,crop_path=? WHERE id=?",
                params![packed, crop_path, id],
            )
            .map_err(err)?;
        }
        tx.commit().map_err(err)?;
    }
    cluster_people(d, job)?;
    Ok(found.len())
}

/// Sort an album's faces into people: each face joins the person whose mean
/// it is nearest, if at least [`SAME_PERSON`], else starts a new one. The
/// person is stored as the face's `group_key` (its first face's id) and
/// `group_size`. Faces without an SFace vector are left out.
///
/// ponytail: greedy single pass, O(faces x people); agglomerative clustering
/// if order effects show up on big albums.
fn cluster_people(d: &Desktop, job: i64) -> Result<()> {
    let faces: Vec<(i64, Vec<f32>)> = rows(
        &lock(&d.reader),
        "SELECT d.id,d.embedding FROM detections d JOIN images i ON i.id=d.image_id WHERE i.job_id=? AND COALESCE(d.region_type,'')='face' AND COALESCE(d.rejected,0)=0 AND COALESCE(i.copy_of,0)=0 ORDER BY i.id,d.id",
        [job],
    )?
    .into_iter()
    .filter_map(|r| {
        let v = similarity::unpack(r["embedding"].as_str()?)?;
        (v.len() == IDENTITY_DIM).then(|| (r["id"].as_i64().unwrap_or_default(), v))
    })
    .collect();
    let people = group_faces(&faces);
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    tx.execute(
        "UPDATE detections SET group_key=NULL,group_size=NULL WHERE region_type='face' AND image_id IN (SELECT id FROM images WHERE job_id=?)",
        [job],
    )
    .map_err(err)?;
    for members in &people {
        for id in members {
            tx.execute(
                "UPDATE detections SET group_key=?,group_size=? WHERE id=?",
                params![members[0], members.len() as i64, id],
            )
            .map_err(err)?;
        }
    }
    tx.commit().map_err(err)?;
    Ok(())
}

/// The people among `(id, unit vector)` faces, each a list of face ids.
fn group_faces(faces: &[(i64, Vec<f32>)]) -> Vec<Vec<i64>> {
    let mut people: Vec<(Vec<f32>, Vec<i64>)> = Vec::new();
    for (id, v) in faces {
        let best = people
            .iter_mut()
            .map(|(sum, ids)| {
                let norm = sum.iter().map(|x| x * x).sum::<f32>().sqrt().max(1e-6);
                (similarity::nearness(sum, v) / norm, sum, ids)
            })
            .filter(|(near, ..)| *near >= SAME_PERSON)
            .max_by(|a, b| a.0.total_cmp(&b.0));
        match best {
            Some((_, sum, ids)) => {
                sum.iter_mut().zip(v).for_each(|(s, x)| *s += x);
                ids.push(*id);
            }
            None => people.push((v.clone(), vec![*id])),
        }
    }
    people.into_iter().map(|(_, ids)| ids).collect()
}

/// The group's own answer if it has one, else what this frame's reader said.
fn agreed_or_own(agreed: &Option<String>, current: &Map<String, Value>, own: &str) -> Value {
    agreed
        .clone()
        .filter(|s| !s.is_empty())
        .map(Value::from)
        .unwrap_or_else(|| current.get(own).cloned().unwrap_or(Value::Null))
}

fn empty(value: Option<&Value>) -> bool {
    matches!(value, None | Some(Value::Null)) || value.and_then(Value::as_str) == Some("")
}

/// Group an album's vehicles by how their crops look and settle on one identity
/// per car, written back beside (never over) what each frame's reader said.
/// Returns (cars, vehicles). Then re-picks the keepers, which are per car.
pub fn consolidate(d: &Desktop, job: i64, task: &Task) -> Result<(usize, usize)> {
    task.detail("Sorting vehicles into cars");
    let sql = format!(
        "SELECT d.id, d.cls, d.attributes, d.colour_hex, d.plate, d.number, d.embedding, i.id AS image_id, i.burst_key \
         FROM detections d JOIN images i ON i.id=d.image_id \
         WHERE i.job_id=? AND {ML_ELIGIBLE} AND COALESCE(d.region_type,'vehicle')='vehicle' AND COALESCE(i.copy_of,0)=0 \
         ORDER BY i.id, d.id"
    );
    let found = rows(&lock(&d.reader), &sql, [job])?;
    if found.is_empty() {
        return Ok((0, 0));
    }
    let mut attributes: HashMap<i64, Map<String, Value>> = HashMap::new();
    let mut looks = Vec::new();
    for row in &found {
        let id = row["id"].as_i64().unwrap_or_default();
        let mut parsed = attributes_of(row["attributes"].as_str());
        grouping::use_own_reading(&mut parsed);
        parsed.insert("colour_hex".into(), row["colour_hex"].clone());
        attributes.insert(id, parsed.clone());
        looks.push(grouping::LookRow {
            det_id: id,
            vector: row["embedding"]
                .as_str()
                .and_then(similarity::unpack)
                .map(|v| v.into_iter().map(f64::from).collect()),
            frame_index: row["image_id"].as_i64().unwrap_or_default(),
            burst: row["burst_key"].as_i64(),
            plate: row["plate"].as_str().map(str::to_owned),
            number: row["number"].as_str().map(str::to_owned).or_else(|| {
                parsed
                    .get("race_number")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            }),
            cls: row["cls"].as_str().map(str::to_owned),
        });
    }
    // The pipeline falls back to a cruder shape-and-colour measure when the look model
    // has not seen most of the album; there are no crop signatures here, so the
    // album has to be looked at first.
    let usable = looks.iter().filter(|l| l.vector.is_some()).count();
    if usable == 0 {
        return Err(format!(
            "Only 0 of {} vehicles have been looked at by the grouping model, too few to group. Install the model and group again.",
            looks.len()
        ));
    }
    let assignment = grouping::cluster_by_look(&looks, grouping::SAME_CAR);
    let mut members: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for look in &looks {
        if let Some(key) = assignment.get(&look.det_id) {
            members.entry(*key).or_default().push(look.det_id);
        }
    }

    // (detection, reading, grouping's own fields, key, size, agreement, sampled colour)
    let mut writes = Vec::new();
    for (key, ids) in &members {
        let group: Vec<_> = ids.iter().map(|i| attributes[i].clone()).collect();
        let agreed = grouping::consensus(&group);
        for id in ids {
            let mut current = attributes[id].clone();
            // What this frame's reader said is a measurement and is kept; the
            // group's answer goes alongside and everything downstream prefers it.
            grouping::remember_own_reading(&mut current);
            current.insert("group_make".into(), json!(agreed.make));
            current.insert("group_model".into(), json!(agreed.model));
            let make = agreed_or_own(&agreed.make, &current, "own_make");
            let model = agreed_or_own(&agreed.model, &current, "own_model");
            current.insert("make".into(), make);
            current.insert("model".into(), model);
            if agreed.colour.as_deref().is_some_and(|c| !c.is_empty()) {
                current.insert("colour".into(), json!(agreed.colour));
            }
            if agreed.plate.is_some() && empty(current.get("plate")) {
                current.insert("plate".into(), json!(agreed.plate));
                current.insert("plate_conf".into(), json!(0.0));
            }
            if agreed.race_number.is_some() && empty(current.get("race_number")) {
                current.insert("race_number".into(), json!(agreed.race_number));
            }
            if agreed.team.is_some() && empty(current.get("team")) {
                current.insert("team".into(), json!(agreed.team));
            }
            if agreed.driver.is_some() && empty(current.get("driver")) {
                current.insert("driver".into(), json!(agreed.driver));
            }
            if agreed.country.is_some() && empty(current.get("country")) {
                current.insert("country".into(), json!(agreed.country));
            }
            if !agreed.sponsors.is_empty() {
                current.insert("sponsors".into(), json!(agreed.sponsors));
            }
            if !agreed.livery_text.is_empty() {
                current.insert("livery_text".into(), json!(agreed.livery_text));
            }
            current.insert("group_disputed".into(), json!(agreed.disputed));
            current.insert("group_second_look".into(), json!(agreed.second_look));
            // Grouping's own fields, kept apart from the reading: they are the
            // pass's to rewrite on a hand-edited row, the reading is not.
            let grouping_fields = json!({
                "group_make": agreed.make,
                "group_model": agreed.model,
                "group_disputed": agreed.disputed,
                "group_second_look": agreed.second_look,
            })
            .to_string();
            writes.push((
                *id,
                Value::Object(current).to_string(),
                grouping_fields,
                *key,
                agreed.size as i64,
                (agreed.agreement * 1000.0).round() / 1000.0,
                agreed.colour_hex.clone(),
            ));
        }
    }
    let cfg = settings(d, job)?;
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    for (id, attrs, grouping_fields, key, size, agreement, hex) in &writes {
        // group_colour_hex, never colour_hex: the per-frame sample is a
        // measurement and a second regroup must not average averages.
        //
        // The grouping keys are this pass's own fields and are cut afresh every
        // run (`grouping::cluster_by_look` numbers its groups from 1). They are
        // written for every row, a hand-edited car too: a stale key left beside
        // a re-cut one puts two cars in one `(burst, group_key)` unit, or cuts a
        // car in two and invents a keeper.
        tx.execute(
            "UPDATE detections SET group_key=?,group_size=?,group_agreement=?,group_colour_hex=? WHERE id=?",
            params![key, size, agreement, hex, id],
        )
        .map_err(err)?;
        tx.execute(
            // The reading is different: once the photographer edited it by
            // hand it is not the album pass's to correct. It may inform the
            // consensus, never be overwritten by it.
            "UPDATE detections SET attributes=? WHERE id=? AND reviewed=0",
            params![attrs, id],
        )
        .map_err(err)?;
        tx.execute(
            // A hand-edited row still gets grouping's own fields refreshed,
            // merged into the reading it keeps: a stale `group_make` beside a
            // freshly cut key would name the wrong car. `json_patch` touches
            // only the keys named in the patch; anything the photographer
            // wrote stays exactly as it was, and unparsable attributes are
            // left alone rather than replaced.
            "UPDATE detections SET attributes=json_patch(COALESCE(NULLIF(attributes,''),'{}'),?)
                 WHERE id=? AND (attributes IS NULL OR attributes='' OR json_valid(attributes))",
            params![grouping_fields, id],
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    pick_of_pass(
        &db,
        job,
        &cfg.lanes(),
        cfg.use_quality_score,
        cfg.identify_decision,
        cfg.auto_pick_min_stars,
    )?;
    Ok((members.len(), looks.len()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;

    fn picks(lib: &Lib) -> Vec<i64> {
        let db = lib.db();
        let mut stmt = db
            .prepare("SELECT id FROM detections WHERE burst_pick=1 ORDER BY id")
            .unwrap();
        let ids = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        ids
    }

    #[test]
    fn the_sharpest_frame_of_each_pass_is_the_keeper_and_a_hand_star_beats_it() {
        let lib = Lib::new("pick");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        let g1 = lib.frame("4.jpg", Some(2));
        let g2 = lib.frame("5.jpg", Some(2));
        let none = lib.frame("6.jpg", None);
        let (a, b, c) = (
            lib.detection(f1, "vehicle", 0.90),
            lib.detection(f2, "vehicle", 0.97),
            lib.detection(f3, "vehicle", 0.97),
        );
        let (d1, d2) = (
            lib.detection(g1, "vehicle", 0.88),
            lib.detection(g2, "vehicle", 0.80),
        );
        lib.detection(none, "vehicle", 0.99);
        let out = lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            (
                out["passes"].as_i64(),
                out["picks"].as_i64(),
                out["considered"].as_i64()
            ),
            (Some(2), Some(2), Some(5)),
            "a frame with no burst has no pass"
        );
        assert_eq!(picks(&lib), vec![b, d1], "a tie goes to the earlier frame");
        let unpicked: Option<i64> = lib.one("SELECT burst_pick FROM detections WHERE id=?", [a]);
        assert_eq!(
            unpicked, None,
            "not a keeper is NULL, matching the recorded behaviour"
        );

        // A hand star outranks a better measure; a hand reject leaves the pass.
        lib.sql("UPDATE detections SET stars=3 WHERE id=?", [a]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![a, d1]);
        lib.sql("UPDATE detections SET rejected=1 WHERE id=?", [a]);
        lib.sql("UPDATE detections SET bystander=1 WHERE id=?", [d1]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![b, d2]);
        let _ = c;
        assert!(lib.run("pick_keepers", json!({"jobId": 999})).is_err());
        assert!(lib.task("Picking keepers")["detail"]
            .as_str()
            .unwrap()
            .contains("keepers"));
    }

    #[test]
    fn a_rating_tie_goes_to_the_sharper_subject_then_the_earlier_frame() {
        let lib = Lib::new("pick-tie");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        // Equal ratings: the stored sharpness has to rank them.
        let a = lib.detection(f1, "vehicle", 0.80);
        let b = lib.detection(f2, "vehicle", 0.80);
        let c = lib.detection(f3, "vehicle", 0.80);
        lib.sql("UPDATE detections SET sharpness=0.70 WHERE id=?", [a]);
        lib.sql("UPDATE detections SET sharpness=0.90 WHERE id=?", [b]);
        lib.sql("UPDATE detections SET sharpness=0.70 WHERE id=?", [c]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![b],
            "the sharper subject wins an exact rating tie, even on a later frame"
        );
        // With the sharpness equal too, the tie keeps the earlier frame.
        lib.sql("UPDATE detections SET sharpness=0.80 WHERE id=?", [b]);
        lib.sql("UPDATE detections SET sharpness=0.80 WHERE id=?", [a]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![a], "a full tie keeps the earlier frame");
    }

    fn place(lib: &Lib, det: i64, bbox: [f64; 4]) {
        lib.sql(
            "UPDATE detections SET x1=?,y1=?,x2=?,y2=? WHERE id=?",
            params![bbox[0], bbox[1], bbox[2], bbox[3], det],
        );
    }

    #[test]
    fn within_the_rating_band_the_larger_uncut_subject_wins() {
        let lib = Lib::new("pick-band");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        let small = lib.detection(f1, "vehicle", 0.80);
        let medium = lib.detection(f2, "vehicle", 0.80);
        let large = lib.detection(f3, "vehicle", 0.80);
        place(&lib, small, [2000.0, 1500.0, 3000.0, 2500.0]);
        place(&lib, medium, [1500.0, 1000.0, 3500.0, 3000.0]);
        place(&lib, large, [800.0, 600.0, 4500.0, 3400.0]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![large],
            "equal ratings: the largest subject the frame edge does not cut off"
        );
    }

    #[test]
    fn within_the_rating_band_an_uncut_subject_beats_a_bigger_cut_off_one() {
        let lib = Lib::new("pick-cut");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let cut = lib.detection(f1, "vehicle", 0.80);
        let uncut = lib.detection(f2, "vehicle", 0.79);
        place(&lib, cut, [0.0, 0.0, 4000.0, 3000.0]);
        place(&lib, uncut, [1000.0, 1000.0, 2500.0, 2500.0]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![uncut],
            "a subject cut off on two sides loses to a smaller one inside the frame"
        );
    }

    #[test]
    fn a_frame_whose_own_crop_reads_soft_loses_inside_its_rating_band() {
        let lib = Lib::new("pick-tile");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let blurred = lib.detection(f1, "vehicle", 0.86);
        let sharp = lib.detection(f2, "vehicle", 0.86);
        // Equal ratings, so the bigger subject would normally win.
        place(&lib, blurred, [400.0, 400.0, 4200.0, 3200.0]);
        place(&lib, sharp, [1500.0, 1200.0, 3600.0, 2900.0]);
        // The scan's own crop-tile score: `features[0]`.
        lib.sql(
            "UPDATE detections SET features=? WHERE id=?",
            params![json!([0.38, 0.1]).to_string(), blurred],
        );
        lib.sql(
            "UPDATE detections SET features=? WHERE id=?",
            params![json!([0.74, 0.5]).to_string(), sharp],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![sharp],
            "the blurred frame's own crop is far below the burst's best, so its bigger box must not keep it"
        );
        // Within 70% of the best, the tile score says nothing and size decides.
        lib.sql(
            "UPDATE detections SET features=? WHERE id=?",
            params![json!([0.70, 0.1]).to_string(), blurred],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![blurred],
            "a tile score inside the share is not a blur verdict"
        );
    }

    /// A candidate with the plainest possible everything, for the key-ladder
    /// tests: one frame, no cull, a mid rating, an average-sized subject.
    fn plain(frame: i64) -> Candidate {
        Candidate {
            frame,
            row: frame,
            on_frame: false,
            af_subject: false,
            by_hand: 0,
            culled: false,
            score: 0.80,
            sharpness: 0.80,
            quality: None,
            sides: 0,
            area: 0.20,
            band: RATING_BAND,
            bright: true,
            moment: 0,
            peak: false,
            framing: None,
            eyes: None,
            smile: None,
            buck: None,
            tile: None,
            soft: 1,
            taken: None,
            small: false,
            centre: None,
        }
    }

    fn everything() -> Ranking {
        Ranking {
            quality: true,
            framing: true,
            eyes: true,
            smile: true,
            buck: true,
            moments: false,
        }
    }

    fn with_moments() -> Ranking {
        Ranking {
            moments: true,
            ..everything()
        }
    }

    #[test]
    fn a_visible_moment_wins_a_tie_between_equally_sharp_frames() {
        let r = with_moments();
        let ordinary = plain(1);
        let kiss = Candidate {
            moment: 4,
            ..plain(2)
        };
        assert!(
            kiss.beats(&ordinary, &r),
            "the later frame wins on its moment"
        );
        assert!(!ordinary.beats(&kiss, &r));
        // A burst-peak pick breaks the tie the same way ...
        let peak = Candidate {
            peak: true,
            ..plain(3)
        };
        assert!(peak.beats(&ordinary, &r));
        // ... and a stronger moment beats a weaker one.
        let weak = Candidate {
            moment: 1,
            ..plain(4)
        };
        assert!(kiss.beats(&weak, &r));
        // With ranking off a moment counts for nothing: the earlier frame holds.
        let off = Ranking {
            moments: false,
            ..everything()
        };
        assert!(!kiss.beats(&ordinary, &off));
        assert!(!peak.beats(&ordinary, &off));
        assert_eq!(
            kiss.key(&off),
            Candidate {
                moment: 0,
                ..plain(2)
            }
            .key(&off)
        );
    }

    #[test]
    fn a_decider_off_album_ranks_no_stored_peak_or_moment() {
        let lanes = conrod_core::profile::Lanes::resolve(
            conrod_core::profile::ShootPreset::Motorsport,
            false,
            &conrod_core::profile::Overrides::default(),
        );
        assert!(lanes.moments_rank);
        // On: moments and peaks rank.
        assert!(moments_rank(&lanes, true));
        // The Decider off for the album: an old peak or moment must not
        // rescue a frame, so the burst falls back to sharpness.
        assert!(!moments_rank(&lanes, false));
        let off = Ranking {
            moments: false,
            ..everything()
        };
        let peak = Candidate {
            peak: true,
            ..plain(2)
        };
        assert!(!peak.beats(&plain(1), &off));
    }

    #[test]
    fn a_stored_burst_peak_picks_the_keeper_only_while_the_decision_stage_is_on() {
        let lib = Lib::new("pick-peak-decider");
        let (first, second) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let early = lib.detection(first, "vehicle", 0.90);
        let late = lib.detection(second, "vehicle", 0.90);
        for det in [early, late] {
            lib.sql("UPDATE detections SET sharpness=0.90 WHERE id=?", [det]);
        }
        // The Decider once judged this burst and named the later frame its peak.
        lib.sql(
            "UPDATE images SET moments=? WHERE id=?",
            rusqlite::params![
                json!({"backend": "decider", "readings": [], "strength": 0.9, "peak": 0.95})
                    .to_string(),
                second
            ],
        );
        let picks_now = || -> Vec<i64> {
            lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
            picks(&lib)
        };
        assert_eq!(
            picks_now(),
            vec![late],
            "the stored peak ranks while the stage is on"
        );
        // Switch the Decider off for the album: the old peak no longer
        // rescues a frame, and the equal pair falls back to the earlier one.
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"identify_decision": false}}),
        )
        .unwrap();
        assert_eq!(
            picks_now(),
            vec![early],
            "the stored peak is ignored with the stage off"
        );
    }

    #[test]
    fn the_moment_lane_leaves_frames_alone_when_the_judge_cannot_answer() {
        let lib = Lib::new("moments");
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {
                "scan_profile": "wedding",
                "use_vlm": false,
            }}),
        )
        .unwrap();
        let frame = lib.frame("1.jpg", Some(1));
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [frame]);
        let cfg = settings(lib.d(), lib.job).unwrap();
        assert!(cfg.lanes().moments_detect && cfg.lanes().moments_rank);
        let task = lib.d().hub.start("moments", 0);
        let stop = AtomicBool::new(false);
        let judged = crate::moments::run(
            lib.d(),
            lib.job,
            &stop,
            &task,
            &cfg,
            &cfg.lanes(),
            "keepers",
            false,
        )
        .unwrap();
        assert_eq!(
            judged, 0,
            "no moment service and the car reader off: no moment, no error"
        );
        let stored: Option<String> = lib.one("SELECT moments FROM images WHERE id=?", [frame]);
        assert!(stored.is_none());
        // Switched off, the lane does not even try.
        lib.run(
            "set_feature",
            json!({"jobId": lib.job, "feature": "moments_detect", "value": false}),
        )
        .unwrap();
        let cfg = settings(lib.d(), lib.job).unwrap();
        assert!(!cfg.lanes().moments_detect && !cfg.lanes().moments_rank);
        assert_eq!(
            crate::moments::run(
                lib.d(),
                lib.job,
                &stop,
                &task,
                &cfg,
                &cfg.lanes(),
                "keepers",
                false,
            )
            .unwrap(),
            0
        );
    }

    #[test]
    fn a_moment_never_lifts_a_frame_over_a_sharper_one_and_never_demotes_a_sharp_one() {
        let r = with_moments();
        let sharp = Candidate {
            score: 0.95,
            sharpness: 0.95,
            ..plain(1)
        };
        let softer_moment = Candidate {
            moment: 4,
            peak: true,
            score: 0.80,
            ..plain(2)
        };
        assert!(
            sharp.beats(&softer_moment, &r),
            "sharper wins despite the moment"
        );
        assert!(!softer_moment.beats(&sharp, &r));
        // The same order with moments off: a moment elsewhere changed nothing.
        let off = Ranking {
            moments: false,
            ..everything()
        };
        assert!(sharp.beats(&softer_moment, &off));
        // A sharp frame is not demoted by *having* no moment while its neighbour in the
        // same band does: it only loses that tie, not its band.
        let same_band = Candidate {
            score: 0.955,
            sharpness: 0.955,
            moment: 3,
            ..plain(2)
        };
        assert_eq!(sharp.key(&r).rating_band, same_band.key(&r).rating_band);
        assert!(same_band.beats(&sharp, &r));
    }

    #[test]
    fn a_moment_never_rescues_an_unsharp_or_culled_frame() {
        let r = with_moments();
        let early = Candidate {
            score: 0.30,
            sharpness: 0.30,
            ..plain(1)
        };
        let blurred = Candidate {
            score: 0.30,
            sharpness: 0.30,
            moment: 4,
            peak: true,
            ..plain(2)
        };
        assert_eq!(blurred.key(&r).moment, 0);
        assert_eq!(blurred.key(&r).peak, 0);
        assert!(
            !blurred.beats(&early, &r),
            "no rescue past the sharpness gate"
        );
        let culled_early = Candidate {
            culled: true,
            ..plain(1)
        };
        let culled = Candidate {
            culled: true,
            moment: 4,
            ..plain(2)
        };
        assert_eq!(culled.key(&r).moment, 0);
        assert!(
            !culled.beats(&culled_early, &r),
            "no rescue of a culled frame"
        );
        // A culled frame with a moment still loses to an unculled one without.
        assert!(plain(3).beats(&culled, &r));
    }

    #[test]
    fn the_moment_signal_follows_the_album_lanes_and_threshold() {
        use conrod_core::profile::{Feature, Lanes, Overrides, ShootPreset};
        let sure = r#"{"backend":"decider","readings":[{"tag":"first_kiss","p":0.95,"calibrated":true}],"strength":1.0}"#;
        let maybe =
            r#"{"backend":"decider","readings":[{"tag":"first_kiss","p":0.7,"calibrated":true}]}"#;
        let wedding = Lanes::defaults(ShootPreset::Wedding);
        assert_eq!(moment_signal(Some(sure), &wedding), (4, false));
        assert_eq!(
            moment_signal(Some(maybe), &wedding),
            (0, false),
            "a maybe never ranks"
        );
        assert_eq!(moment_signal(None, &wedding), (0, false));
        assert_eq!(moment_signal(Some("junk"), &wedding), (0, false));
        let mut lower = wedding.clone();
        lower.moments_threshold = 0.6;
        assert_eq!(
            moment_signal(Some(maybe), &lower).0,
            conrod_core::moments::bucket(1.0)
        );
        // Detecting off: nothing to rank on; another preset's tag lifts nothing.
        let mut o = Overrides::default();
        o.set(Feature::MomentsDetect, Some(false));
        let off = Lanes::resolve(ShootPreset::Wedding, false, &o);
        assert_eq!(moment_signal(Some(sure), &off), (0, false));
        assert_eq!(
            moment_signal(Some(sure), &Lanes::defaults(ShootPreset::MotorsportTrack)),
            (0, false)
        );
        let peak = r#"{"backend":"decider","readings":[],"peak":0.8}"#;
        assert_eq!(moment_signal(Some(peak), &wedding), (0, true));
    }

    #[test]
    fn the_keeper_order_does_not_depend_on_the_order_the_rows_arrive_in() {
        let r = everything();
        // Framing 0.50, 0.56 and 0.63. Each neighbouring pair is inside the old
        // 0.10 pairwise margin, which made that comparison non-transitive: the
        // fold kept whichever frame it met first in the middle of the trio. As
        // buckets (0.10 wide) the top two are 5, 5, 6, so 0.63 is the best
        // candidate whatever order the rows come in.
        let candidates: Vec<Candidate> = [0.50, 0.56, 0.63]
            .into_iter()
            .enumerate()
            .map(|(i, framing)| Candidate {
                framing: Some(framing),
                ..plain(i as i64 + 1)
            })
            .collect();
        let fold = |order: &[&Candidate]| -> i64 {
            let mut held = order[0];
            for &candidate in &order[1..] {
                if candidate.beats(held, &r) {
                    held = candidate;
                }
            }
            held.frame
        };
        let [a, b, c] = [&candidates[0], &candidates[1], &candidates[2]];
        assert_eq!(fold(&[a, b, c]), c.frame);
        assert_eq!(fold(&[c, b, a]), c.frame);
        assert_eq!(fold(&[b, a, c]), c.frame, "the middle frame stays behind");
        assert_eq!(fold(&[b, c, a]), c.frame);
    }

    #[test]
    fn the_key_ladder_is_a_total_order() {
        let r = everything();
        let mut candidates = vec![
            plain(1),
            Candidate {
                score: 0.86,
                ..plain(2)
            },
            Candidate {
                framing: Some(0.20),
                ..plain(3)
            },
            Candidate {
                framing: Some(0.90),
                eyes: Some(0.90),
                smile: Some(0.90),
                ..plain(4)
            },
            Candidate {
                culled: true,
                score: 0.99,
                ..plain(5)
            },
            Candidate {
                sides: 2,
                area: 0.90,
                ..plain(6)
            },
            Candidate {
                by_hand: 3,
                ..plain(7)
            },
            Candidate {
                area: 0.21,
                sharpness: 0.60,
                ..plain(8)
            },
        ];
        // The exact rating a key is compared by: the quiet key override the
        // fold uses (both sides get the wider band).
        let key = |a: &Candidate, b: &Candidate| -> Key {
            let mut k = a.key(&r);
            k.rating_band = bucket(Some(a.score), a.band.max(b.band));
            k
        };
        // Totality and antisymmetry: no pair is both better and worse, and an
        // unequal pair always has exactly one direction.
        for a in &candidates {
            for b in &candidates {
                let ab = a.beats(b, &r);
                let ba = b.beats(a, &r);
                assert!(!(ab && ba), "{:?} beats both ways", (a.frame, b.frame));
                assert_eq!(ab, key(a, b) > key(b, a));
                assert_eq!(
                    ab || ba,
                    key(a, b) != key(b, a),
                    "an unequal pair must have a direction ({}, {})",
                    a.frame,
                    b.frame
                );
            }
        }
        // Transitivity: the fold can never depend on which frame it held first.
        for a in &candidates {
            for b in &candidates {
                for c in &candidates {
                    if a.beats(b, &r) && b.beats(c, &r) {
                        assert!(
                            a.beats(c, &r),
                            "{} > {} > {} but not >",
                            a.frame,
                            b.frame,
                            c.frame
                        );
                    }
                }
            }
        }
        // No key is dead: a stable sort of the set is the fold's answer.
        candidates.sort_by(|a, b| key(b, a).cmp(&key(a, b)));
    }

    #[test]
    fn within_the_rating_band_the_more_open_eyes_win() {
        let r = everything();
        let open = Candidate {
            eyes: Some(0.70),
            ..plain(2)
        };
        let narrow_eyed = Candidate {
            eyes: Some(0.30),
            ..plain(1)
        };
        assert!(
            open.beats(&narrow_eyed, &r) && !narrow_eyed.beats(&open, &r),
            "the more open eyes win a same-size, same-rating frame"
        );
        // A missing measurement is not evidence of open eyes: it ranks below a
        // measured low value, and equal to another missing one.
        let unmeasured = plain(3);
        assert!(narrow_eyed.beats(&unmeasured, &r));
        assert!(!unmeasured.beats(&narrow_eyed, &r));
        assert!(!plain(4).beats(&unmeasured, &r), "two unknowns tie");
    }

    #[test]
    fn a_rating_clearly_above_the_band_beats_a_bigger_subject() {
        let lib = Lib::new("pick-sharp");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let sharp = lib.detection(f1, "vehicle", 0.90);
        let big = lib.detection(f2, "vehicle", 0.80);
        place(&lib, sharp, [2000.0, 1500.0, 3000.0, 2500.0]);
        place(&lib, big, [500.0, 500.0, 5000.0, 3500.0]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![sharp],
            "a frame sharper than the band keeps the pick over a bigger subject"
        );
    }

    #[test]
    fn two_cars_in_one_burst_each_keep_a_frame_and_only_the_rated_kind_competes() {
        let lib = Lib::new("pick-groups");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let (car_a1, car_b1) = (
            lib.detection(f1, "vehicle", 0.95),
            lib.detection(f1, "vehicle", 0.80),
        );
        let (car_a2, car_b2) = (
            lib.detection(f2, "vehicle", 0.86),
            lib.detection(f2, "vehicle", 0.90),
        );
        // A face in the frame does not compete with the cars under Motorsport.
        let face = lib.detection(f1, "face", 0.99);
        for (det, group) in [(car_a1, 1), (car_a2, 1), (car_b1, 2), (car_b2, 2)] {
            lib.sql(
                "UPDATE detections SET group_key=? WHERE id=?",
                params![group, det],
            );
        }
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![car_a1, car_b2]);
        assert!(!picks(&lib).contains(&face));
    }

    fn look(lib: &Lib, det: i64, vector: [f32; 3]) {
        lib.sql(
            "UPDATE detections SET embedding=? WHERE id=?",
            params![similarity::pack(&vector), det],
        );
    }

    #[test]
    fn group_sorts_vehicles_into_cars_and_keeps_each_readers_own_answer() {
        let lib = Lib::new("group");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        let (a1, a2) = (
            lib.detection(f1, "vehicle", 0.9),
            lib.detection(f2, "vehicle", 0.8),
        );
        let other = lib.detection(f3, "vehicle", 0.82);
        look(&lib, a1, [1.0, 0.0, 0.0]);
        look(&lib, a2, [0.99, 0.14, 0.0]);
        look(&lib, other, [0.0, 1.0, 0.0]);
        lib.sql(
            "UPDATE detections SET attributes=? WHERE id=?",
            params![json!({"make": "Ford", "model": "Focus"}).to_string(), a1],
        );
        lib.sql(
            "UPDATE detections SET attributes=? WHERE id=?",
            params![
                json!({"make": "Ford", "model": "Focus", "team": "Falcon"}).to_string(),
                a2
            ],
        );
        // A hand-rejected vehicle is not grouped at all.
        let gone = lib.detection(f3, "vehicle", 0.4);
        lib.sql("UPDATE detections SET rejected=1 WHERE id=?", [gone]);

        let started = lib.run("group", json!({"jobId": lib.job})).unwrap();
        assert!(started["operation"]
            .as_str()
            .unwrap()
            .starts_with("Grouping vehicles"));
        lib.wait_idle();

        let key = |det: i64| -> Option<i64> {
            lib.one("SELECT group_key FROM detections WHERE id=?", [det])
        };
        assert!(
            key(a1).is_some() && key(a1) == key(a2),
            "one car in two frames"
        );
        assert_ne!(key(other), key(a1));
        assert_eq!(key(gone), None);
        let size: i64 = lib.one("SELECT group_size FROM detections WHERE id=?", [a1]);
        assert_eq!(size, 2);
        let raw: String = lib.one("SELECT attributes FROM detections WHERE id=?", [a1]);
        let attrs: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(attrs["group_make"], "Ford");
        assert_eq!(attrs["own_make"], "Ford");
        assert_eq!(
            attrs["team"], "Falcon",
            "a team one frame saw is shared by the group"
        );
        assert_eq!(lib.task("Grouping vehicles")["state"], "done");
        assert!(lib.task("Grouping vehicles")["detail"]
            .as_str()
            .unwrap()
            .contains("2 cars from 3 vehicles"));
        // Grouping re-picked: one keeper per car.
        assert_eq!(picks(&lib), vec![a1, other]);
    }

    #[test]
    fn group_never_overwrites_a_reading_the_photographer_reviewed() {
        let lib = Lib::new("group-reviewed");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let (typed, read) = (
            lib.detection(f1, "vehicle", 0.9),
            lib.detection(f2, "vehicle", 0.8),
        );
        look(&lib, typed, [1.0, 0.0, 0.0]);
        look(&lib, read, [0.99, 0.14, 0.0]);
        // The photographer typed this one by hand: the album pass may read it
        // into the consensus, never write over it.
        lib.sql(
            "UPDATE detections SET attributes=?,reviewed=1 WHERE id=?",
            params![
                json!({"make": "Hand", "model": "Typed", "race_number": "007"}).to_string(),
                typed
            ],
        );
        lib.sql(
            "UPDATE detections SET attributes=? WHERE id=?",
            params![json!({"make": "Ford", "model": "Focus"}).to_string(), read],
        );
        lib.run("group", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let raw: String = lib.one("SELECT attributes FROM detections WHERE id=?", [typed]);
        let attrs: Value = serde_json::from_str(&raw).unwrap();
        assert_eq!(attrs["make"], "Hand");
        assert_eq!(attrs["model"], "Typed");
        assert_eq!(attrs["race_number"], "007");
        assert!(
            attrs.get("group_make").is_some(),
            "grouping's own fields are still refreshed on a hand-edited row: {attrs}"
        );
        let key: Option<i64> = lib.one("SELECT group_key FROM detections WHERE id=?", [typed]);
        let read_key: Option<i64> = lib.one("SELECT group_key FROM detections WHERE id=?", [read]);
        assert!(
            key.is_some() && key == read_key,
            "the keys are re-cut for every row: a reviewed car still belongs to its car"
        );
        let size: i64 = lib.one("SELECT group_size FROM detections WHERE id=?", [typed]);
        assert_eq!(size, 2, "one car in two frames, the reviewed one included");
        let read_attrs: Value = serde_json::from_str(
            &lib.one::<String>("SELECT attributes FROM detections WHERE id=?", [read]),
        )
        .unwrap();
        assert_eq!(
            read_attrs["group_make"], "Hand",
            "a reviewed reading still informs the consensus, it is only never overwritten"
        );
    }

    #[test]
    fn editing_a_car_then_regrouping_recuts_its_key_and_keeps_its_reading() {
        let lib = Lib::new("group-edited");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        let (other1, other2) = (
            lib.detection(f1, "vehicle", 0.8),
            lib.detection(f2, "vehicle", 0.7),
        );
        // The car whose key will go stale is the last frame, so its first key
        // is cut late and differs from the car it joins on the second run.
        let car = lib.detection(f3, "vehicle", 0.9);
        look(&lib, other1, [0.0, 1.0, 0.0]);
        look(&lib, other2, [0.1, 0.99, 0.0]);
        look(&lib, car, [1.0, 0.0, 0.0]);
        for (det, make) in [(car, "Ford"), (other1, "Vauxhall"), (other2, "Vauxhall")] {
            lib.sql(
                "UPDATE detections SET attributes=? WHERE id=?",
                params![json!({"make": make}).to_string(), det],
            );
        }
        lib.run("group", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let key = |det: i64| -> Option<i64> {
            lib.one("SELECT group_key FROM detections WHERE id=?", [det])
        };
        assert_ne!(key(car), key(other1), "a Ford is not the Vauxhall");

        // The photographer edits the car by hand, and the pictures show it is
        // in fact one of the other car's frames after all.
        lib.run(
            "edit_detection",
            json!({"detectionId": car, "make": "Hand"}),
        )
        .unwrap();
        look(&lib, car, [0.05, 0.999, 0.0]);
        lib.run("group", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();

        assert_eq!(
            key(car),
            key(other1),
            "the hand-edited car's key is re-cut with the car it joined"
        );
        assert_eq!(key(car), key(other2));
        let size: i64 = lib.one("SELECT group_size FROM detections WHERE id=?", [car]);
        assert_eq!(size, 3, "one car in three frames");
        // The reading the photographer settled on is untouched; grouping's own
        // fields are refreshed so the row names the car it is really in.
        let attrs: Value = serde_json::from_str(
            &lib.one::<String>("SELECT attributes FROM detections WHERE id=?", [car]),
        )
        .unwrap();
        assert_eq!(attrs["make"], "Hand", "the hand reading stays: {attrs}");
        assert_eq!(
            attrs["group_make"], "Vauxhall",
            "the group's answer is fresh: {attrs}"
        );
        // One keeper for the one car: the stale key cannot add a second unit.
        let picked = picks(&lib);
        assert_eq!(
            picked.len(),
            1,
            "one keeper for one car, not one per stale key: {picked:?}"
        );
    }

    #[test]
    fn group_keeps_apart_crops_alike_only_below_the_same_car_threshold() {
        // Job 39 of the real library: at 0.8 an earlier threshold merged cars that the recorded 0.90 keeps apart.
        let lib = Lib::new("group-threshold");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        let (a, b, c) = (
            lib.detection(f1, "vehicle", 0.9),
            lib.detection(f2, "vehicle", 0.8),
            lib.detection(f3, "vehicle", 0.7),
        );
        look(&lib, a, [1.0, 0.0, 0.0]);
        look(&lib, b, [0.85, 0.526_782_7, 0.0]); // cosine 0.85 with `a`: a different car
        look(&lib, c, [0.95, -0.312_249_9, 0.0]); // cosine 0.95 with `a` (and far from `b`): the same car
        lib.run("group", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let key = |det: i64| -> Option<i64> {
            lib.one("SELECT group_key FROM detections WHERE id=?", [det])
        };
        assert_eq!(key(a), key(c), "0.95 alike is one car");
        assert_ne!(
            key(a),
            key(b),
            "0.85 alike is two cars at the recorded threshold of 0.90"
        );
    }

    #[test]
    fn group_says_so_when_the_album_has_not_been_looked_at() {
        let lib = Lib::new("group-blind");
        let f = lib.frame("1.jpg", Some(1));
        lib.detection(f, "vehicle", 0.9);
        lib.detection(f, "vehicle", 0.9);
        lib.run("group", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let task = lib.task("Grouping vehicles");
        assert_eq!(task["state"], "failed");
        assert!(task["error"].as_str().unwrap().contains("Only 0 of 2"));
        assert!(lib.run("group", json!({"jobId": 4242})).is_err());
    }

    #[test]
    fn including_people_saves_the_flag_and_rates_a_frame_by_its_main_subject() {
        let lib = Lib::new("people");
        let frame = lib.frame("1.jpg", Some(1));
        let car = lib.detection(frame, "vehicle", 0.9);
        let person = lib.detection(frame, "person", 0.5);
        let face = lib.detection(frame, "face", 0.85);
        // Already prepared for naming, so no model or photo is needed.
        lib.sql("UPDATE detections SET embedding='x' WHERE id=?", [face]);
        // The person fills more of the frame than the car.
        lib.sql("UPDATE detections SET x2=1500 WHERE id=?", [car]);
        let include = |value: bool| {
            let out = lib
                .run(
                    "set_include_people",
                    json!({"jobId": lib.job, "value": value}),
                )
                .unwrap();
            lib.wait_idle();
            out
        };

        let on = include(true);
        assert_eq!(on["settings"]["include_people"], true);
        assert!(on["operation"]
            .as_str()
            .unwrap()
            .starts_with("Finding people"));
        assert_eq!(lib.task("Finding people")["state"], "done");
        assert!(settings(lib.d(), lib.job).unwrap().include_people);
        let jobs = lib.run("jobs", json!({})).unwrap();
        assert_eq!(jobs[0]["include_people"], true);
        assert_eq!(jobs[0]["scan_profile"], "motorsport");
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [frame]);
        assert_eq!(rating, 0.85, "a person as main subject: the face decides");
        assert_eq!(picks(&lib).len(), 1);

        // The car as main subject: the vehicle decides again.
        lib.sql("UPDATE detections SET x2=5000 WHERE id=?", [car]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![car]);

        let off = include(false);
        assert_eq!(off["settings"]["include_people"], false);
        assert!(off["operation"].is_null(), "turning off launches nothing");
        assert!(!settings(lib.d(), lib.job).unwrap().include_people);
        let kept: i64 = lib.one("SELECT count(*) FROM detections WHERE id=?", [person]);
        assert_eq!(kept, 1, "people are hidden, not deleted");
        assert!(lib
            .run("set_include_people", json!({"jobId": 4242, "value": true}))
            .is_err());
    }

    #[test]
    fn a_feature_switch_is_saved_and_the_frame_is_rated_without_the_switched_off_kind() {
        let lib = Lib::new("feature");
        // Portraits are off by default; the override brings its policy back
        // for this test of the face switch.
        crate::lock(&lib.d().settings)
            .preset_overrides
            .insert("portrait".into(), true);
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"scan_profile": "portrait"}}),
        )
        .unwrap();
        let frame = lib.frame("1.jpg", Some(1));
        let person = lib.detection(frame, "person", 0.7);
        let face = lib.detection(frame, "face", 0.95);
        lib.sql("UPDATE detections SET embedding='x' WHERE id=?", [face]);
        let rate = || -> f64 { lib.one("SELECT rating FROM images WHERE id=?", [frame]) };
        let set = |feature: &str, value: Value| {
            let out = lib
                .run(
                    "set_feature",
                    json!({"jobId": lib.job, "feature": feature, "value": value}),
                )
                .unwrap();
            lib.wait_idle();
            out
        };

        // Portrait defaults: the face decides.
        let same = set("faces", json!(true));
        assert!(same["operation"].is_null(), "faces were already on");
        assert_eq!(rate(), 0.95);
        assert_eq!(same["settings"]["overrides"]["faces"], true);

        // Faces off: no face pass, no stale face score; the person decides.
        let off = set("faces", json!(false));
        assert_eq!(off["lanes"]["detects"][2]["on"], false);
        assert_eq!(off["lanes"]["detects"][2]["overridden"], true);
        assert!(!settings(lib.d(), lib.job).unwrap().lanes().faces);
        assert_eq!(
            rate(),
            0.7,
            "the face is hidden, the person rates the frame"
        );
        let kept: i64 = lib.one("SELECT count(*) FROM detections WHERE id=?", [face]);
        assert_eq!(kept, 1, "hidden, not deleted");

        // Everything off falls back to the whole frame, without a crash.
        set("people", json!(false));
        set("animals", json!(false));
        let _ = rate();

        // Back to the preset's default.
        let back = set("faces", Value::Null);
        assert!(back["settings"]["overrides"].get("faces").is_none());
        assert!(settings(lib.d(), lib.job).unwrap().lanes().faces);
        assert_eq!(back["needsRescan"], false);
        let _ = person;

        // Turning a detector the scan never asked for on needs a rescan.
        let on = set("vehicles", json!(true));
        assert_eq!(on["needsRescan"], true);

        assert!(lib
            .run(
                "set_feature",
                json!({"jobId": lib.job, "feature": "bogus", "value": true})
            )
            .is_err());
        assert!(lib
            .run(
                "set_feature",
                json!({"jobId": 4242, "feature": "faces", "value": true})
            )
            .is_err());
    }

    /// The frame-level keepers: frames with no subject to mark.
    fn frame_picks(lib: &Lib) -> Vec<i64> {
        let db = lib.db();
        let mut stmt = db
            .prepare("SELECT id FROM images WHERE burst_pick=1 ORDER BY id")
            .unwrap();
        let ids = stmt
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        ids
    }

    #[test]
    fn a_pass_of_frames_the_detector_found_nothing_in_keeps_its_best_rated_frame() {
        let lib = Lib::new("pick-blind");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        for (image, rating) in [(f1, 0.4), (f2, 0.9), (f3, 0.7)] {
            lib.sql(
                "UPDATE images SET rating=? WHERE id=?",
                params![rating, image],
            );
        }
        let out = lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            (out["passes"].as_i64(), out["picks"].as_i64()),
            (Some(1), Some(1)),
            "a pass without subjects still gets exactly one keeper"
        );
        assert_eq!(
            frame_picks(&lib),
            vec![f2],
            "the frame's own rating decides"
        );
        assert!(picks(&lib).is_empty(), "there is no subject to mark");
        // The review grid carries that pick on the frame the UI already reads.
        let review = lib.run("review", json!({"jobId": lib.job})).unwrap();
        let picked: Vec<i64> = review["frames"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|f| f["burst_pick"].as_i64() == Some(1))
            .filter_map(|f| f["id"].as_i64())
            .collect();
        assert_eq!(picked, vec![f2]);
    }

    #[test]
    fn a_mixed_pass_keeps_the_rated_subject_grouped_or_not() {
        let lib = Lib::new("pick-mixed");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        let (a, c) = (
            lib.detection(f1, "vehicle", 0.8),
            lib.detection(f3, "vehicle", 0.5),
        );
        lib.sql("UPDATE images SET rating=0.9 WHERE id=?", [f2]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![a],
            "before grouping the whole burst is one unit, and the subject that clears the bar wins over the frame with none"
        );
        assert!(frame_picks(&lib).is_empty());
        // Grouping puts the subject-less frame in a unit of its own, and it
        // still gets no second keeper beside the car's.
        lib.sql(
            "UPDATE detections SET group_key=7 WHERE id IN(?,?)",
            params![a, c],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![a]);
        assert!(frame_picks(&lib).is_empty());
    }

    #[test]
    fn a_rated_subject_beats_a_sharper_looking_frame_with_no_subject() {
        let lib = Lib::new("pick-subject");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let car = lib.detection(f1, "vehicle", 0.94);
        lib.sql("UPDATE images SET rating=1.0 WHERE id=?", [f2]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![car],
            "the detected subject wins although the missed frame measures sharper"
        );
        assert_eq!(
            frame_picks(&lib),
            Vec::<i64>::new(),
            "the frame with no subject is not a second keeper"
        );
    }

    #[test]
    fn a_frame_with_no_subject_still_wins_over_soft_subjects() {
        let lib = Lib::new("pick-soft-subject");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let _soft = lib.detection(f1, "vehicle", 0.60);
        lib.sql("UPDATE images SET rating=0.95 WHERE id=?", [f2]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(frame_picks(&lib), vec![f2]);
        assert_eq!(
            picks(&lib),
            Vec::<i64>::new(),
            "a subject below the bar leaves the missed frame the keeper"
        );
    }

    #[test]
    fn a_low_hand_star_does_not_cancel_the_keeper() {
        let lib = Lib::new("pick-low-star");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let soft = lib.detection(f1, "vehicle", 0.60);
        let sharp = lib.detection(f2, "vehicle", 0.95);
        lib.sql("UPDATE detections SET stars=2 WHERE id=?", [soft]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![sharp],
            "the starred-but-soft frame never hides the bar-clearing one"
        );
    }

    #[test]
    fn a_missed_frame_gets_no_second_pick_beside_a_grouped_car() {
        let lib = Lib::new("pick-missed-grouped");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let car = lib.detection(f1, "vehicle", 0.94);
        lib.sql("UPDATE detections SET group_key=7 WHERE id=?", [car]);
        lib.sql("UPDATE images SET rating=1.0 WHERE id=?", [f2]);
        let out = lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![car], "the car's frame is the one keeper");
        assert_eq!(frame_picks(&lib), Vec::<i64>::new());
        assert_eq!(out["passes"].as_i64(), Some(1));
    }

    #[test]
    fn a_culled_frame_loses_to_an_unculled_one_and_a_pass_with_nothing_worth_keeping_picks_nothing()
    {
        let lib = Lib::new("pick-cull");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let (f3, f4) = (lib.frame("3.jpg", Some(2)), lib.frame("4.jpg", Some(2)));
        let clean = lib.detection(f1, "vehicle", 0.80);
        let blurred = lib.detection(f2, "vehicle", 0.90);
        lib.sql(
            "UPDATE detections SET cull_reason='too blurred' WHERE id=?",
            [blurred],
        );
        // Nothing in the second pass can be kept: both are soft, and the hand
        // star is the only thing that can save one -- here it is absent.
        let closed = lib.detection(f3, "vehicle", 0.66);
        lib.sql(
            "UPDATE detections SET cull_reason='eyes closed' WHERE id=?",
            [closed],
        );
        let starred = lib.detection(f4, "vehicle", 0.66);
        lib.sql("UPDATE detections SET stars=1 WHERE id=?", [starred]);
        let out = lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![clean],
            "a cull loses to an unculled frame, and a soft pass has no keeper at all"
        );
        assert_eq!(out["unpicked"].as_i64(), Some(1));
    }

    #[test]
    fn a_pass_of_all_soft_frames_has_no_keeper_until_a_hand_star_says_otherwise() {
        let lib = Lib::new("pick-soft");
        let (f1, f2, f3) = (
            lib.frame("1.jpg", Some(1)),
            lib.frame("2.jpg", Some(1)),
            lib.frame("3.jpg", Some(1)),
        );
        // Three pans in one burst, all two stars: exactly the set that used to
        // get the least-bad frame proposed as its keeper.
        let a = lib.detection(f1, "vehicle", 0.66);
        let b = lib.detection(f2, "vehicle", 0.67);
        lib.detection(f3, "vehicle", 0.64);
        let out = lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(out["passes"].as_i64(), Some(1));
        assert_eq!(out["picks"].as_i64(), Some(0), "no keeper is the answer");
        assert_eq!(out["unpicked"].as_i64(), Some(1));
        assert_eq!(picks(&lib), Vec::<i64>::new());

        // A hand star of three is the photographer's own word and wins the pass.
        lib.sql("UPDATE detections SET stars=3 WHERE id=?", [a]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![a]);
        let _ = b;
    }

    #[test]
    fn a_dark_frame_loses_the_pass_except_where_the_preset_shoots_in_the_dark() {
        for (preset, dark_wins) in [("motorsport", false), ("concert", true)] {
            let lib = Lib::new(&format!("dark-{preset}"));
            lib.sql(
                "UPDATE jobs SET settings_json=? WHERE id=?",
                rusqlite::params![json!({"scan_profile": preset}).to_string(), lib.job],
            );
            let dim = lib.frame("1.jpg", Some(1));
            let lit = lib.frame("2.jpg", Some(1));
            let (dim_det, lit_det) = (
                lib.detection(dim, "vehicle", 0.90),
                lib.detection(lit, "vehicle", 0.90),
            );
            // Same rating and box: only the exposure tells them apart, and the
            // dark frame is the earlier one so a full tie would keep it.
            lib.sql(
                "UPDATE images SET dark_frame=1, exposure_verdict='dark' WHERE id=?",
                [dim],
            );
            lib.sql(
                "UPDATE images SET dark_frame=0, exposure_verdict='ok' WHERE id=?",
                [lit],
            );
            lib.sql("UPDATE detections SET sharpness=0.95 WHERE id=?", [dim_det]);
            lib.sql("UPDATE detections SET sharpness=0.90 WHERE id=?", [lit_det]);
            pick_keepers(lib.d(), lib.job).unwrap();
            assert_eq!(
                picks(&lib),
                vec![if dark_wins { dim_det } else { lit_det }],
                "{preset}"
            );
        }
    }

    #[test]
    fn a_portrait_keeps_the_frame_whose_eyes_are_open_and_sharper() {
        let lib = Lib::new("pick-eyes");
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let blink = lib.detection(f1, "eye", 0.98);
        let shut = lib.detection(f1, "face", 0.90);
        let open = lib.detection(f2, "eye", 0.94);
        lib.sql(
            "UPDATE detections SET cull_reason='eyes closed', x1=800, y1=800, x2=3200, y2=2400 WHERE id=?",
            [shut],
        );
        // The frames' own ratings, as a portrait scan stores them (the softer
        // eye of the face).
        lib.sql("UPDATE images SET rating=0.98 WHERE id=?", [f1]);
        lib.sql("UPDATE images SET rating=0.94 WHERE id=?", [f2]);
        lib.sql(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            params![json!({"scan_profile": "portrait"}).to_string(), lib.job],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![open],
            "a shut eye never wins a pass, however sharp its lid"
        );
        // Both open: the sharper portrait wins although the other's box is
        // larger and the two sit inside the coarse vehicle band.
        lib.sql("UPDATE detections SET cull_reason='' WHERE id=?", [shut]);
        lib.sql("UPDATE detections SET x2=5000, y2=4000 WHERE id=?", [open]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![blink],
            "a rating gap the vehicle band would swallow still decides a face"
        );
    }

    #[test]
    fn faces_of_one_person_share_a_group_and_older_vectors_are_left_out() {
        let lib = Lib::new("people-sface");
        let toward = |i: usize, j: usize, lean: f32| {
            let mut v = vec![0f32; IDENTITY_DIM];
            v[i] = 1.0;
            v[j] += lean;
            let n = v.iter().map(|x| x * x).sum::<f32>().sqrt();
            v.into_iter().map(|x| x / n).collect::<Vec<_>>()
        };
        let frame = lib.frame("a.cr3", Some(1));
        let face = |v: &[f32]| {
            let id = lib.detection(frame, "face", 0.9);
            lib.sql(
                "UPDATE detections SET embedding=? WHERE id=?",
                params![similarity::pack(v), id],
            );
            id
        };
        let alex = face(&toward(0, 1, 0.0));
        let alex_again = face(&toward(0, 1, 0.5));
        let sam = face(&toward(5, 6, 0.0));
        let dino = face(&[0.5; 384]);
        cluster_people(lib.d(), lib.job).unwrap();
        let key = |id: i64| -> Option<i64> {
            lib.one("SELECT group_key FROM detections WHERE id=?", [id])
        };
        assert_eq!(key(alex), Some(alex));
        assert_eq!(key(alex_again), Some(alex));
        assert_eq!(key(sam), Some(sam));
        assert_eq!(key(dino), None, "a DINOv2 vector waits to be re-embedded");
        let size: i64 = lib.one("SELECT group_size FROM detections WHERE id=?", [alex_again]);
        assert_eq!(size, 2);
        // Shut eyes: every judged eye below one half, and at least one judged.
        assert!(crate::eyes_closed([Some(0.1), None]));
        assert!(!crate::eyes_closed([Some(0.1), Some(0.9)]));
        assert!(!crate::eyes_closed([None, None]));
    }

    #[test]
    fn a_bare_frame_in_a_burst_with_a_subject_is_rated_on_the_whole_frame() {
        let lib = Lib::new("missed");
        let bare = lib.frame("bare.jpg", Some(1));
        let car = lib.frame("car.jpg", Some(1));
        lib.detection(car, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0,sharpness_whole=0.66 WHERE id=?",
            [bare],
        );

        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare]);
        assert_eq!(rating, 0.66, "a missed shot is rated on the whole frame");

        // Alone in its burst it is a detail shot: its in-focus area stands.
        lib.sql(
            "UPDATE images SET burst_key=2,rating=1.0 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 0);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare]);
        assert_eq!(
            rating, 1.0,
            "no burst mate with a subject: sharpness stands"
        );

        // Moved back beside the car, it is a missed frame again.
        lib.sql("UPDATE images SET burst_key=1 WHERE id=?", [bare]);
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare]);
        assert_eq!(rating, 0.66);
    }

    #[test]
    fn a_bare_frame_keeps_its_sharpness_without_a_visible_burst_mate() {
        let lib = Lib::new("missed-bare");
        // A burst of bare frames only: each keeps its own in-focus score.
        let a = lib.frame("a.jpg", Some(1));
        let b = lib.frame("b.jpg", Some(1));
        lib.sql(
            "UPDATE images SET sharpness=0.9,rating=0.9,sharpness_whole=0.4 WHERE id=?",
            [a],
        );
        lib.sql(
            "UPDATE images SET sharpness=0.7,rating=0.7,sharpness_whole=0.3 WHERE id=?",
            [b],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 0);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [a]),
            0.9
        );
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [b]),
            0.7
        );

        // A hidden copy is not a visible burst mate.
        let bare = lib.frame("bare.jpg", Some(2));
        let original = lib.frame("original.jpg", Some(2));
        let copy = lib.frame("copy.jpg", Some(2));
        lib.detection(copy, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET copy_of=? WHERE id=?",
            params![original, copy],
        );
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0,sharpness_whole=0.66 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 0);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare]);
        assert_eq!(rating, 1.0, "only a hidden copy has the detection");

        // Without a stored whole-frame score there is nothing to fall back to.
        let bare2 = lib.frame("bare2.jpg", Some(3));
        let mate = lib.frame("mate.jpg", Some(3));
        lib.detection(mate, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0 WHERE id=?",
            [bare2],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 0);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare2]);
        assert_eq!(rating, 1.0, "no whole-frame score: sharpness stands");
    }

    #[test]
    fn a_missed_frame_in_its_own_moment_takes_the_whole_frame_when_its_time_burst_has_a_car() {
        let lib = Lib::new("missed-time-burst");
        // The car's moment and the bare frame's are different; they share the
        // time burst that the frames were actually shot in.
        let car = lib.frame("car.jpg", Some(1));
        let bare = lib.frame("bare.jpg", Some(2));
        lib.detection(car, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET time_burst=10 WHERE id IN (?,?)",
            params![car, bare],
        );
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0,sharpness_whole=0.66 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare]);
        assert_eq!(
            rating, 0.66,
            "a run of missed frames is its own moment of one time burst"
        );
    }

    #[test]
    fn a_bare_frame_in_another_time_burst_keeps_its_score() {
        let lib = Lib::new("missed-other-time-burst");
        let car = lib.frame("car.jpg", Some(1));
        let bare = lib.frame("bare.jpg", Some(2));
        lib.detection(car, "vehicle", 0.9);
        lib.sql("UPDATE images SET time_burst=10 WHERE id=?", [car]);
        lib.sql("UPDATE images SET time_burst=11 WHERE id=?", [bare]);
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0,sharpness_whole=0.66 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 0);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [bare]);
        assert_eq!(rating, 1.0, "a car shot 5 s earlier says nothing about it");
    }

    #[test]
    fn without_a_time_burst_the_moment_decides() {
        // Same moment: the missed frame takes the whole frame.
        let lib = Lib::new("moment-same");
        let car = lib.frame("car.jpg", Some(1));
        let bare = lib.frame("bare.jpg", Some(1));
        lib.detection(car, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0,sharpness_whole=0.66 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [bare]),
            0.66
        );

        // Another moment: it keeps its score.
        let lib = Lib::new("moment-other");
        let car = lib.frame("car.jpg", Some(1));
        let bare = lib.frame("bare.jpg", Some(2));
        lib.detection(car, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0,sharpness_whole=0.66 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 0);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [bare]),
            1.0
        );
    }

    fn af_box(x: f64) -> conrod_io::af::AfArea {
        conrod_io::af::AfArea {
            x1: x,
            y1: x,
            x2: x + 0.1,
            y2: x + 0.1,
            mode: Some(9),
            kind: conrod_io::af::AreaKind::Point,
        }
    }

    #[test]
    fn the_focus_point_write_stores_clears_and_is_scoped_to_the_album() {
        let lib = Lib::new("af-store");
        let (with, without) = (lib.frame("1.cr3", None), lib.frame("2.cr3", None));

        store_af(
            &lib.db(),
            lib.job,
            &[(with, Some(af_box(0.2))), (without, None)],
        )
        .unwrap();
        let stored: (f64, f64, f64, f64, i64) = lib
            .db()
            .query_row(
                "SELECT af_x1,af_y1,af_x2,af_y2,af_mode FROM images WHERE id=?",
                [with],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
            )
            .unwrap();
        assert!((stored.0 - 0.2).abs() < 1e-9, "{stored:?}");
        assert!((stored.4 as f64 - 9.0).abs() < 1e-9, "{stored:?}");
        let none: Option<f64> = lib.one("SELECT af_x1 FROM images WHERE id=?", [without]);
        assert_eq!(none, None);

        // A second run with the same answer rewrites the same values.
        store_af(&lib.db(), lib.job, &[(with, Some(af_box(0.2)))]).unwrap();
        let again: f64 = lib.one("SELECT af_x1 FROM images WHERE id=?", [with]);
        assert!((again - 0.2).abs() < 1e-9);

        // A frame that now reads no area is cleared, not left with the old box.
        store_af(&lib.db(), lib.job, &[(with, None)]).unwrap();
        let cleared: Option<f64> = lib.one("SELECT af_x1 FROM images WHERE id=?", [with]);
        assert_eq!(cleared, None);

        // Another album's id cannot write these rows.
        store_af(&lib.db(), lib.job + 1, &[(with, Some(af_box(0.7)))]).unwrap();
        let untouched: Option<f64> = lib.one("SELECT af_x1 FROM images WHERE id=?", [with]);
        assert_eq!(untouched, None);
    }

    #[test]
    fn the_focus_area_lifts_a_missed_frame_and_never_lowers_one() {
        let lib = Lib::new("missed-af");
        let bare = lib.frame("bare.jpg", Some(1));
        let car = lib.frame("car.jpg", Some(1));
        lib.detection(car, "vehicle", 0.9);
        lib.sql(
            "UPDATE images SET sharpness=1.0,rating=1.0,sharpness_whole=0.66 WHERE id=?",
            [bare],
        );

        // Without an AF box the old time-burst rule speaks.
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [bare]),
            0.66
        );

        // A lower AF score no longer outranks the whole frame: the camera may
        // rescue a frame, never demote one.
        lib.sql(
            "UPDATE images SET af_x1=0.4,af_y1=0.4,af_x2=0.6,af_y2=0.6,af_sharpness=0.42 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [bare]),
            0.66
        );

        // A higher one lifts it onto the subject the camera focused on.
        lib.sql("UPDATE images SET af_sharpness=0.90 WHERE id=?", [bare]);
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [bare]),
            0.90
        );

        // A frame alone in its own moment: the time-burst rule is gone, and the
        // frame's own sharpness is the floor the AF area may lift it above.
        lib.sql(
            "UPDATE images SET burst_key=2,sharpness_whole=NULL,af_sharpness=0.42,rating=0.30 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 1);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [bare]),
            1.0,
            "the AF area cannot demote the frame's own sharpness"
        );

        // Without the AF score it is a detail shot again: sharpness stands.
        lib.sql(
            "UPDATE images SET af_sharpness=NULL,rating=1.0 WHERE id=?",
            [bare],
        );
        assert_eq!(rate_missed_frames(&lib.db(), lib.job).unwrap(), 0);
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [bare]),
            1.0
        );
    }

    #[test]
    fn a_sharp_focus_area_keeps_a_missed_frame_as_a_keeper() {
        let lib = Lib::new("af-keep");
        let car = lib.frame("car.jpg", Some(1));
        let missed = lib.frame("missed.jpg", Some(1));
        let det = lib.detection(car, "vehicle", 0.90);
        // The detector's car is a real subject and the burst's grouped unit.
        lib.sql("UPDATE detections SET group_key=7 WHERE id=?", [det]);
        // The missed frame: the detector found only a bystander person, while
        // the camera focused on the car and its AF area rates 0.90.
        let person = lib.detection(missed, "person", 0.80);
        lib.sql(
            "UPDATE detections SET bystander=1,af_bystander=1 WHERE id=?",
            [person],
        );
        lib.sql(
            "UPDATE images SET af_x1=0.3,af_y1=0.3,af_x2=0.6,af_y2=0.6,af_sharpness=0.90,rating=0.90 WHERE id=?",
            [missed],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            lib.one::<i64>("SELECT burst_pick FROM detections WHERE id=?", [det]),
            1,
            "the car is still the keeper of its grouped unit"
        );
        assert_eq!(
            lib.one::<Option<i64>>("SELECT burst_pick FROM images WHERE id=?", [missed]),
            Some(1),
            "the sharp AF frame is kept, not dropped as a shot the detector missed"
        );

        // Below the keeper bar the AF box is not a subject: the frame is the
        // missed shot it always was and gets no pick.
        lib.sql(
            "UPDATE images SET af_sharpness=0.50,rating=0.50 WHERE id=?",
            [missed],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            lib.one::<Option<i64>>("SELECT burst_pick FROM images WHERE id=?", [missed]),
            None
        );
    }

    #[test]
    fn a_parked_detections_rating_is_the_floor_when_the_focus_area_reads_lower() {
        let lib = Lib::new("parked-floor");
        let frame = lib.frame("parked.jpg", Some(1));
        let det = lib.detection(frame, "vehicle", 0.9);
        // The camera focused off the car, so the scan parked it: the frame was
        // rated on the car at 0.88, the AF area reads 0.50.
        lib.sql(
            "UPDATE images SET af_x1=0.1,af_y1=0.1,af_x2=0.3,af_y2=0.3,af_sharpness=0.50,sharpness=0.70 WHERE id=?",
            [frame],
        );
        lib.sql(
            "UPDATE detections SET bystander=1,af_bystander=1,rating=0.88,cull_reason=NULL WHERE id=?",
            [det],
        );

        rate_missed_frames(&lib.db(), lib.job).unwrap();
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [frame]),
            0.88,
            "the parked detection's own rating is the floor"
        );

        // A sharper AF area still lifts the frame.
        lib.sql("UPDATE images SET af_sharpness=0.95 WHERE id=?", [frame]);
        rate_missed_frames(&lib.db(), lib.job).unwrap();
        assert_eq!(
            lib.one::<f64>("SELECT rating FROM images WHERE id=?", [frame]),
            0.95
        );
    }

    #[test]
    fn redetect_only_looks_at_visible_frames_with_no_subject() {
        let lib = Lib::new("redetect-eligible");
        let car = lib.frame("car.cr3", Some(1));
        let bare = lib.frame("bare.cr3", Some(1));
        let rejected = lib.frame("no.cr3", Some(2));
        let hidden = lib.frame("copy.cr3", Some(3));
        lib.detection(car, "vehicle", 0.9);
        lib.sql("UPDATE images SET rejected=1 WHERE id=?", [rejected]);
        lib.sql(
            "UPDATE images SET copy_of=? WHERE id=?",
            params![bare, hidden],
        );

        let ids: Vec<i64> = frames_to_redetect(&lib.db(), lib.job)
            .unwrap()
            .iter()
            .map(|v| v["id"].as_i64().unwrap())
            .collect();
        assert_eq!(ids, vec![bare]);
    }

    /// The real detector, when this machine has it. A frame whose file is gone is
    /// skipped, a readable frame the detector finds nothing in stays without a
    /// row, and the pass still finishes: the one-off bar is a hint, never a
    /// reason for the album operation to fail.
    #[test]
    fn redetect_skips_an_unreadable_frame_and_writes_nothing_it_did_not_find() {
        if !crate::detector_model().is_file() {
            eprintln!("no local detector model; the redetect run is untested here");
            return;
        }
        let lib = Lib::new("redetect-run");
        // Flat grey: nothing for the detector to find at any confidence.
        let (w, h) = (640usize, 480usize);
        crate::desktop::save_jpeg(
            &conrod_vision::imageops::Rgb::new(w, h, vec![128; w * h * 3]),
            &lib.root.join("blank.jpg"),
        )
        .unwrap();
        lib.frame("blank.jpg", None);
        lib.frame("gone.jpg", None);

        let out = lib.run("redetect", json!({"jobId": lib.job})).unwrap();
        assert!(out["operation"]
            .as_str()
            .unwrap()
            .starts_with("Finding missed subjects"));
        lib.wait_idle();

        let task = lib.task("Finding missed subjects");
        assert_eq!(task["state"], "done", "{task}");
        let detail = task["detail"].as_str().unwrap_or_default();
        assert!(detail.contains("0 frames found a subject"), "{detail}");
        assert!(detail.contains("1 still none"), "{detail}");
        assert!(detail.contains("1 unread"), "{detail}");
        assert_eq!(
            lib.one::<i64>("SELECT count(*) FROM detections", []),
            0,
            "nothing found means nothing written"
        );
    }

    /// A real R7 frame from the race-weekend shoot: the whole `focus_points`
    /// action against a temp album, reading the D: original (never writing it).
    /// Ignored because it needs the read-only originals. The box comes from the
    /// makernote, so no ExifTool is needed.
    #[test]
    #[ignore = "reads a real CR3 from the D: originals"]
    fn real_focus_points_stores_the_cameras_box() {
        let file = std::path::PathBuf::from(
            r"D:\Photo Archive\Projects\2026-01-01_Race-Weekend-A\01_RAW\2026-01-02_Day-1\20260102_RACE_4692.CR3",
        );
        if !file.is_file() {
            eprintln!("skipping: {} is missing", file.display());
            return;
        }
        let lib = Lib::new("af-real");
        let orientation = conrod_io::raw::read(&file).unwrap().orientation;
        let (w, h) = if matches!(orientation, 6 | 8) {
            (4640, 6960)
        } else {
            (6960, 4640)
        };
        // A scanned frame of the temp album pointing at the original.
        let image = {
            let db = lib.db();
            db.execute(
                "INSERT INTO images(job_id,path,status,width,height) VALUES(?,?,'done',?,?)",
                params![lib.job, file.to_string_lossy(), w, h],
            )
            .unwrap();
            db.last_insert_rowid()
        };

        lib.run("focus_points", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        let task = lib.task("Reading focus points");
        assert_eq!(task["state"], "done", "{task}");
        assert!(
            task["detail"]
                .as_str()
                .unwrap_or_default()
                .contains("1 frames with a focus point (1 from the makernote), 1 read, 0 without"),
            "{task}"
        );
        let stored: (f64, f64, f64, f64) = lib
            .db()
            .query_row(
                "SELECT af_x1,af_y1,af_x2,af_y2 FROM images WHERE id=?",
                [image],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .unwrap();
        assert!(
            stored.2 > stored.0 && stored.3 > stored.1,
            "an empty AF box: {stored:?}"
        );
        assert!(
            (0.05..=0.75).contains(&((stored.0 + stored.2) / 2.0)),
            "x outside the car: {stored:?}"
        );
        assert!(
            (0.3..=0.75).contains(&((stored.1 + stored.3) / 2.0)),
            "y outside the car: {stored:?}"
        );

        // The same frame at the one-off lower bar: the detector finds the car
        // and the row lands through the scan's own persist path.
        if crate::detector_model().is_file() {
            lib.run("redetect", json!({"jobId": lib.job})).unwrap();
            lib.wait_idle();
            let task = lib.task("Finding missed subjects");
            assert_eq!(task["state"], "done", "{task}");
            assert!(
                lib.one::<i64>("SELECT count(*) FROM detections", []) >= 1,
                "the car was found at 0.25: {task}"
            );
        } else {
            eprintln!("no local detector model; the re-detect half is untested");
        }
    }

    /// How long the orientation read costs on real frames: `af::read` needs each
    /// RAW's EXIF orientation, and `raw::read` is the only public source, so it
    /// costs the preview bytes. Ignored because it needs the read-only originals.
    #[test]
    #[ignore = "reads real CR3s from the D: originals"]
    fn real_orientation_read_time() {
        use std::time::Instant;
        let dir = std::path::Path::new(
            r"D:\Photo Archive\Projects\2026-01-01_Race-Weekend-A\01_RAW\2026-01-02_Day-1",
        );
        if !dir.is_dir() {
            eprintln!("skipping: {} is missing", dir.display());
            return;
        }
        let all: Vec<std::path::PathBuf> = std::fs::read_dir(dir)
            .unwrap()
            .filter_map(|e| e.ok().map(|e| e.path()))
            .filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("cr3"))
            })
            .collect();
        let sample: Vec<_> = all.iter().take(64).collect();
        let started = Instant::now();
        let read: Vec<_> = sample
            .par_iter()
            .map(|path| conrod_io::raw::read(path).map(|f| f.orientation))
            .collect();
        let elapsed = started.elapsed();
        let ok = read.iter().filter(|r| r.is_ok()).count();
        println!(
            "orientation read: {ok}/{} frames in {elapsed:?}; at that rate {} frames take {:?}",
            sample.len(),
            all.len(),
            elapsed * (all.len() as u32) / sample.len().max(1) as u32
        );
        assert!(ok > 0);
    }

    // ---- one keeper per burst ---------------------------------------------------

    /// Keepers per burst, over both levels, and the cars (groups) of each burst.
    fn keepers_by_burst(lib: &Lib) -> Vec<(i64, usize, usize)> {
        let db = lib.db();
        let burst_of = |sql: &str| -> Vec<i64> {
            let mut stmt = db.prepare(sql).unwrap();
            let found = stmt
                .query_map([], |r| r.get::<_, i64>(0))
                .unwrap()
                .map(|row| row.unwrap())
                .collect();
            found
        };
        let mut keepers = burst_of(
            "SELECT i.burst_key FROM detections d JOIN images i ON i.id=d.image_id WHERE d.burst_pick=1",
        );
        keepers.extend(burst_of("SELECT burst_key FROM images WHERE burst_pick=1"));
        let mut cars: std::collections::BTreeMap<i64, std::collections::BTreeSet<i64>> =
            std::collections::BTreeMap::new();
        let mut stmt = db
            .prepare("SELECT i.burst_key, d.group_key FROM detections d JOIN images i ON i.id=d.image_id WHERE i.burst_key IS NOT NULL")
            .unwrap();
        for row in stmt
            .query_map([], |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
            })
            .unwrap()
        {
            let (burst, group) = row.unwrap();
            let set = cars.entry(burst).or_default();
            if let Some(group) = group {
                set.insert(group);
            }
        }
        cars.keys()
            .map(|burst| {
                (
                    *burst,
                    keepers.iter().filter(|b| *b == burst).count(),
                    cars[burst].len().max(1),
                )
            })
            .collect()
    }

    /// At most one keeper per unit: per car of a burst, or per burst where it
    /// holds no car group; across the image and detection levels together.
    fn assert_one_keeper_per_unit(lib: &Lib, when: &str) {
        for (burst, keepers, units) in keepers_by_burst(lib) {
            assert!(
                keepers <= units,
                "{when}: burst {burst} has {keepers} keepers for {units} unit(s)"
            );
        }
    }

    fn shot(lib: &Lib, name: &str, taken: f64, rating: f64, group: Option<i64>) -> (i64, i64) {
        let image = lib.frame(name, None);
        lib.sql(
            "UPDATE images SET camera='cam',taken_at=?,rating=?,sharpness=? WHERE id=?",
            params![taken, rating, rating, image],
        );
        let det = lib.detection(image, "vehicle", rating);
        if let Some(group) = group {
            lib.sql(
                "UPDATE detections SET group_key=? WHERE id=?",
                params![group, det],
            );
        }
        (image, det)
    }

    #[test]
    fn stacking_off_leaves_no_keeper_whichever_pass_picks() {
        let lib = Lib::new("stacks-off");
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"grouping_stacks": false}}),
        )
        .unwrap();
        for n in 0..4 {
            shot(&lib, &format!("{n}.jpg"), 10.0 * f64::from(n), 0.9, None);
        }
        lib.d().regroup(lib.job).unwrap();
        for action in ["pick_keepers", "rescore", "rescan"] {
            lib.run(action, json!({"jobId": lib.job})).unwrap();
            lib.wait_idle();
            let keepers: i64 = lib.one(
                "SELECT (SELECT count(*) FROM images WHERE burst_pick=1) + (SELECT count(*) FROM detections WHERE burst_pick=1)",
                params![],
            );
            assert_eq!(keepers, 0, "{action} with stacking off suggests nothing");
        }
        // The same album stacked again picks.
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"grouping_stacks": true}}),
        )
        .unwrap();
        lib.d().regroup(lib.job).unwrap();
        assert!(picks(&lib).len() + frame_picks(&lib).len() >= 1);
    }

    #[test]
    fn a_detection_without_a_group_joins_the_burst_car_instead_of_a_second_keeper() {
        let lib = Lib::new("pick-keyless");
        let (_, grouped) = shot(&lib, "1.jpg", 0.0, 0.94, Some(7));
        // Found (or un-culled) after Group ran: no group of its own, sharper.
        let (_, late) = shot(&lib, "2.jpg", 0.2, 0.97, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![late],
            "one keeper for the burst: the sharper frame of the car, not two"
        );
        assert_ne!(late, grouped);
        assert_one_keeper_per_unit(&lib, "keyless detection");
    }

    #[test]
    fn a_detection_without_a_group_in_a_two_car_burst_joins_the_nearest_car() {
        let lib = Lib::new("pick-keyless-two");
        let (_, left) = shot(&lib, "1.jpg", 0.0, 0.94, Some(1));
        let (_, right) = shot(&lib, "2.jpg", 0.1, 0.80, Some(2));
        lib.sql("UPDATE detections SET x1=4000,x2=5000 WHERE id=?", [right]);
        // A later frame of the left car, never keyed, a little sharper.
        let (_, late) = shot(&lib, "3.jpg", 0.2, 0.97, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![right, late],
            "the late frame stands for the left car (one keeper), the right car has its own"
        );
        assert_ne!(left, late);
        assert_one_keeper_per_unit(&lib, "two cars");
    }

    #[test]
    fn a_keeper_that_moves_to_another_frame_of_a_read_car_takes_its_reading() {
        let lib = Lib::new("pick-carry");
        let (_, read) = shot(&lib, "1.jpg", 0.0, 0.90, Some(7));
        lib.sql(
            "UPDATE detections SET number='27', number_conf=0.95, read_at=100, \
             attributes='{\"make\":\"Porsche\"}' WHERE id=?",
            [read],
        );
        // A sharper frame of the same car: re-rated or added after Identify ran.
        let (_, late) = shot(&lib, "2.jpg", 0.2, 0.97, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![late]);
        let (number, read_at, group): (Option<String>, Option<f64>, Option<i64>) =
            lock(&lib.d().reader)
                .query_row(
                    "SELECT number, read_at, group_key FROM detections WHERE id=?",
                    [late],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .unwrap();
        assert_eq!(
            number.as_deref(),
            Some("27"),
            "the car's number follows the keeper"
        );
        assert!(
            read_at.is_some(),
            "and the burst is not a new car to Identify"
        );
        assert_eq!(group, Some(7));
    }

    #[test]
    fn a_two_car_burst_never_guesses_a_reading_onto_a_moved_keeper() {
        let lib = Lib::new("pick-carry-two");
        let (_, left) = shot(&lib, "1.jpg", 0.0, 0.94, Some(1));
        let (_, right) = shot(&lib, "2.jpg", 0.1, 0.80, Some(2));
        lib.sql("UPDATE detections SET x1=4000,x2=5000 WHERE id=?", [right]);
        lib.sql(
            "UPDATE detections SET number=CASE id WHEN ?1 THEN '1' ELSE '2' END, read_at=100 \
             WHERE id IN (?1, ?2)",
            params![left, right],
        );
        let (_, late) = shot(&lib, "3.jpg", 0.2, 0.97, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert!(picks(&lib).contains(&late));
        let read_at: Option<f64> = lock(&lib.d().reader)
            .query_row("SELECT read_at FROM detections WHERE id=?", [late], |r| {
                r.get(0)
            })
            .unwrap();
        assert!(
            read_at.is_none(),
            "two read cars: the moved keeper stays unread"
        );
    }

    #[test]
    fn a_hand_star_of_three_wins_but_one_or_two_never_lift_a_frame_over_a_sharper_one() {
        let lib = Lib::new("pick-hand-low");
        let (_, soft) = shot(&lib, "1.jpg", 0.0, 0.80, None);
        let (_, sharp) = shot(&lib, "2.jpg", 0.1, 0.95, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        for (stars, winner) in [(2, sharp), (1, sharp), (3, soft), (5, soft)] {
            lib.sql(
                "UPDATE detections SET stars=? WHERE id=?",
                params![stars, soft],
            );
            lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
            assert_eq!(picks(&lib), vec![winner], "a {stars} star frame");
        }
        // Alone above the bar, a low star is still the keeper: it only loses
        // to a sharper frame, it is not a veto on the burst.
        lib.sql("UPDATE detections SET stars=2 WHERE id=?", [soft]);
        lib.sql(
            "UPDATE images SET rejected=1 WHERE id=(SELECT image_id FROM detections WHERE id=?)",
            [sharp],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![soft]);
    }

    #[test]
    fn a_hand_star_on_the_frame_outlives_rows_created_after_it() {
        let lib = Lib::new("pick-hand-image");
        let (starred, _) = shot(&lib, "1.jpg", 0.0, 0.80, None);
        let (_, sharp) = shot(&lib, "2.jpg", 0.1, 0.95, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        // Starred before this row existed: only `images.stars` carries it.
        lib.sql("UPDATE images SET stars=4 WHERE id=?", [starred]);
        lib.detection(starred, "vehicle", 0.80);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib).len(), 1);
        assert_ne!(picks(&lib), vec![sharp]);
        let on: i64 = lib.one(
            "SELECT image_id FROM detections WHERE burst_pick=1",
            params![],
        );
        assert_eq!(
            on, starred,
            "the 4-star frame wins although no row carries the star"
        );
    }

    #[test]
    fn a_rating_the_file_carried_counts_only_while_the_album_imports_ratings() {
        let lib = Lib::new("pick-file-rating");
        let (starred, _) = shot(&lib, "1.jpg", 0.0, 0.80, None);
        let (_, sharp) = shot(&lib, "2.jpg", 0.1, 0.95, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        lib.sql("UPDATE images SET rating_in_file=5 WHERE id=?", [starred]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_ne!(
            picks(&lib),
            vec![sharp],
            "a 5-star file is the photographer's pick"
        );
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"import_existing_ratings": false}}),
        )
        .unwrap();
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            picks(&lib),
            vec![sharp],
            "with the import off the star is ignored"
        );
    }

    #[test]
    fn a_soft_frame_is_not_rescued_by_a_moment_or_a_peak() {
        let r = with_moments();
        let sharp = plain(1);
        let soft_with_moment = Candidate {
            moment: 4,
            peak: true,
            soft: 0,
            ..plain(2)
        };
        assert_eq!(soft_with_moment.key(&r).moment, 0);
        assert_eq!(soft_with_moment.key(&r).peak, 0);
        assert!(
            sharp.beats(&soft_with_moment, &r),
            "the soft guard comes before the moment keys"
        );
        assert!(!soft_with_moment.beats(&sharp, &r));
    }

    #[test]
    fn a_sharp_frame_the_camera_focused_off_still_beats_a_weaker_detected_one() {
        let lib = Lib::new("pick-parked");
        // The car is sharp (0.95) but the AF point sat on soft background
        // (0.50): the frame is rated on the car it parked.
        let (parked, car) = shot(&lib, "1.jpg", 0.0, 0.95, None);
        lib.sql(
            "UPDATE detections SET bystander=1,af_bystander=1 WHERE id=?",
            [car],
        );
        lib.sql("UPDATE images SET af_sharpness=0.50 WHERE id=?", [parked]);
        let (_, weaker) = shot(&lib, "2.jpg", 0.1, 0.74, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            (picks(&lib), frame_picks(&lib)),
            (Vec::<i64>::new(), vec![parked]),
            "the parked frame carries the car's own rating and is no missed shot; weaker {weaker}"
        );
    }

    #[test]
    fn an_exact_tie_keeps_the_frame_shot_first_not_the_one_with_the_lower_id() {
        let lib = Lib::new("pick-tie-time");
        // Added later, shot earlier: the higher id is the earlier frame.
        let (_, later) = shot(&lib, "1.jpg", 50.0, 0.90, None);
        let (_, earlier) = shot(&lib, "2.jpg", 10.0, 0.90, None);
        lib.sql("UPDATE images SET burst_key=1", params![]);
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_eq!(picks(&lib), vec![earlier], "not {later}");
    }

    #[test]
    fn every_unit_has_at_most_one_keeper_through_scan_rescore_regroup_added_frames_and_resume() {
        let lib = Lib::new("one-keeper");
        // Two cars' bursts a minute apart, grouped by a Group pass.
        let mut frames = Vec::new();
        for (n, rating) in [0.90, 0.95, 0.85].into_iter().enumerate() {
            frames.push(shot(
                &lib,
                &format!("a{n}.jpg"),
                0.2 * n as f64,
                rating,
                Some(3),
            ));
        }
        for (n, rating) in [0.88, 0.92].into_iter().enumerate() {
            frames.push(shot(
                &lib,
                &format!("b{n}.jpg"),
                60.0 + 0.2 * n as f64,
                rating,
                Some(4),
            ));
        }
        lib.d().regroup(lib.job).unwrap();
        assert_one_keeper_per_unit(&lib, "after the first regroup");
        let first = keepers_by_burst(&lib);
        assert!(
            first.iter().all(|(_, keepers, _)| *keepers == 1),
            "{first:?}"
        );

        // Rescore, re-pick.
        lib.run("rescore", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        assert_one_keeper_per_unit(&lib, "after a rescore");

        // Added frames: new files, the detector found a car in each, no group.
        shot(&lib, "a-late.jpg", 0.1, 0.99, None);
        shot(&lib, "c0.jpg", 120.0, 0.91, None);
        shot(&lib, "c1.jpg", 120.2, 0.93, None);
        lib.d().regroup(lib.job).unwrap();
        assert_one_keeper_per_unit(&lib, "after frames were added");

        // A resume: seeding renumbers the units and must not collide keys.
        lib.sql(
            "UPDATE images SET status='pending' WHERE substr(path,-6)='c1.jpg'",
            params![],
        );
        crate::seed::assign_units(&lib.db(), lib.job).unwrap();
        lib.sql(
            "UPDATE images SET status='done' WHERE substr(path,-6)='c1.jpg'",
            params![],
        );
        lib.run("pick_keepers", json!({"jobId": lib.job})).unwrap();
        assert_one_keeper_per_unit(&lib, "after a resume");

        // Moments re-cut: two old moments become one. Their groups were cut for
        // the old keys and are taken back with the keys they described.
        lib.sql(
            "UPDATE images SET burst_key=900+id WHERE substr(path,-6) IN ('b0.jpg','b1.jpg')",
            params![],
        );
        lib.sql(
            "UPDATE detections SET group_key=group_key+10 WHERE group_key IN (3,4)",
            params![],
        );
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": {"grouping_sensitivity": "gentle"}}),
        )
        .unwrap();
        lib.d().regroup(lib.job).unwrap();
        assert_one_keeper_per_unit(&lib, "after the moments were re-cut");
        let stale: i64 = lib.one(
            "SELECT count(*) FROM detections d JOIN images i ON i.id=d.image_id WHERE d.group_key IN (13,14) AND substr(i.path,-6) IN ('b0.jpg','b1.jpg')",
            params![],
        );
        assert_eq!(
            stale, 0,
            "groups of frames whose moment changed were taken back"
        );
        let _ = frames;
    }

    #[test]
    fn auto_pick_min_stars_controls_the_burst_winner_floor() {
        let lib = Lib::new("auto-pick-min-stars");
        let lanes = Settings::default().lanes();
        let (f1, f2) = (lib.frame("1.jpg", Some(1)), lib.frame("2.jpg", Some(1)));
        let (g1, g2) = (lib.frame("3.jpg", Some(2)), lib.frame("4.jpg", Some(2)));
        // Burst 1: best frame is 3 stars (0.75).
        let three_star = lib.detection(f1, "vehicle", 0.75);
        let _soft_a = lib.detection(f2, "vehicle", 0.66);
        // Burst 2: best frame is 2 stars (0.66).
        let two_star = lib.detection(g1, "vehicle", 0.66);
        let _soft_b = lib.detection(g2, "vehicle", 0.62);

        // Floor 4: skips the 3-star winner (and the 2-star winner).
        pick_of_pass(&lib.db(), lib.job, &lanes, false, true, 4).unwrap();
        assert_eq!(picks(&lib), Vec::<i64>::new());

        // Floor 3 (default): picks the 3-star winner, skips the 2-star burst.
        pick_of_pass(&lib.db(), lib.job, &lanes, false, true, 3).unwrap();
        assert_eq!(picks(&lib), vec![three_star]);

        // Floor 0 (any): picks both the 3-star and 2-star winners.
        pick_of_pass(&lib.db(), lib.job, &lanes, false, true, 0).unwrap();
        assert_eq!(picks(&lib), vec![three_star, two_star]);
    }
}
