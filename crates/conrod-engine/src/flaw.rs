//! A frame's own fault: nothing in it is in focus, or it is blown out or
//! crushed beyond what a RAW can give back.
//!
//! Every other rating here is *relative*: how sharp the sharpest edges are
//! against a floor taken from the patch itself, or against the frame's own best
//! tiles. On a frame with nothing in focus that floor sinks to the grain, the
//! grain reads as perfectly sharp edges, and the frame is praised for it (the
//! three smeared frames of an album's burst all rated five stars). The census
//! here is absolute instead: how many real edge pixels the frame holds anywhere
//! (`edgeblur::detail_at`), and how much of the subject, or of the whole frame,
//! sits at clipped white or clipped black (`exposure`).
//!
//! The pixels are read once, at scan or re-score, and only the four numbers are
//! stored (`images.detail_edges`, `white_clip`, `black_clip`, `obstructed`). The
//! verdict is derived from them at rating time ([`judge`]), so a preset or a
//! toggle changes it without another read, and a scan, a re-score and a re-rate
//! cannot disagree about it. The frame's rating is capped by [`Flaw::cap`] and
//! its reason stored as `images.flaw`.
//!
//! One fault is not in the frame's own pixels: that it shows the view the
//! album's other photos have a car in, and no car (`crate::empty_view`).
use conrod_core::profile::PresetPolicy;
use conrod_core::settings::Settings;
use conrod_vision::edgeblur;
use conrod_vision::exposure::Exposure;
use conrod_vision::imageops::Gray;
use rusqlite::{params, Connection};

/// Gradient (0..255 luma units, after the re-blur) a pixel must clear to count
/// as an edge at all. A well-lit sharp frame has hundreds of thousands of such
/// ridge pixels; grain and a smeared frame's slopes have none.
pub const DETAIL_GRADIENT: f32 = 10.0;
/// Widest an edge may be (native pixels at the 6000 px reference edge) and
/// still count as detail: the moderate scale's zero-score point, 4.5 px, less
/// a margin. Anything wider is smear.
pub const DETAIL_MAX_SIGMA: f64 = 4.0;
/// Ridge pixels (at the 2.5 MP analysis plane) under which a frame has no
/// in-focus detail anywhere. Measured on 3,000 real RAW previews: the sharpest-looking
/// delivered or kept frame has 13,000+; smeared frames have 0-130.
pub const DETAIL_MIN_EDGES: i64 = 500;
/// A subject's own box (aircraft against sky, a bird on a plain wall) saves a
/// frame whose whole-frame count is low when it holds this many sharp ridge
/// pixels: smeared frames drew at most 130 over the *whole* frame.
pub const SUBJECT_MIN_EDGES: i64 = 80;
/// Clipped-white share of the judged region (the subject, else the frame) at or
/// over which a frame is overexposed beyond recovery.
pub const WHITE_FLAW: f64 = 0.55;
/// Clipped-black share of the judged region at or over which a frame is
/// underexposed beyond recovery...
pub const BLACK_FLAW: f64 = 0.90;
/// ...provided the frame as a whole is crushed this much too, so a silhouette
/// against a bright sky, or a lit subject in a dark room, is never one.
pub const BLACK_FRAME_FLAW: f64 = 0.80;
/// What a blurred frame is rated at most: a one-star frame, under the
/// keeper bar by a wide margin.
pub const BLURRED_CAP: f64 = 0.25;
/// What a blown or crushed frame is rated at most.
pub const EXPOSURE_CAP: f64 = 0.40;
/// What an empty view is rated at most: one star. It is nobody's keeper, but it
/// is not spoilt either, and the review says why instead of setting it aside.
pub const EMPTY_CAP: f64 = BLURRED_CAP;
/// What an obstructed frame is rated at most: three stars, the keeper floor.
/// A fence, armco, pole or marshal in front is real and worth showing, but the
/// picture is still a record and must not be culled on a signal that can be
/// fooled by a sharp badge on a soft car.
pub const OBSTRUCTION_CAP: f64 = conrod_vision::sharpness::STAR_BANDS[2].0;

/// One fault a frame can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flaw {
    /// No in-focus detail anywhere in the frame.
    Blurred,
    /// A foreground edge crossed over the subject, sharp or defocused.
    Obstructed,
    /// Nothing in it but the view the other photos have a vehicle in.
    Empty,
    /// Blown out beyond recovery.
    Overexposed,
    /// Crushed to black beyond recovery.
    Underexposed,
}

impl Flaw {
    /// The reason the frame stores (`images.flaw`) and the review shows.
    pub fn reason(self) -> &'static str {
        match self {
            Flaw::Blurred => "blurred",
            Flaw::Obstructed => "obstructed",
            Flaw::Empty => "empty",
            Flaw::Overexposed => "overexposed",
            Flaw::Underexposed => "underexposed",
        }
    }

    pub fn parse(reason: &str) -> Option<Flaw> {
        match reason {
            "blurred" => Some(Flaw::Blurred),
            "obstructed" => Some(Flaw::Obstructed),
            "empty" => Some(Flaw::Empty),
            "overexposed" => Some(Flaw::Overexposed),
            "underexposed" => Some(Flaw::Underexposed),
            _ => None,
        }
    }

    /// Is this fault hard enough to keep the frame out of the keeper pass?
    /// An obstruction caps the rating, but the frame is still a record.
    pub fn culls(self) -> bool {
        !matches!(self, Flaw::Obstructed)
    }

    /// The most a frame with this fault can be rated.
    pub fn cap(self) -> f64 {
        match self {
            Flaw::Blurred => BLURRED_CAP,
            Flaw::Obstructed => OBSTRUCTION_CAP,
            Flaw::Empty => EMPTY_CAP,
            Flaw::Overexposed | Flaw::Underexposed => EXPOSURE_CAP,
        }
    }
}

/// What a read of one frame's pixels adds up to. `None` means not measured (a
/// frame scanned before the census existed, or one that could not be read):
/// never a fault.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Census {
    /// Strong edge pixels anywhere in the frame, at the 2.5 MP analysis plane.
    pub detail_edges: Option<i64>,
    /// Clipped-white share of the judged region.
    pub white_clip: Option<f64>,
    /// Clipped-black share of the judged region.
    pub black_clip: Option<f64>,
    /// A sharp foreground edge (fence, armco, pole, marshal) over or in front
    /// of the judged subject. `None` when the region was not measured (no
    /// subject box) or too small to tile.
    pub obstructed: Option<bool>,
}

/// The main subject region judged for exposure, detail edges, and obstruction,
/// as fractions of the upright frame (`0..1`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SubjectRegion {
    pub bbox: [f64; 4],
    /// True when this region came from a `person` detection. Rectangular person
    /// boxes naturally include bokeh background corners and handheld gear, so
    /// the obstruction grid check is skipped for them.
    pub is_person: bool,
}

/// The region a frame's exposure is judged on, as fractions of the upright
/// frame: the camera's focus area when it is the frame's subject (`af`, already
/// fractions), else the largest of the frame's own subjects (`boxes`: the
/// non-bystander vehicles and people as `(region_type, bbox)` in frame pixels),
/// else `None` (the whole frame). One function for the scan and a re-score, so
/// they judge the same region.
pub fn subject_box<'a>(
    af: Option<[f64; 4]>,
    boxes: impl IntoIterator<Item = (&'a str, [f64; 4])>,
    frame: (usize, usize),
) -> Option<SubjectRegion> {
    if let Some(bbox) = af {
        return Some(SubjectRegion {
            bbox,
            is_person: false,
        });
    }
    let (fw, fh) = (frame.0 as f64, frame.1 as f64);
    boxes
        .into_iter()
        .max_by(|(_, a), (_, b)| {
            let area = |b: &[f64; 4]| (b[2] - b[0]) * (b[3] - b[1]);
            area(a).total_cmp(&area(b))
        })
        .map(|(region_type, b)| SubjectRegion {
            bbox: [
                b[0].max(0.0) / fw,
                b[1].max(0.0) / fh,
                b[2].min(fw) / fw,
                b[3].min(fh) / fh,
            ],
            is_person: region_type == "person",
        })
}

/// Read the frame once: its strong edges from `grey`, its clipped shares from
/// the exposure measure (which already holds the subject box it was given).
pub fn census(
    grey: &Gray,
    exposure: Option<&Exposure>,
    subject: Option<SubjectRegion>,
    panning: bool,
) -> Census {
    // The cap is stated at the 6000 px reference edge; here it is in this frame's pixels.
    let max_sigma =
        DETAIL_MAX_SIGMA * grey.width.max(grey.height) as f64 / edgeblur::REFERENCE_EDGE as f64;
    let detail = edgeblur::detail(grey, DETAIL_GRADIENT, max_sigma);
    // Edge length grows with linear size, so a smaller plane (a small preview)
    // is brought to the 2.5 MP plane the threshold is set on.
    let scale = if detail.plane > 0 {
        (edgeblur::ANALYSIS_MAX_PIXELS as f64 / detail.plane as f64)
            .sqrt()
            .max(1.0)
    } else {
        1.0
    };
    let mut edges = (detail.plane > 0).then(|| (detail.edges as f64 * scale).round() as i64);
    // A tiny sharp subject in a plain sky (a distant aircraft) draws too few
    // ridge pixels on the downscaled plane to count: read the subject's own box
    // at native size before calling the frame empty. A smeared subject draws
    // none there either.
    if edges.is_some_and(|n| n < DETAIL_MIN_EDGES) {
        if let Some(SubjectRegion {
            bbox: [x0, y0, x1, y1],
            ..
        }) = subject
        {
            let (fw, fh) = (grey.width as f64, grey.height as f64);
            let crop = crate::crop_gray(grey, [x0 * fw, y0 * fh, x1 * fw, y1 * fh]);
            if crop.width >= 16 && crop.height >= 16 {
                let own = edgeblur::detail(&crop, DETAIL_GRADIENT, max_sigma);
                if own.edges as i64 >= SUBJECT_MIN_EDGES {
                    edges = edges.map(|n| n.max(DETAIL_MIN_EDGES));
                }
            }
        }
    }
    Census {
        detail_edges: edges,
        white_clip: exposure.map(|e| e.white_clip),
        black_clip: exposure.map(|e| e.black_clip),
        // A held pan is a sharp subject over a smeared background; a sharp
        // rail in front of it is the pan, not obstruction. Rectangular person
        // boxes likewise include bokeh background corners and handheld gear
        // that trip the obstruction check on sharp portraits.
        obstructed: if panning {
            None
        } else {
            subject.filter(|s| !s.is_person).and_then(|s| {
                let b = s.bbox;
                let (w, h) = (grey.width as f64, grey.height as f64);
                conrod_vision::sharpness::obstructed(
                    grey,
                    Some([b[0] * w, b[1] * h, b[2] * w, b[3] * h]),
                )
            })
        },
    }
}

/// The frame's fault, if any, from what was measured of it.
///
/// `frame_shadow` is the whole-frame share at or under the crushed-shadow level
/// (`images.shadow_clip`), the second witness of a crushed frame. The exposure
/// faults are the album's to switch off (`cull_exposure`) and the preset's to
/// excuse: dark shoots (night sky, a stage in blackout) are not underexposed,
/// white-studio and white-room shoots are not overexposed, and a condition
/// report keeps everything the lens saw. The blur fault follows `cull_blurred`.
/// An obstruction is a foreground edge crossed over the subject, sharp or
/// defocused; it is a softer fault than "nothing in focus anywhere" and caps
/// at the keeper floor.
///
/// `bracketed`: the frame belongs to a keep-together set (bracket, focus stack,
/// interval), which is meant to hold frames that look wrong one by one, so the
/// exposure fault never applies to it.
pub fn judge(
    census: &Census,
    frame_shadow: Option<f64>,
    cfg: &Settings,
    policy: &PresetPolicy,
    bracketed: bool,
) -> Option<Flaw> {
    if cfg.cull_exposure && !policy.deliver_most && !bracketed {
        if !policy.high_key_ok && census.white_clip.is_some_and(|w| w >= WHITE_FLAW) {
            return Some(Flaw::Overexposed);
        }
        if !policy.dark_ok
            && census.black_clip.is_some_and(|b| b >= BLACK_FLAW)
            && frame_shadow.is_some_and(|s| s >= BLACK_FRAME_FLAW)
        {
            return Some(Flaw::Underexposed);
        }
    }
    // A dark shoot's frame that is mostly black has a few pin-point stars or
    // lamps for detail, and that is the picture: it is not "blurred".
    let dark_picture = policy.dark_ok && census.black_clip.is_some_and(|b| b >= 0.5);
    if cfg.cull_blurred
        && !dark_picture
        && census
            .detail_edges
            .is_some_and(|edges| edges < DETAIL_MIN_EDGES)
    {
        return Some(Flaw::Blurred);
    }
    // A sharp rail or a defocused pole crossing in front of the subject is not
    // the subject. It is a softer fault than "nothing in focus anywhere": the
    // frame is still a record, so its cap is the keeper floor, not a cull.
    if cfg.cull_blurred && !dark_picture && census.obstructed == Some(true) {
        return Some(Flaw::Obstructed);
    }
    None
}

/// Judge every frame of `job` from its stored census and store the verdict as
/// `images.flaw`: the re-rate half of the rule, run before a re-score, a rescan
/// or a feature toggle rates the frames. A frame never measured keeps no flaw.
pub(crate) fn refresh(conn: &Connection, job: i64, cfg: &Settings) -> Result<(), String> {
    let preset = conrod_core::profile::ShootPreset::parse(&cfg.scan_profile);
    let policy = preset.policy();
    let frame_focal = preset.workflow(cfg).uses_frame_focal_sharpness();
    let mut found = conn
        .prepare(
            "SELECT id, detail_edges, white_clip, black_clip, obstructed, shadow_clip, flaw, \
             set_id IS NOT NULL, COALESCE(empty_view,0)=1 AND NOT EXISTS(\
             SELECT 1 FROM detections d WHERE d.image_id=images.id AND \
             COALESCE(d.region_type,'vehicle') NOT IN ('face','eye') AND \
             (COALESCE(d.region_type,'vehicle')='vehicle' OR COALESCE(d.bystander,0)=0)) \
             FROM images WHERE job_id=? AND status='done'",
        )
        .map_err(|e| e.to_string())?;
    type Row = (i64, Census, Option<f64>, Option<String>, bool, bool);
    let rows: Vec<Row> = found
        .query_map([job], |r| {
            Ok((
                r.get(0)?,
                Census {
                    detail_edges: r.get(1)?,
                    white_clip: r.get(2)?,
                    black_clip: r.get(3)?,
                    obstructed: if frame_focal { None } else { r.get(4)? },
                },
                r.get(5)?,
                r.get(6)?,
                r.get(7)?,
                r.get(8)?,
            ))
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    drop(found);
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    for (id, census, shadow, stored, bracketed, empty) in rows {
        // With no vehicle there is nothing to stand in front of: what crosses
        // the picture is the view itself. A person who was made the subject by
        // hand since the album was looked at ends it.
        let empty = empty && policy.moving_vehicles() && !bracketed;
        let flaw = judge(&census, shadow, cfg, &policy, bracketed)
            .filter(|flaw| !(empty && *flaw == Flaw::Obstructed))
            .or(empty.then_some(Flaw::Empty))
            .map(Flaw::reason);
        if flaw != stored.as_deref() {
            tx.execute("UPDATE images SET flaw=? WHERE id=?", params![flaw, id])
                .map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())
}

/// Cap the stored rating of every flawed frame of `job` at its flaw's cap: the
/// last word on a frame's rating, whichever rule (the detector's subjects, the
/// camera's focus area, the time-burst rescue) wrote the rating before it.
pub(crate) fn cap_ratings(conn: &Connection, job: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE images SET rating=min(rating, CASE flaw WHEN 'blurred' THEN ?2 \
         WHEN 'obstructed' THEN ?4 WHEN 'empty' THEN ?5 WHEN 'overexposed' THEN ?3 \
         WHEN 'underexposed' THEN ?3 END) \
         WHERE job_id=?1 AND flaw IN ('blurred','obstructed','empty','overexposed','underexposed') \
         AND rating IS NOT NULL AND NOT (set_id IS NOT NULL AND flaw<>'blurred')",
        params![job, BLURRED_CAP, EXPOSURE_CAP, OBSTRUCTION_CAP, EMPTY_CAP],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_core::profile::ShootPreset;
    use conrod_vision::imageops::Rgb;

    fn cfg() -> Settings {
        Settings::default()
    }

    fn policy(preset: ShootPreset) -> PresetPolicy {
        preset.policy()
    }

    fn counted(edges: Option<i64>, white: f64, black: f64) -> Census {
        Census {
            detail_edges: edges,
            white_clip: Some(white),
            black_clip: Some(black),
            obstructed: None,
        }
    }

    #[test]
    fn a_frame_with_no_edges_anywhere_is_blurred_and_a_sharp_one_is_not() {
        let motorsport = policy(ShootPreset::Motorsport);
        let smeared = counted(Some(0), 0.0, 0.0);
        assert_eq!(
            judge(&smeared, Some(0.0), &cfg(), &motorsport, false),
            Some(Flaw::Blurred)
        );
        let sharp = counted(Some(40_000), 0.0, 0.0);
        assert_eq!(judge(&sharp, Some(0.0), &cfg(), &motorsport, false), None);
        // Never measured is never a fault.
        let unread = Census::default();
        assert_eq!(judge(&unread, None, &cfg(), &motorsport, false), None);
    }

    #[test]
    fn a_blurred_frame_is_capped_under_the_keeper_bar_and_the_toggle_turns_it_off() {
        assert!(Flaw::Blurred.cap() < conrod_vision::sharpness::STAR_BANDS[3].0);
        assert!(Flaw::Overexposed.cap() < conrod_vision::sharpness::KEEPER_MIN_RATING);
        assert!(Flaw::Underexposed.cap() < conrod_vision::sharpness::KEEPER_MIN_RATING);
        let mut off = cfg();
        off.cull_blurred = false;
        assert_eq!(
            judge(
                &counted(Some(0), 0.0, 0.0),
                None,
                &off,
                &policy(ShootPreset::Motorsport),
                false
            ),
            None
        );
    }

    #[test]
    fn an_empty_view_is_worth_one_star_whatever_crosses_it() {
        let lib = crate::testkit::Lib::new("flaw-empty");
        let photo = |name: &str| {
            let image = lib.frame(name, Some(1));
            lib.sql(
                "UPDATE images SET empty_view=1,detail_edges=40000,obstructed=1,rating=0.97 \
                 WHERE id=?",
                [image],
            );
            image
        };
        let (single, bracketed) = (photo("a.jpg"), photo("b.jpg"));
        lib.sql("UPDATE images SET set_id=1 WHERE id=?", [bracketed]);
        let stored = |image: i64| -> (Option<String>, f64) {
            (
                lib.one("SELECT flaw FROM images WHERE id=?", [image]),
                lib.one("SELECT rating FROM images WHERE id=?", [image]),
            )
        };
        let judged = |profile: &str| {
            let cfg = Settings {
                scan_profile: profile.into(),
                ..cfg()
            };
            refresh(&lib.db(), lib.job, &cfg).unwrap();
        };
        judged("motorsport");
        cap_ratings(&lib.db(), lib.job).unwrap();
        assert_eq!(stored(single), (Some("empty".into()), EMPTY_CAP));
        assert_eq!(stored(bracketed).0.as_deref(), Some("obstructed"));
        assert!(Flaw::Empty.culls(), "never the keeper of its burst");
        assert_eq!(Flaw::parse(Flaw::Empty.reason()), Some(Flaw::Empty));
        // On a shoot where nothing drives past, it is a photo like any other.
        judged("landscape");
        assert_eq!(stored(single).0.as_deref(), Some("obstructed"));
        // So it is once its marshal was made the subject by hand.
        let marshal = lib.detection(single, "person", 0.9);
        lib.sql("UPDATE detections SET bystander=1 WHERE id=?", [marshal]);
        judged("motorsport");
        assert_eq!(stored(single).0.as_deref(), Some("empty"));
        lib.sql("UPDATE detections SET bystander=0 WHERE id=?", [marshal]);
        judged("motorsport");
        assert_eq!(stored(single).0.as_deref(), Some("obstructed"));
    }

    #[test]
    fn an_obstructed_subject_is_flagged_but_stays_on_the_keeper_floor() {
        let motorsport = policy(ShootPreset::Motorsport);
        let obstructed = Census {
            obstructed: Some(true),
            ..counted(Some(40_000), 0.0, 0.0)
        };
        assert_eq!(
            judge(&obstructed, Some(0.0), &cfg(), &motorsport, false),
            Some(Flaw::Obstructed)
        );
        assert_eq!(Flaw::Obstructed.reason(), "obstructed");
        assert_eq!(Flaw::parse("obstructed"), Some(Flaw::Obstructed));
        assert!(!Flaw::Obstructed.culls(), "obstruction caps, never culls");
        assert!(Flaw::Blurred.culls());
        // Three stars, not a cull: a foreground rail is worth flagging, but a
        // sharp badge on a soft car must not lose the frame.
        assert_eq!(
            conrod_vision::sharpness::stars_for(Flaw::Obstructed.cap()),
            3
        );
        assert!(Flaw::Obstructed.cap() >= conrod_vision::sharpness::KEEPER_MIN_RATING);
        assert!(Flaw::Obstructed.cap() < conrod_vision::sharpness::STAR_BANDS[1].0);

        // Nothing in focus anywhere is the harder fault.
        let both = Census {
            obstructed: Some(true),
            ..counted(Some(0), 0.0, 0.0)
        };
        assert_eq!(
            judge(&both, Some(0.0), &cfg(), &motorsport, false),
            Some(Flaw::Blurred)
        );
        // The album may switch it off, as for blur.
        let mut off = cfg();
        off.cull_blurred = false;
        assert_eq!(
            judge(&obstructed, Some(0.0), &off, &motorsport, false),
            None
        );
        // A judged, unobstructed subject keeps its own rating.
        let clear = Census {
            obstructed: Some(false),
            ..counted(Some(40_000), 0.0, 0.0)
        };
        assert_eq!(judge(&clear, Some(0.0), &cfg(), &motorsport, false), None);
    }

    #[test]
    fn a_blown_or_crushed_frame_is_flagged_and_the_album_may_switch_it_off() {
        let mix = policy(ShootPreset::Mix);
        let blown = counted(Some(40_000), 0.9, 0.0);
        assert_eq!(
            judge(&blown, Some(0.0), &cfg(), &mix, false),
            Some(Flaw::Overexposed)
        );
        let crushed = counted(Some(40_000), 0.0, 0.97);
        assert_eq!(
            judge(&crushed, Some(0.95), &cfg(), &mix, false),
            Some(Flaw::Underexposed)
        );
        let mut off = cfg();
        off.cull_exposure = false;
        assert_eq!(judge(&blown, Some(0.0), &off, &mix, false), None);
        assert_eq!(judge(&crushed, Some(0.95), &off, &mix, false), None);
        // A modest clip is not unrecoverable.
        let bright = counted(Some(40_000), 0.2, 0.3);
        assert_eq!(judge(&bright, Some(0.3), &cfg(), &mix, false), None);
    }

    #[test]
    fn a_silhouette_or_a_lit_subject_in_a_dark_room_is_not_underexposed() {
        let mix = policy(ShootPreset::Mix);
        // The subject box is black but the frame is not: a silhouette.
        let silhouette = counted(Some(40_000), 0.0, 0.97);
        assert_eq!(judge(&silhouette, Some(0.3), &cfg(), &mix, false), None);
    }

    #[test]
    fn a_dark_shoot_is_not_underexposed_and_a_high_key_shoot_is_not_overexposed() {
        let crushed = counted(Some(40_000), 0.0, 0.97);
        let blown = counted(Some(40_000), 0.9, 0.0);
        for dark in [
            ShootPreset::Astro,
            ShootPreset::Concert,
            ShootPreset::EventShows,
        ] {
            assert_eq!(
                judge(&crushed, Some(0.95), &cfg(), &policy(dark), false),
                None,
                "{dark:?}"
            );
        }
        for bright in [
            ShootPreset::PropertyListing,
            ShootPreset::PropertyReport,
            ShootPreset::AutoDealer,
            ShootPreset::Wedding,
        ] {
            assert_eq!(
                judge(&blown, Some(0.0), &cfg(), &policy(bright), false),
                None,
                "{bright:?}"
            );
        }
        // The dark preset still flags a blown frame, and the bright one a crushed one.
        assert_eq!(
            judge(
                &blown,
                Some(0.0),
                &cfg(),
                &policy(ShootPreset::Astro),
                false
            ),
            Some(Flaw::Overexposed)
        );
        assert_eq!(
            judge(
                &crushed,
                Some(0.95),
                &cfg(),
                &policy(ShootPreset::PropertyListing),
                false
            ),
            Some(Flaw::Underexposed)
        );
    }

    #[test]
    fn a_condition_report_and_a_bracket_member_keep_their_exposure() {
        let blown = counted(Some(40_000), 0.9, 0.0);
        assert_eq!(
            judge(
                &blown,
                Some(0.0),
                &cfg(),
                &policy(ShootPreset::PropertyReport),
                false
            ),
            None
        );
        assert_eq!(
            judge(&blown, Some(0.0), &cfg(), &policy(ShootPreset::Mix), true),
            None
        );
        // A bracket member that is smeared is still smeared.
        assert_eq!(
            judge(
                &counted(Some(0), 0.0, 0.0),
                None,
                &cfg(),
                &policy(ShootPreset::Mix),
                true
            ),
            Some(Flaw::Blurred)
        );
    }

    #[test]
    fn pin_points_of_light_on_a_dark_sky_are_the_picture_not_a_blur() {
        let stars = counted(Some(10), 0.0, 0.97);
        assert_eq!(
            judge(
                &stars,
                Some(0.95),
                &cfg(),
                &policy(ShootPreset::Astro),
                false
            ),
            None
        );
        // The same on a shoot that is not about the dark is a crushed frame.
        assert_eq!(
            judge(&stars, Some(0.95), &cfg(), &policy(ShootPreset::Mix), false),
            Some(Flaw::Underexposed)
        );
    }

    fn grey_scene(w: usize, h: usize, pixel: impl Fn(usize, usize) -> u8) -> Gray {
        let mut data = Vec::with_capacity(w * h);
        for y in 0..h {
            for x in 0..w {
                data.push(pixel(x, y));
            }
        }
        Gray::new(w, h, data)
    }

    fn noise(x: usize, y: usize, amplitude: u32) -> u8 {
        let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA6B);
        h ^= h >> 15;
        h = h.wrapping_mul(0x2C1B_3C6D);
        h ^= h >> 12;
        (128 + (h % (2 * amplitude + 1)) as i32 - amplitude as i32) as u8
    }

    #[test]
    fn grain_alone_draws_no_edges_but_a_small_sharp_subject_in_plain_sky_does() {
        // ISO-style grain on a flat frame: no strong edge anywhere.
        let grain = grey_scene(3000, 2000, |x, y| noise(x, y, 6));
        let c = census(&grain, None, None, false);
        assert!(c.detail_edges.unwrap() < DETAIL_MIN_EDGES, "{c:?}");
        // A small hard-edged subject on a plain sky with the same grain.
        let aircraft = |x: usize, y: usize| {
            if (1400..1460).contains(&x) && (900..930).contains(&y) {
                40
            } else {
                noise(x, y, 3)
            }
        };
        let sky = grey_scene(3000, 2000, aircraft);
        let seen = census(
            &sky,
            None,
            Some(SubjectRegion {
                bbox: [
                    1380.0 / 3000.0,
                    880.0 / 2000.0,
                    1480.0 / 3000.0,
                    950.0 / 2000.0,
                ],
                is_person: false,
            }),
            false,
        );
        assert!(
            seen.detail_edges.unwrap() >= DETAIL_MIN_EDGES,
            "a sharp subject is detail: {seen:?}"
        );
    }

    #[test]
    fn a_smeared_frame_is_blurred_and_a_sharp_pan_and_bokeh_portrait_are_not() {
        let block = |x: usize, y: usize| -> u8 {
            let mut h =
                ((x / 32) as u32).wrapping_mul(73856093) ^ ((y / 32) as u32).wrapping_mul(19349663);
            h ^= h >> 13;
            h = h.wrapping_mul(2654435761);
            if h & 1 == 0 {
                70
            } else {
                190
            }
        };
        let mix = policy(ShootPreset::Mix);
        // Sharp blocks everywhere.
        let sharp = grey_scene(3000, 2000, block);
        let c = census(&sharp, None, None, false);
        assert_eq!(judge(&c, None, &cfg(), &mix, false), None, "{c:?}");
        // The same frame smeared by hand: a 90 px box blur along both axes.
        let smear = |src: &Gray, along_x: bool| -> Gray {
            let len = 91usize;
            grey_scene(src.width, src.height, |x, y| {
                let mut acc = 0u32;
                for i in 0..len {
                    let o = i as isize - (len / 2) as isize;
                    let (sx, sy) = if along_x {
                        (
                            (x as isize + o).clamp(0, src.width as isize - 1) as usize,
                            y,
                        )
                    } else {
                        (
                            x,
                            (y as isize + o).clamp(0, src.height as isize - 1) as usize,
                        )
                    };
                    acc += u32::from(src.data[sy * src.width + sx]);
                }
                (acc / len as u32) as u8
            })
        };
        let smeared = smear(&smear(&sharp, true), false);
        let c = census(&smeared, None, None, false);
        assert_eq!(
            judge(&c, None, &cfg(), &mix, false),
            Some(Flaw::Blurred),
            "{c:?}"
        );
        // A pan: a sharp car, a background streaked along x only.
        let streak = smear(&smear(&sharp, true), true);
        let pan = grey_scene(3000, 2000, |x, y| {
            if (800..1800).contains(&x) && (600..1300).contains(&y) {
                sharp.data[y * 3000 + x]
            } else {
                streak.data[y * 3000 + x]
            }
        });
        let c = census(&pan, None, None, true);
        assert_eq!(judge(&c, None, &cfg(), &mix, false), None, "{c:?}");
        // Bokeh: a sharp subject on a smooth, defocused background.
        let bokeh = grey_scene(3000, 2000, |x, y| {
            if (800..1800).contains(&x) && (600..1300).contains(&y) {
                sharp.data[y * 3000 + x]
            } else {
                128
            }
        });
        let c = census(&bokeh, None, None, false);
        assert_eq!(judge(&c, None, &cfg(), &mix, false), None, "{c:?}");
    }

    #[test]
    fn a_blown_frame_is_read_from_the_pixels() {
        let white = Rgb::new(600, 400, vec![255; 600 * 400 * 3]);
        let black = Rgb::new(600, 400, vec![0; 600 * 400 * 3]);
        let blown = conrod_vision::exposure::measure(&white, None);
        let crushed = conrod_vision::exposure::measure(&black, None);
        let mix = policy(ShootPreset::Mix);
        let grey = |rgb: &Rgb| rgb.to_gray();
        let c = census(&grey(&white), Some(&blown), None, false);
        assert_eq!(
            judge(&c, Some(blown.shadow_clip), &cfg(), &mix, false),
            Some(Flaw::Overexposed)
        );
        let c = census(&grey(&black), Some(&crushed), None, false);
        assert_eq!(
            judge(&c, Some(crushed.shadow_clip), &cfg(), &mix, false),
            Some(Flaw::Underexposed)
        );
    }

    #[test]
    fn obstruction_check_is_skipped_for_person_subjects_and_kept_for_vehicles() {
        // Synthetic frame: sharp textured left stripe inside the subject box
        // and smooth blurred right side, so sharpness::obstructed returns Some(_).
        let scene = grey_scene(1200, 800, |x, y| {
            if (200..350).contains(&x) && (100..700).contains(&y) {
                if ((x / 4) + (y / 4)) % 2 == 0 {
                    30
                } else {
                    230
                }
            } else {
                // Smooth low-frequency gradient (defocused area).
                128u8.saturating_add(((x / 40) % 10) as u8)
            }
        });
        let bbox = [200.0, 100.0, 1000.0, 700.0];
        let person = subject_box(None, [("person", bbox)], (1200, 800)).unwrap();
        assert!(person.is_person);
        let person_census = census(&scene, None, Some(person), false);
        assert_eq!(
            person_census.obstructed, None,
            "person subjects skip obstruction grid check"
        );

        let vehicle = subject_box(None, [("vehicle", bbox)], (1200, 800)).unwrap();
        assert!(!vehicle.is_person);
        let vehicle_census = census(&scene, None, Some(vehicle), false);
        assert_eq!(
            vehicle_census.obstructed,
            conrod_vision::sharpness::obstructed(&scene, Some(bbox)),
            "vehicle subjects keep obstruction check"
        );
        assert!(
            vehicle_census.obstructed.is_some(),
            "vehicle obstruction check actually ran"
        );
    }
}
