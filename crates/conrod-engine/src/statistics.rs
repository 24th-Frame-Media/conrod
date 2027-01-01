//! The numbers of one album and of the whole library. Both sheets ask the
//! same questions, so each question is asked here once, over a [`Frames`].

use std::collections::HashMap;

use rusqlite::{params, Connection};
use serde_json::{json, Map, Value};

use crate::afsubject::holds_middle;
use crate::desktop::{rows, scalar, Result, SESSION_BREAK_SECONDS};
use crate::verdict::{KEEPER, REJECTED};

/// Several answers as one.
pub(crate) fn merged<const N: usize>(parts: [Value; N]) -> Value {
    let mut all = Map::new();
    for part in parts {
        if let Value::Object(part) = part {
            all.extend(part);
        }
    }
    Value::Object(all)
}

/// The frames a set of numbers is about, as the condition on `images i` that
/// picks them.
pub(crate) struct Frames(String);

impl Frames {
    /// Every frame a scan finished, never a hidden copy of another import.
    pub(crate) fn library() -> Frames {
        Frames("i.status='done' AND COALESCE(i.copy_of,0)=0".into())
    }

    /// Those of one album.
    pub(crate) fn album(job: i64) -> Frames {
        Frames::library().of_albums(&[job])
    }

    /// Those of these albums; none at all for an empty list.
    pub(crate) fn of_albums(&self, jobs: &[i64]) -> Frames {
        let jobs: Vec<String> = jobs.iter().map(i64::to_string).collect();
        // SQLite takes no empty `IN ()`.
        let among = if jobs.is_empty() {
            "0".to_string()
        } else {
            format!("i.job_id IN ({})", jobs.join(","))
        };
        Frames(format!("{} AND {among}", self.0))
    }

    /// How many there are, of those that also meet `also`.
    fn count_where(&self, db: &Connection, also: &str) -> Result<i64> {
        let sql = format!("SELECT COUNT(*) FROM images i WHERE {} AND {also}", self.0);
        scalar(db, &sql, [])
    }

    pub(crate) fn count(&self, db: &Connection) -> Result<i64> {
        self.count_where(db, "1")
    }

    pub(crate) fn albums(&self, db: &Connection) -> Result<i64> {
        let sql = format!(
            "SELECT COUNT(DISTINCT i.job_id) FROM images i WHERE {}",
            self.0
        );
        scalar(db, &sql, [])
    }

    pub(crate) fn size_bytes(&self, db: &Connection) -> Result<i64> {
        let sql = format!(
            "SELECT COALESCE(SUM(i.file_size),0) FROM images i WHERE {}",
            self.0
        );
        scalar(db, &sql, [])
    }

    /// When the first and the last of them were taken.
    pub(crate) fn taken(&self, db: &Connection) -> Result<(Value, Value)> {
        let sql = format!(
            "SELECT MIN(i.taken_at) AS first, MAX(i.taken_at) AS last
               FROM images i WHERE {}",
            self.0
        );
        let row = rows(db, &sql, [])?.pop().unwrap_or(Value::Null);
        Ok((row["first"].clone(), row["last"].clone()))
    }

    /// The seconds spent shooting, for each album with two timed photos or
    /// more: from its first photo to its last without the breaks of four hours
    /// and longer. A night between two days is not time at the track.
    pub(crate) fn shooting_times(&self, db: &Connection) -> Result<Vec<f64>> {
        let sql = format!(
            "SELECT SUM(CASE WHEN gap<{SESSION_BREAK_SECONDS} THEN gap ELSE 0 END) AS seconds FROM (
                 SELECT i.job_id AS job, i.taken_at - LAG(i.taken_at)
                        OVER (PARTITION BY i.job_id ORDER BY i.taken_at) AS gap
                   FROM images i WHERE {} AND i.taken_at IS NOT NULL
             ) WHERE gap IS NOT NULL GROUP BY job",
            self.0
        );
        Ok(rows(db, &sql, [])?
            .iter()
            .filter_map(|row| row["seconds"].as_f64())
            .collect())
    }

    /// How many have each number of stars. A hand star wins over any
    /// subject's; no star anywhere is zero, which is a value a sheet shows
    /// rather than an absence.
    pub(crate) fn stars(&self, db: &Connection) -> Result<Vec<Value>> {
        let sql = format!(
            "SELECT COALESCE(i.stars,
                            (SELECT MAX(d.stars) FROM detections d WHERE d.image_id=i.id),
                            0) AS value,
                    COUNT(*) AS count
               FROM images i WHERE {} GROUP BY value ORDER BY value",
            self.0
        );
        rows(db, &sql, [])
    }

    /// The albums whose every frame records all that a gear list needs: a
    /// camera, a lens, an ISO, an aperture, a shutter speed and a focal length.
    pub(crate) fn complete_albums(&self, db: &Connection) -> Result<Vec<i64>> {
        let sql = format!(
            "SELECT i.job_id AS job FROM images i WHERE {}
              GROUP BY i.job_id
             HAVING SUM(CASE WHEN i.camera IS NULL OR i.camera='' THEN 1 ELSE 0 END)=0
                AND SUM(CASE WHEN i.lens IS NULL OR i.lens='' THEN 1 ELSE 0 END)=0
                AND SUM(CASE WHEN i.iso IS NULL THEN 1 ELSE 0 END)=0
                AND SUM(CASE WHEN i.f_number IS NULL THEN 1 ELSE 0 END)=0
                AND SUM(CASE WHEN i.exposure_time IS NULL THEN 1 ELSE 0 END)=0
                AND SUM(CASE WHEN i.focal_length IS NULL THEN 1 ELSE 0 END)=0",
            self.0
        );
        Ok(rows(db, &sql, [])?
            .iter()
            .filter_map(|row| row["job"].as_i64())
            .collect())
    }

    /// How often each value of `column` was used, the most used first. Ties go
    /// to the smaller value, so a sheet does not flutter between two equally
    /// used lenses. `key` names the value in each row.
    fn used(&self, db: &Connection, column: &str, key: &str) -> Result<Vec<Value>> {
        let sql = format!(
            "SELECT i.{column} AS {key}, COUNT(*) AS count FROM images i
              WHERE {} AND i.{column} IS NOT NULL AND i.{column}<>''
              GROUP BY i.{column} ORDER BY count DESC, {key}",
            self.0
        );
        rows(db, &sql, [])
    }

    /// What they were taken with and how they were exposed.
    pub(crate) fn gear(&self, db: &Connection) -> Result<Value> {
        let cameras = self.used(db, "camera", "name")?;
        let lenses = self.used(db, "lens", "name")?;
        let f_numbers = self.used(db, "f_number", "value")?;
        let shutters = self.used(db, "exposure_time", "value")?;
        let isos = self.used(db, "iso", "value")?;
        let focal_lengths = self.used(db, "focal_length", "value")?;
        let most = |used: &[Value], key: &str| used.first().map_or(Value::Null, |v| v[key].clone());
        Ok(json!({
            "most_used": {
                "camera": most(&cameras, "name"),
                "lens": most(&lenses, "name"),
                "f_number": most(&f_numbers, "value"),
                "shutter": most(&shutters, "value"),
                "iso": most(&isos, "value"),
                "focal_length": most(&focal_lengths, "value"),
            },
            "cameras": cameras,
            "lenses": lenses,
            "f_numbers": f_numbers,
            "shutters": shutters,
            "isos": isos,
            "focal_lengths": focal_lengths,
        }))
    }

    /// How they came out: keepers, pans, bursts, sharpness and focus.
    pub(crate) fn outcome(&self, db: &Connection, blurred_below: f64) -> Result<Value> {
        let these = &self.0;
        let pans = scalar(
            db,
            &format!(
                "SELECT COUNT(DISTINCT d.image_id) FROM detections d
                   JOIN images i ON i.id=d.image_id
                  WHERE {these} AND COALESCE(d.panning,0)=1"
            ),
            [],
        )?;
        // A burst is the time burst grouping found: frames shot within the
        // album's gap of each other, per camera. It is what `regroup` reports.
        // The same burst number in two albums is two bursts; SQLite has no
        // tuple DISTINCT, hence the subquery.
        let bursts = scalar(
            db,
            &format!(
                "SELECT COUNT(*) FROM (
                     SELECT DISTINCT i.job_id, i.time_burst FROM images i
                      WHERE {these} AND i.time_burst IS NOT NULL
                 )"
            ),
            [],
        )?;
        let verdicts = rows(
            db,
            &format!(
                "SELECT d.sharpness_verdict AS verdict, COUNT(*) AS count
                   FROM detections d JOIN images i ON i.id=d.image_id
                  WHERE {these} AND d.sharpness_verdict IS NOT NULL
                  GROUP BY d.sharpness_verdict"
            ),
            [],
        )?;
        let verdict = |word: &str| -> i64 {
            verdicts
                .iter()
                .find(|row| row["verdict"].as_str() == Some(word))
                .and_then(|row| row["count"].as_i64())
                .unwrap_or(0)
        };
        let soft_focus = scalar(
            db,
            &format!(
                "SELECT COUNT(*) FROM images i WHERE {these}
                    AND i.af_sharpness IS NOT NULL AND i.af_sharpness < ?"
            ),
            params![blurred_below],
        )?;
        let (off_subject, no_subject) = self.missed_focus(db)?;
        Ok(json!({
            "pans": pans,
            "bursts": bursts,
            "blurred": verdict("blurred"),
            "soft": verdict("soft"),
            "sharp": verdict("sharp"),
            "af": {
                "frames": self.count(db)?,
                "missing": self.count_where(db, "i.af_x1 IS NULL")?,
                "off_subject": off_subject,
                "no_subject": no_subject,
                "soft": soft_focus,
            },
            "keepers": self.count_where(db, KEEPER)?,
            "rejected": self.count_where(db, REJECTED)?,
        }))
    }

    /// The frames whose focus area is on none of the subjects found, and those
    /// where none was found. Geometry needs the preview's size, which a
    /// scanned frame always has.
    fn missed_focus(&self, db: &Connection) -> Result<(i64, i64)> {
        let boxes = rows(
            db,
            &format!(
                "SELECT i.id, i.af_x1, i.af_y1, i.af_x2, i.af_y2, i.width, i.height,
                        d.x1 AS dx1, d.y1 AS dy1, d.x2 AS dx2, d.y2 AS dy2
                   FROM images i
              LEFT JOIN detections d ON d.image_id=i.id
                    AND COALESCE(d.region_type,'vehicle') IN ('vehicle','person')
                  WHERE {} AND i.af_x1 IS NOT NULL AND i.af_y1 IS NOT NULL
                    AND i.af_x2 IS NOT NULL AND i.af_y2 IS NOT NULL",
                self.0
            ),
            [],
        )?;
        // For each frame: a subject was found, and the focus is on one.
        let mut found: HashMap<i64, (bool, bool)> = HashMap::new();
        for row in boxes {
            let number = |key: &str| row[key].as_f64();
            let entry = found
                .entry(row["id"].as_i64().unwrap_or_default())
                .or_insert((false, false));
            let (Some(x1), Some(y1), Some(x2), Some(y2)) =
                (number("dx1"), number("dy1"), number("dx2"), number("dy2"))
            else {
                continue;
            };
            entry.0 = true;
            let af =
                ["af_x1", "af_y1", "af_x2", "af_y2"].map(|key| number(key).unwrap_or_default());
            let (w, h) = (
                number("width").unwrap_or_default(),
                number("height").unwrap_or_default(),
            );
            if w > 0.0 && h > 0.0 && holds_middle([x1 / w, y1 / h, x2 / w, y2 / h], af) {
                entry.1 = true;
            }
        }
        let off = found.values().filter(|(any, on)| *any && !on).count();
        let none = found.values().filter(|(any, _)| !any).count();
        Ok((off as i64, none as i64))
    }
}
