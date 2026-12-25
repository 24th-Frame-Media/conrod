//! What is decided about a photo: a keeper, rejected, or neither, and how many
//! stars it has.
//!
//! Review draws it, the statistics count it, a write puts it into the files and
//! the Lightroom package carries it. All of them ask here, so that a photo never
//! is a keeper in one place and rejected in another.

use std::collections::{HashMap, HashSet};

use conrod_vision::sharpness;
use serde::{Deserialize, Serialize};

use crate::review_types::{ReviewDetection, ReviewFrame};

/// What the engine calls a subject that something in front crosses. It holds the
/// rating to three stars and sets nothing aside: the photo is still a record.
const OBSTRUCTED: &str = "obstructed";
/// What it calls a photo of the view that others of its album have a subject
/// in. It is worth one star, and no more set aside than a photo of the sky.
const EMPTY: &str = "empty";

/// The camera's focus area reads sharp enough to keep: its AF box is the subject.
pub fn focus_sharp(frame: &ReviewFrame) -> bool {
    frame
        .af_sharpness
        .is_some_and(|area| area.is_finite() && area >= sharpness::KEEPER_MIN_RATING)
}

/// Stars a measured rating earns: 1 below two stars, 5 at the top.
pub fn stars_for(rating: Option<f64>) -> i64 {
    rating.map_or(0, |rating| i64::from(sharpness::stars_for(rating)))
}

/// The hand star if one was given, else the measured one.
pub fn frame_stars(frame: &ReviewFrame) -> i64 {
    frame
        .manual_stars
        .unwrap_or_else(|| stars_for(frame.rating))
}

/// A subject the frame cannot be judged on: rejected, a bystander, or an
/// auto-cull with no hand star to rescue it.
pub fn subject_excluded(frame: &ReviewFrame, detection: &ReviewDetection) -> bool {
    frame.rejected != 0
        || detection.rejected != 0
        || detection.bystander.unwrap_or(0) != 0
        || (detection
            .cull_reason
            .as_deref()
            .is_some_and(|reason| !reason.is_empty())
            && detection.stars.is_none()
            && frame.manual_stars.is_none())
}

/// Whether something in front crosses the frame's subject and no hand star has
/// overruled the three stars that makes it.
pub fn obstructed(frame: &ReviewFrame) -> bool {
    frame.manual_stars.is_none() && frame.flaw.as_deref() == Some(OBSTRUCTED)
}

/// Whether the photo shows only what is behind the subjects of others, and no
/// hand star says it was meant to.
pub fn empty_view(frame: &ReviewFrame) -> bool {
    frame.manual_stars.is_none() && frame.flaw.as_deref() == Some(EMPTY)
}

/// The fault that sets the frame aside (`images.flaw`): nothing in focus, or
/// blown or crushed beyond recovery. A bracket member is never faulted for
/// exposure, and a hand star outranks it.
pub fn frame_flaw(frame: &ReviewFrame) -> Option<String> {
    let flaw = frame
        .flaw
        .clone()
        .filter(|flaw| !["", OBSTRUCTED, EMPTY].contains(&flaw.as_str()))?;
    if frame.manual_stars.is_some() {
        return None;
    }
    if frame.set_id.is_some() && flaw != "blurred" {
        return None;
    }
    Some(flaw)
}

/// The frame is not worth showing as a keeper: rejected, faulted, or every
/// subject excluded while the focus area is soft too.
pub fn frame_excluded(frame: &ReviewFrame, detections: &[ReviewDetection]) -> bool {
    frame.rejected != 0
        || frame_flaw(frame).is_some()
        || (!detections.is_empty()
            && detections
                .iter()
                .all(|detection| subject_excluded(frame, detection))
            && !focus_sharp(frame))
}

/// Whether the frame is set aside, by hand or by the engine: a hand reject, or
/// an exclusion no hand pick or star overrides.
pub fn frame_rejected(frame: &ReviewFrame, detections: &[ReviewDetection]) -> bool {
    frame.rejected != 0
        || (frame.picked == 0 && frame.manual_stars.is_none() && frame_excluded(frame, detections))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    Keeper,
    Rejected,
    Undecided,
}

/// Every frame's verdict, in their order. A burst keeps the frames picked by
/// hand if there are any, else the engine's own, and never a rejected one.
/// `subjects` are the frames' detections by frame id.
pub fn verdicts(
    frames: &[ReviewFrame],
    subjects: &HashMap<i64, Vec<ReviewDetection>>,
) -> Vec<Verdict> {
    let by_hand: HashSet<i64> = frames
        .iter()
        .filter(|frame| frame.picked != 0 && frame.rejected == 0)
        .filter_map(|frame| frame.burst_key)
        .collect();
    frames
        .iter()
        .map(|frame| {
            let own = subjects.get(&frame.id).map_or(&[][..], Vec::as_slice);
            let suggested = (frame.burst_pick.unwrap_or(0) != 0
                || own
                    .iter()
                    .any(|subject| subject.burst_pick.unwrap_or(0) != 0))
                && !frame.burst_key.is_some_and(|key| by_hand.contains(&key));
            if frame_rejected(frame, own) {
                Verdict::Rejected
            } else if frame.picked != 0 || suggested {
                Verdict::Keeper
            } else {
                Verdict::Undecided
            }
        })
        .collect()
}

// The rule in SQL, for counting without reading an album: `i` is the `images`
// alias.

/// A hand star, on the photo or on any subject of it.
macro_rules! starred {
    () => {
        "(i.stars IS NOT NULL
          OR EXISTS (SELECT 1 FROM detections d
                      WHERE d.image_id=i.id AND d.stars IS NOT NULL))"
    };
}

/// [`frame_excluded`], as far as it was not decided by hand.
macro_rules! excluded {
    () => {
        "((COALESCE(i.flaw,'') NOT IN ('','obstructed','empty')
           AND (i.set_id IS NULL OR i.flaw='blurred'))
          OR (COALESCE(i.af_sharpness,0)<0.728
              AND EXISTS (SELECT 1 FROM detections d
                           WHERE d.image_id=i.id
                             AND COALESCE(d.region_type,'vehicle') NOT IN ('face','eye'))
              AND NOT EXISTS (SELECT 1 FROM detections d
                               WHERE d.image_id=i.id
                                 AND COALESCE(d.region_type,'vehicle') NOT IN ('face','eye')
                                 AND COALESCE(d.rejected,0)=0
                                 AND COALESCE(d.bystander,0)=0
                                 AND COALESCE(d.cull_reason,'')='')))"
    };
}

/// [`Verdict::Keeper`].
pub(crate) const KEEPER: &str = concat!(
    "(COALESCE(i.rejected,0)=0
      AND (COALESCE(i.picked,0)=1
           OR (NOT EXISTS (SELECT 1 FROM images p
                            WHERE p.job_id=i.job_id AND p.burst_key=i.burst_key
                              AND COALESCE(p.copy_of,0)=0 AND COALESCE(p.picked,0)=1
                              AND COALESCE(p.rejected,0)=0)
               AND (COALESCE(i.burst_pick,0)=1
                    OR EXISTS (SELECT 1 FROM detections d
                                WHERE d.image_id=i.id AND COALESCE(d.burst_pick,0)=1))
               AND (",
    starred!(),
    " OR NOT ",
    excluded!(),
    "))))"
);

/// [`Verdict::Rejected`].
pub(crate) const REJECTED: &str = concat!(
    "(COALESCE(i.rejected,0)=1
      OR (COALESCE(i.picked,0)=0 AND NOT ",
    starred!(),
    " AND ",
    excluded!(),
    "))"
);

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desktop::review_payload_typed;
    use crate::testkit::Lib;

    fn by_frame(detections: Vec<ReviewDetection>) -> HashMap<i64, Vec<ReviewDetection>> {
        let mut out: HashMap<i64, Vec<ReviewDetection>> = HashMap::new();
        for detection in detections {
            out.entry(detection.image_id).or_default().push(detection);
        }
        out
    }

    /// One frame for each way a photo can be judged, and what comes of it.
    #[test]
    fn a_count_in_sql_says_what_the_rule_says() {
        let lib = Lib::new("verdict");
        let mut wanted: Vec<(i64, Verdict)> = Vec::new();
        let mut add = |name: &str, frame: &str, subject: Option<&str>, verdict: Verdict| {
            let image = lib.frame(name, None);
            lib.sql(&format!("UPDATE images SET {frame} WHERE id=?"), [image]);
            if let Some(subject) = subject {
                let detection = lib.detection(image, "vehicle", 0.9);
                lib.sql(
                    &format!("UPDATE detections SET {subject} WHERE id=?"),
                    [detection],
                );
            }
            wanted.push((image, verdict));
            image
        };
        use Verdict::{Keeper, Rejected, Undecided};
        const CLEAN: Option<&str> = Some("bystander=0");
        const CULLED: Option<&str> = Some("cull_reason='blurred'");
        add("plain.jpg", "rating=0.9", CLEAN, Undecided);
        add("bare.jpg", "burst_pick=1", None, Keeper);
        add("pick.jpg", "burst_pick=1", CLEAN, Keeper);
        add(
            "subject-pick.jpg",
            "rating=0.9",
            Some("burst_pick=1"),
            Keeper,
        );
        add("hand.jpg", "picked=1", CULLED, Keeper);
        add(
            "hand-reject.jpg",
            "rejected=1,burst_pick=1,stars=5",
            CLEAN,
            Rejected,
        );
        add("culled.jpg", "burst_pick=1", CULLED, Rejected);
        add("culled-starred.jpg", "burst_pick=1,stars=4", CULLED, Keeper);
        add(
            "subject-starred.jpg",
            "burst_pick=1",
            Some("cull_reason='blurred',stars=4"),
            Keeper,
        );
        add(
            "culled-focus.jpg",
            "burst_pick=1,af_sharpness=0.9",
            CULLED,
            Keeper,
        );
        add(
            "bystander.jpg",
            "burst_pick=1",
            Some("bystander=1"),
            Rejected,
        );
        add(
            "subject-reject.jpg",
            "burst_pick=1",
            Some("rejected=1"),
            Rejected,
        );
        add("flaw.jpg", "burst_pick=1,flaw='blurred'", CLEAN, Rejected);
        add("fence.jpg", "burst_pick=1,flaw='obstructed'", CLEAN, Keeper);
        add(
            "bracket.jpg",
            "burst_pick=1,flaw='overexposed',set_id=3",
            CLEAN,
            Keeper,
        );
        add(
            "bracket-soft.jpg",
            "burst_pick=1,flaw='blurred',set_id=3",
            CLEAN,
            Rejected,
        );
        let face = add("face.jpg", "burst_pick=1", CULLED, Rejected);
        lib.detection(face, "face", 0.9);
        // A burst with a hand pick keeps that and not the engine's.
        add("burst-hand.jpg", "burst_key=7,picked=1", CLEAN, Keeper);
        add(
            "burst-pick.jpg",
            "burst_key=7,burst_pick=1",
            CLEAN,
            Undecided,
        );

        let payload = review_payload_typed(&lib.db(), lib.job).unwrap();
        let names: HashMap<i64, String> = payload
            .frames
            .iter()
            .map(|f| (f.id, f.path.clone()))
            .collect();
        let found: HashMap<i64, Verdict> = payload
            .frames
            .iter()
            .map(|frame| frame.id)
            .zip(verdicts(&payload.frames, &by_frame(payload.detections)))
            .collect();
        for (image, verdict) in wanted {
            assert_eq!(found[&image], verdict, "{}", names[&image]);
            for (rule, counts) in [(KEEPER, Keeper), (REJECTED, Rejected)] {
                let counted: bool = lib.one(
                    &format!("SELECT {rule} FROM images i WHERE i.id=?"),
                    [image],
                );
                assert_eq!(
                    counted,
                    verdict == counts,
                    "{counts:?} in SQL: {}",
                    names[&image]
                );
            }
        }
    }
}
