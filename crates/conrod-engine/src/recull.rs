//! Use the current reject line on an album that is already scanned.
//!
//! An album keeps its own copy of the settings it was made with, so raising the
//! reject line in Settings does not reach it, and the scan stored each
//! subject's cull decision. This reads the scores the scan stored (no photo is
//! opened), asks the same cull functions the scan uses what they would decide
//! on the other line, and writes only that decision. Frames the person has
//! touched are left alone: hand stars, a hand reject, a hand pick, and a
//! frame they took back from the cull.
//!
//! The album's own line is kept in its settings as `recull_previous`, so
//! asking for the old line again puts everything back.
use crate::desktop::{rows, Desktop, Result};
use crate::err;
use crate::library::require_job;
use crate::lock;
use crate::operations::settings;
use conrod_core::{framing, profile::ShootPreset, settings::Settings};
use conrod_vision::sharpness;
use rusqlite::params;
use serde_json::{json, Map, Value};
use std::collections::BTreeMap;

/// Where an album keeps the line it had before the last change.
pub const PREVIOUS: &str = "recull_previous";

/// The settings that make the cull decision.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub stars: i64,
    pub cull_blurred: bool,
    pub blurred_below: f64,
}

impl Line {
    pub fn of(s: &Settings) -> Line {
        Line {
            stars: s.auto_reject_below_stars,
            cull_blurred: s.cull_blurred,
            blurred_below: s.blurred_below,
        }
    }

    fn onto(self, s: &Settings) -> Settings {
        let mut s = s.clone();
        s.auto_reject_below_stars = self.stars;
        s.cull_blurred = self.cull_blurred;
        s.blurred_below = self.blurred_below;
        s
    }

    fn to_json(self) -> Value {
        json!({
            "auto_reject_below_stars": self.stars,
            "cull_blurred": self.cull_blurred,
            "blurred_below": self.blurred_below,
        })
    }

    fn from_json(v: &Value) -> Option<Line> {
        Some(Line {
            stars: v.get("auto_reject_below_stars")?.as_i64()?,
            cull_blurred: v.get("cull_blurred")?.as_bool()?,
            blurred_below: v.get("blurred_below")?.as_f64()?,
        })
    }
}

/// What a change of line would do, and the writes that do it.
struct Plan {
    /// `(detection id, new reason)`; `None` is not culled.
    writes: Vec<(i64, Option<String>)>,
    /// Frames the line moves between kept and set aside.
    frames: usize,
    /// Frames left out because a person has touched them.
    left: usize,
}

/// Whether a detection's reason set aside its frame: the stored reasons of
/// every subject of the frame, all non-empty.
fn set_aside(reasons: &[Option<String>]) -> bool {
    !reasons.is_empty()
        && reasons
            .iter()
            .all(|reason| reason.as_deref().is_some_and(|r| !r.is_empty()))
}

/// The cull decision for one stored subject on `cfg`, exactly as a scan makes
/// it; `None` when the scan stored nothing to decide from (no rating) or the
/// reason is not a focus one (shut eyes).
fn decide(row: &Value, cfg: &Settings, deliver_most: bool) -> Option<Option<String>> {
    let rating = row["rating"].as_f64()?;
    let region = row["region"].as_str().unwrap_or("vehicle");
    if region == "face" && row["cull_reason"].as_str() == Some("eyes closed") {
        return None;
    }
    let verdict = sharpness::rating_for(rating, cfg.sharp_at, cfg.blurred_below);
    let stars = sharpness::stars_for(rating);
    let corner = |k: &str| row[k].as_f64().unwrap_or_default();
    let reason = if row["cls"].as_str() == Some(crate::RIDER_CLASS) {
        crate::rider_cull_reason(stars, cfg)
    } else if matches!(region, "face" | "eye") {
        crate::small_cull_reason(region, rating, cfg)
    } else {
        let edges = if region == "vehicle" {
            framing::assess(
                Some([corner("x1"), corner("y1"), corner("x2"), corner("y2")]),
                row["width"].as_i64().unwrap_or_default(),
                row["height"].as_i64().unwrap_or_default(),
            )
        } else {
            framing::Framing::default()
        };
        crate::subject_cull_reason(
            cfg,
            deliver_most,
            stars,
            verdict,
            row["panning"].as_i64() == Some(1),
            edges.cut_off().then(|| framing::describe(&edges)),
        )
    };
    Some((!reason.is_empty()).then_some(reason))
}

fn plan(d: &Desktop, job: i64, album: &Settings, target: &Settings) -> Result<Plan> {
    let deliver_most = ShootPreset::parse(&target.scan_profile)
        .policy()
        .deliver_most;
    let found = rows(
        &lock(&d.reader),
        "SELECT d.id, d.image_id, COALESCE(d.region_type,'vehicle') AS region, d.cls, d.x1, d.y1, d.x2, d.y2, \
                d.rating, d.panning, d.cull_reason, COALESCE(d.bystander,0) AS bystander, \
                COALESCE(d.rejected,0) AS det_rejected, i.width, i.height, \
                (i.stars IS NOT NULL OR COALESCE(i.rejected,0)=1 OR COALESCE(i.picked,0)=1) AS touched \
         FROM detections d JOIN images i ON i.id=d.image_id \
         WHERE i.job_id=? AND COALESCE(i.copy_of,0)=0 ORDER BY d.image_id, d.id",
        [job],
    )?;
    let mut frames: BTreeMap<i64, Vec<&Value>> = BTreeMap::new();
    for row in &found {
        frames
            .entry(row["image_id"].as_i64().unwrap_or_default())
            .or_default()
            .push(row);
    }
    let mut plan = Plan {
        writes: Vec::new(),
        frames: 0,
        left: 0,
    };
    for subjects in frames.values() {
        if subjects
            .iter()
            .any(|row| row["touched"].as_i64() == Some(1))
        {
            plan.left += 1;
            continue;
        }
        // A frame the person took back from the cull holds no reason although
        // the album's own line would give one. It is theirs, so it stays.
        let overridden = subjects.iter().any(|row| {
            row["bystander"].as_i64() != Some(1)
                && decide(row, album, deliver_most).is_some_and(|reason| {
                    reason.is_some() != row["cull_reason"].as_str().is_some_and(|r| !r.is_empty())
                })
        });
        if overridden {
            plan.left += 1;
            continue;
        }
        let mut before = Vec::new();
        let mut after = Vec::new();
        for row in subjects {
            let stored = row["cull_reason"].as_str().map(str::to_string);
            before.push(stored.clone());
            // A bystander drives no cull, and a subject a person rejected
            // keeps its reason: neither is decided again.
            let decided = if row["bystander"].as_i64() == Some(1)
                || row["det_rejected"].as_i64() == Some(1)
            {
                None
            } else {
                decide(row, target, deliver_most)
            };
            match decided {
                Some(reason) => {
                    if reason.as_deref().unwrap_or_default()
                        != stored.as_deref().unwrap_or_default()
                    {
                        plan.writes
                            .push((row["id"].as_i64().unwrap_or_default(), reason.clone()));
                    }
                    after.push(reason);
                }
                None => after.push(stored),
            }
        }
        if set_aside(&before) != set_aside(&after) {
            plan.frames += 1;
        }
    }
    Ok(plan)
}

fn stored_line(d: &Desktop, job: i64) -> Result<Option<Line>> {
    let raw: Option<String> = lock(&d.db)
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .map_err(err)?;
    Ok(raw
        .and_then(|raw| serde_json::from_str::<Map<String, Value>>(&raw).ok())
        .and_then(|map| map.get(PREVIOUS).and_then(Line::from_json)))
}

/// `reject_line`: the album's line beside the library's, and the one it had
/// before its last change. Cheap: it reads settings only, no subject.
pub fn line(d: &Desktop, job: i64) -> Result<Value> {
    require_job(d, job)?;
    let here = Line::of(&settings(d, job)?);
    let global = Line::of(&lock(&d.settings));
    let previous = stored_line(d, job)?;
    Ok(json!({
        "jobId": job,
        "albumStars": here.stars,
        "globalStars": global.stars,
        "differs": here != global,
        "previousStars": previous.map(|line| line.stars),
        "previousDiffers": previous.is_some_and(|line| line != here),
    }))
}

/// `recull`: how many frames the current line would move (`apply` false), or
/// move them (`apply` true). `restore` asks for the line the album had before
/// its last change instead of the current global one.
pub fn recull(d: &Desktop, job: i64, apply: bool, restore: bool) -> Result<Value> {
    require_job(d, job)?;
    let album = settings(d, job)?;
    let here = Line::of(&album);
    let global = Line::of(&lock(&d.settings));
    let previous = stored_line(d, job)?;
    let want = if restore {
        previous.ok_or("There is no earlier reject line to go back to")?
    } else {
        global
    };
    let plan = plan(d, job, &album, &want.onto(&album))?;
    let differs = want != here;
    if apply && differs {
        if !d.status()["activeJob"].is_null() {
            return Err("A scan is running. Stop it first.".into());
        }
        write(d, job, want, here, &plan)?;
    }
    let after = if apply && differs { here } else { want };
    Ok(json!({
        "jobId": job,
        "applied": apply && differs,
        "differs": differs,
        "albumStars": here.stars,
        "targetStars": want.stars,
        "globalStars": global.stars,
        "changed": plan.frames,
        "left": plan.left,
        "undoStars": if apply && differs { Some(after.stars) } else { previous.map(|line| line.stars) },
    }))
}

fn write(d: &Desktop, job: i64, want: Line, here: Line, plan: &Plan) -> Result<()> {
    {
        let db = lock(&d.db);
        let tx = db.unchecked_transaction().map_err(err)?;
        for (id, reason) in &plan.writes {
            tx.execute(
                "UPDATE detections SET cull_reason=? WHERE id=?",
                params![reason, id],
            )
            .map_err(err)?;
        }
        let raw: Option<String> = tx
            .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
                r.get(0)
            })
            .map_err(err)?;
        let mut map: Map<String, Value> = raw
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        if let Value::Object(line) = want.to_json() {
            map.extend(line);
        }
        map.insert(PREVIOUS.into(), here.to_json());
        tx.execute(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            params![Value::Object(map).to_string(), job],
        )
        .map_err(err)?;
        tx.commit().map_err(err)?;
    }
    // The stars a keeper is picked on have not moved, but a frame the line has
    // set aside (or taken back) changes which frame of its burst is the pick.
    let cfg = settings(d, job)?;
    crate::passes::pick_of_pass(
        &lock(&d.db),
        job,
        &cfg.lanes(),
        cfg.use_quality_score,
        cfg.identify_decision,
        cfg.auto_pick_min_stars,
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use crate::testkit::Lib;
    use serde_json::{json, Value};

    const TWO_STARS: f64 = 0.7;
    const ONE_STAR: f64 = 0.3;
    const THREE_STARS: f64 = 0.75;

    fn reason(lib: &Lib, image: i64) -> Option<String> {
        lib.one(
            "SELECT cull_reason FROM detections WHERE image_id=?",
            [image],
        )
    }

    fn culled(lib: &Lib, image: i64) -> bool {
        reason(lib, image).is_some_and(|r| !r.is_empty())
    }

    fn album_line(lib: &Lib) -> i64 {
        let raw: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        serde_json::from_str::<Value>(&raw).unwrap()["auto_reject_below_stars"]
            .as_i64()
            .unwrap()
    }

    /// An album scanned on a reject line of 2 stars, with the library's line at 3.
    fn album() -> (Lib, [i64; 6]) {
        let lib = Lib::new("recull");
        lib.sql(
            "UPDATE jobs SET settings_json=json_set(settings_json,'$.auto_reject_below_stars',2) WHERE id=?",
            [lib.job],
        );
        let soft = lib.frame("soft.jpg", None);
        lib.detection(soft, "vehicle", TWO_STARS);
        let fair = lib.frame("fair.jpg", None);
        lib.detection(fair, "vehicle", THREE_STARS);
        let starred = lib.frame("starred.jpg", None);
        lib.detection(starred, "vehicle", TWO_STARS);
        lib.sql("UPDATE images SET stars=4 WHERE id=?", [starred]);
        let kept = lib.frame("kept.jpg", None);
        lib.detection(kept, "vehicle", ONE_STAR);
        let rejected = lib.frame("rejected.jpg", None);
        lib.detection(rejected, "vehicle", TWO_STARS);
        lib.sql("UPDATE images SET rejected=1 WHERE id=?", [rejected]);
        let gone = lib.frame("gone.jpg", None);
        let det = lib.detection(gone, "vehicle", ONE_STAR);
        lib.sql(
            "UPDATE detections SET cull_reason='1 star' WHERE id=?",
            [det],
        );
        (lib, [soft, fair, starred, kept, rejected, gone])
    }

    #[test]
    fn raising_the_line_culls_the_two_star_subjects_and_leaves_hand_marks_alone() {
        let (lib, [soft, fair, starred, kept, rejected, gone]) = album();
        assert_eq!(album_line(&lib), 2);

        let count = lib
            .run("recull", json!({"jobId": lib.job}))
            .expect("a count");
        assert_eq!(count["applied"], false, "no apply: only a count");
        assert_eq!(count["changed"], 1, "one frame moves: {count}");
        assert_eq!(
            count["left"], 3,
            "starred, kept and rejected by hand: {count}"
        );
        assert_eq!(count["albumStars"], 2);
        assert_eq!(count["targetStars"], 3);
        assert!(!culled(&lib, soft), "counting writes nothing");
        assert_eq!(album_line(&lib), 2);

        let done = lib
            .run("recull", json!({"jobId": lib.job, "apply": true}))
            .unwrap();
        assert_eq!(done["applied"], true);
        assert_eq!(done["changed"], 1);
        assert!(
            culled(&lib, soft),
            "a 2-star subject is under a 3-star line"
        );
        assert!(!culled(&lib, fair), "3 stars passes");
        assert!(!culled(&lib, starred), "hand stars stay");
        assert!(
            !culled(&lib, kept),
            "a frame the person took back stays kept"
        );
        assert!(!culled(&lib, rejected), "a hand reject keeps its own state");
        assert!(culled(&lib, gone), "a 1-star frame stays culled");
        assert_eq!(
            album_line(&lib),
            3,
            "the album now carries the library's line"
        );

        let again = lib
            .run("recull", json!({"jobId": lib.job, "apply": true}))
            .unwrap();
        assert_eq!(again["applied"], false, "same line: nothing to do");
        assert_eq!(again["changed"], 0);
    }

    #[test]
    fn the_line_query_names_both_lines_and_the_one_to_go_back_to() {
        let (lib, _) = album();
        let before = lib.run("reject_line", json!({"jobId": lib.job})).unwrap();
        assert_eq!(before["albumStars"], 2);
        assert_eq!(before["globalStars"], 3);
        assert_eq!(before["differs"], true);
        assert_eq!(before["previousStars"], Value::Null);
        lib.run("recull", json!({"jobId": lib.job, "apply": true}))
            .unwrap();
        let after = lib.run("reject_line", json!({"jobId": lib.job})).unwrap();
        assert_eq!(after["albumStars"], 3);
        assert_eq!(after["differs"], false);
        assert_eq!(after["previousStars"], 2);
        assert_eq!(after["previousDiffers"], true);
    }

    #[test]
    fn the_old_line_comes_back_with_one_call() {
        let (lib, [soft, ..]) = album();
        lib.run("recull", json!({"jobId": lib.job, "apply": true}))
            .unwrap();
        assert!(culled(&lib, soft));

        let back = lib
            .run(
                "recull",
                json!({"jobId": lib.job, "apply": true, "restore": true}),
            )
            .unwrap();
        assert_eq!(back["applied"], true);
        assert_eq!(back["targetStars"], 2);
        assert_eq!(back["changed"], 1);
        assert!(!culled(&lib, soft), "the 2-star subject is kept again");
        assert_eq!(album_line(&lib), 2);

        let none = Lib::new("recull-none");
        let error = none
            .run(
                "recull",
                json!({"jobId": none.job, "apply": true, "restore": true}),
            )
            .unwrap_err();
        assert!(error.contains("earlier"), "{error}");
    }

    #[test]
    fn it_reads_no_photo() {
        let (lib, [soft, ..]) = album();
        for name in ["soft.jpg", "fair.jpg"] {
            assert!(
                !lib.root.join(name).exists(),
                "the photos are not on disk, so any read would fail"
            );
        }
        lib.run("recull", json!({"jobId": lib.job, "apply": true}))
            .expect("no pixels are read");
        assert!(culled(&lib, soft));
    }
}
