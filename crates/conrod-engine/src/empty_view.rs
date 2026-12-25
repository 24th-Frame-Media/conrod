//! The photos of a corner with nobody in it.
//!
//! A shoot of moving vehicles has them: the shutter went a moment before the
//! car came, or after it had gone. The fence behind is sharp, so every measure
//! of the photo alone gives it five stars, and among soft ones it would be the
//! burst's keeper. The rest of the album tells: other photos show the same
//! view with a car in it (`conrod_vision::sameview`).
//!
//! Only a photo the detector found no vehicle in is asked about, and only
//! against photos taken about the same time at the same focal length. A detail
//! (a badge, a wheel, a face in the crowd) shows a view no photo with a car
//! has, and stays what it is.
//!
//! The answer is kept in `images.empty_view`, and `flaw` turns it into the
//! photo's rating. It is NULL for a photo measured since the last look, and
//! one such photo has the whole album looked at again: what it shows may be
//! what another one is missing.
use crate::desktop::{rows, Desktop, Result};
use crate::{err, lock};
use conrod_core::profile::ShootPreset;
use conrod_core::settings::Settings;
use conrod_vision::imageops::Rgb;
use conrod_vision::sameview::{Asked, Likeness, View};
use rayon::prelude::*;
use serde_json::Value;
use std::collections::HashMap;
use std::path::PathBuf;

/// How far apart two photos may be taken: the light and the photographer move.
const WITHIN_S: f64 = 900.0;
/// How far two focal lengths may differ, as a share. Past it the same corner
/// is another size.
const ZOOM: f64 = 0.06;
/// How many photos with a vehicle one is compared with, the nearest in time...
const MOST: usize = 16;
/// ...and how many that were found empty themselves. They show what a car
/// hides in every other photo.
const MOST_EMPTY: usize = 8;

/// One photo of the album.
struct Photo {
    id: i64,
    thumb: PathBuf,
    taken: f64,
    zoom: f64,
    size: (i64, i64),
    /// Its subjects, in fractions of it.
    boxes: Vec<[f64; 4]>,
    /// A vehicle was found, and it is what the photo is of.
    vehicle: bool,
    /// Nothing was found but people who are not what it is of.
    nobody: bool,
    /// What the last look said.
    empty: bool,
}

impl Photo {
    fn view(&self) -> Option<View> {
        View::new(&Rgb::open(&self.thumb).ok()?, &self.boxes)
    }

    fn alike(&self, other: &Photo) -> bool {
        self.id != other.id
            && self.size == other.size
            && (self.taken - other.taken).abs() <= WITHIN_S
            && (other.zoom / self.zoom - 1.0).abs() < ZOOM
    }
}

/// A photo that may be empty, with what was learnt about it so far.
struct Open<'a> {
    photo: &'a Photo,
    likeness: Likeness,
    empties: usize,
}

impl<'a> Open<'a> {
    /// Compare it with the `most` nearest of `others`.
    fn compare(&mut self, others: &[&'a Photo], most: usize) -> usize {
        let mut near: Vec<&Photo> = others
            .iter()
            .copied()
            .filter(|other| self.photo.alike(other))
            .collect();
        let apart = |other: &Photo| (other.taken - self.photo.taken).abs();
        near.sort_by(|a, b| apart(a).total_cmp(&apart(b)).then(a.id.cmp(&b.id)));
        near.truncate(most);
        if near.is_empty() {
            return 0;
        }
        let Some(asked) = self.photo.view().map(Asked::new) else {
            return 0;
        };
        for other in near.iter().filter_map(|other| other.view()) {
            self.likeness.compare(&asked, &other);
        }
        near.len()
    }
}

/// Which of the album's photos show nothing but the view behind the cars of
/// the others.
fn find(photos: &[Photo]) -> Vec<i64> {
    let vehicles: Vec<&Photo> = photos.iter().filter(|photo| photo.vehicle).collect();
    let mut open: Vec<Open> = photos
        .iter()
        .filter(|photo| photo.nobody)
        .map(|photo| Open {
            photo,
            likeness: Likeness::default(),
            empties: 0,
        })
        .collect();
    open.par_iter_mut().for_each(|open| {
        open.compare(&vehicles, MOST);
    });
    let mut found = Vec::new();
    loop {
        let (empty, rest): (Vec<Open>, Vec<Open>) = open
            .into_iter()
            .partition(|open| open.likeness.nothing_new());
        if empty.is_empty() {
            return found;
        }
        let new: Vec<&Photo> = empty.iter().map(|open| open.photo).collect();
        found.extend(new.iter().map(|photo| photo.id));
        open = rest;
        open.par_iter_mut()
            .filter(|open| open.likeness.used() > 0)
            .for_each(|open| {
                open.empties += open.compare(&new, MOST_EMPTY - open.empties);
            });
    }
}

/// The album's photos, `None` when all of them were looked at since they were
/// measured.
fn photos(d: &Desktop, job: i64) -> Result<Option<Vec<Photo>>> {
    let images = rows(
        &lock(&d.reader),
        "SELECT id,thumb_path,taken_at,focal_length,width,height,empty_view FROM images \
         WHERE job_id=? AND status='done' AND COALESCE(copy_of,0)=0 ORDER BY taken_at,id",
        [job],
    )?;
    if images.iter().all(|row| !row["empty_view"].is_null()) {
        return Ok(None);
    }
    let mut subjects: HashMap<i64, Vec<([f64; 4], bool, bool)>> = HashMap::new();
    for row in rows(
        &lock(&d.reader),
        "SELECT d.image_id,d.x1,d.y1,d.x2,d.y2,COALESCE(d.region_type,'vehicle')='vehicle' AS vehicle,\
         COALESCE(d.bystander,0) AS bystander FROM detections d JOIN images i ON i.id=d.image_id \
         WHERE i.job_id=? AND COALESCE(d.region_type,'vehicle') NOT IN ('face','eye')",
        [job],
    )? {
        let edge = |name: &str| row[name].as_f64().unwrap_or_default();
        subjects
            .entry(row["image_id"].as_i64().unwrap_or_default())
            .or_default()
            .push((
                ["x1", "y1", "x2", "y2"].map(edge),
                row["vehicle"].as_i64() == Some(1),
                row["bystander"].as_i64() == Some(0),
            ));
    }
    let photo = |row: &Value| {
        let id = row["id"].as_i64()?;
        let (width, height) = (row["width"].as_i64()?, row["height"].as_i64()?);
        let across = [width, height, width, height].map(|edge| edge.max(1) as f64);
        let found = subjects.get(&id).map(Vec::as_slice).unwrap_or_default();
        Some(Photo {
            id,
            thumb: PathBuf::from(row["thumb_path"].as_str()?),
            taken: row["taken_at"].as_f64()?,
            zoom: row["focal_length"].as_f64().filter(|zoom| *zoom > 0.0)?,
            size: (width, height),
            boxes: found
                .iter()
                .map(|(edges, ..)| std::array::from_fn(|n| edges[n] / across[n]))
                .collect(),
            vehicle: found.iter().any(|(_, vehicle, kept)| *vehicle && *kept),
            nobody: found.iter().all(|(_, vehicle, kept)| !vehicle && !kept),
            empty: row["empty_view"].as_i64() == Some(1),
        })
    };
    Ok(Some(images.iter().filter_map(photo).collect()))
}

/// Look at an album whose photos were measured since the last look. Returns
/// whether the answer is another one for any of them, so their fault has to be
/// judged again.
pub(crate) fn look(d: &Desktop, job: i64, cfg: &Settings) -> Result<bool> {
    if !ShootPreset::parse(&cfg.scan_profile)
        .policy()
        .moving_vehicles()
    {
        return Ok(false);
    }
    let Some(photos) = photos(d, job)? else {
        return Ok(false);
    };
    let empty = find(&photos);
    let changed = photos
        .iter()
        .any(|photo| photo.empty != empty.contains(&photo.id));
    let db = lock(&d.db);
    let tx = db.unchecked_transaction().map_err(err)?;
    tx.execute(
        "UPDATE images SET empty_view=0 WHERE job_id=? AND status='done' AND empty_view IS NOT 0",
        [job],
    )
    .map_err(err)?;
    for id in &empty {
        tx.execute("UPDATE images SET empty_view=1 WHERE id=?", [id])
            .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use rusqlite::params;
    use serde_json::json;

    /// A photo of the place `seed`, with a car (left edge, of 420) on it or not.
    fn thumb(lib: &Lib, name: &str, seed: i64, car: Option<i64>) -> String {
        let noise = |x: i64, y: i64, size: i64, seed: i64| {
            let mut n = x.div_euclid(size) * 374_761_393
                + y.div_euclid(size) * 668_265_263
                + seed * 1_440_662_683;
            n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
            ((n ^ (n >> 16)) & 255) as u8
        };
        let picture = image::RgbImage::from_fn(420, 280, |x, y| {
            let (x, y) = (i64::from(x), i64::from(y));
            let view = noise(x, y, 14, seed) / 2 + noise(x, y, 33, seed) / 4;
            match car {
                Some(left) if (left..left + 110).contains(&x) && (130..190).contains(&y) => {
                    image::Rgb([200 + noise(x - left, y, 18, 9) / 5, 40, 40])
                }
                _ => image::Rgb([view, 30 + view, view / 2]),
            }
        });
        let path = lib.root.join(format!("thumb-{name}"));
        picture.save(&path).unwrap();
        path.to_string_lossy().into_owned()
    }

    /// One photo of the album, taken `at` seconds into it.
    fn photo(lib: &Lib, at: f64, seed: i64, car: Option<i64>) -> i64 {
        let name = format!("{at:05}.jpg");
        let image = lib.frame(&name, Some(1));
        let thumb = thumb(lib, &name, seed, car);
        lib.sql(
            "UPDATE images SET thumb_path=?,taken_at=?,focal_length=200,sharpness=0.97,\
             sharpness_whole=0.97,rating=0.97 WHERE id=?",
            params![thumb, 1.0e9 + at, image],
        );
        if let Some(left) = car {
            let across = |edge: i64| edge as f64 / 420.0 * 6000.0;
            let car = lib.detection(image, "vehicle", 0.75);
            lib.sql(
                "UPDATE detections SET x1=?,x2=?,y1=?,y2=? WHERE id=?",
                params![
                    across(left),
                    across(left + 110),
                    130.0 / 280.0 * 4000.0,
                    190.0 / 280.0 * 4000.0,
                    car
                ],
            );
        }
        image
    }

    /// Three cars through one corner, then the corner, then a detail elsewhere.
    fn corner(lib: &Lib) -> (i64, i64) {
        for (at, left) in [(0.0, 30), (0.4, 150), (0.8, 270)] {
            photo(lib, at, 1, Some(left));
        }
        (photo(lib, 1.2, 1, None), photo(lib, 60.0, 5, None))
    }

    fn flaw(lib: &Lib, image: i64) -> Option<String> {
        lib.one("SELECT flaw FROM images WHERE id=?", [image])
    }

    #[test]
    fn the_corner_after_the_cars_is_worth_one_star_and_never_the_keeper() {
        let lib = Lib::new("empty-view");
        let (empty, detail) = corner(&lib);
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(flaw(&lib, empty).as_deref(), Some("empty"));
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [empty]);
        assert_eq!(rating, crate::flaw::EMPTY_CAP);
        let pick: Option<i64> = lib.one("SELECT burst_pick FROM images WHERE id=?", [empty]);
        assert_ne!(pick, Some(1));
        // A close-up of a badge has no car in it either, and is no empty view.
        assert_eq!(flaw(&lib, detail), None);
        let rating: f64 = lib.one("SELECT rating FROM images WHERE id=?", [detail]);
        assert_eq!(rating, 0.97);
        // A re-score reads the same answer.
        crate::rescore::rate_frames(lib.d(), lib.job, &Settings::default()).unwrap();
        assert_eq!(flaw(&lib, empty).as_deref(), Some("empty"));
    }

    #[test]
    fn a_car_nobody_found_is_not_an_empty_view() {
        let lib = Lib::new("empty-view-missed");
        corner(&lib);
        let missed = photo(&lib, 1.6, 1, Some(210));
        lib.sql("DELETE FROM detections WHERE image_id=?", [missed]);
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(flaw(&lib, missed), None);
    }

    #[test]
    fn an_album_is_looked_at_again_only_after_a_photo_was_measured() {
        let lib = Lib::new("empty-view-once");
        let (empty, _) = corner(&lib);
        let cfg = Settings::default();
        assert!(look(lib.d(), lib.job, &cfg).unwrap(), "something was found");
        assert!(
            photos(lib.d(), lib.job).unwrap().is_none(),
            "nothing is new"
        );
        assert!(!look(lib.d(), lib.job, &cfg).unwrap());
        lib.sql("UPDATE images SET empty_view=NULL WHERE id=?", [empty]);
        assert!(photos(lib.d(), lib.job).unwrap().is_some());
        assert!(look(lib.d(), lib.job, &cfg).unwrap());
        assert!(photos(lib.d(), lib.job).unwrap().is_none());
    }

    #[test]
    fn a_shoot_where_nothing_drives_past_has_no_empty_views() {
        let lib = Lib::new("empty-view-meet");
        let (empty, _) = corner(&lib);
        lib.run(
            "update_job_settings",
            json!({ "jobId": lib.job, "patch": { "scan_profile": "motorsport-meet" } }),
        )
        .unwrap();
        lib.wait_idle();
        lib.d().regroup(lib.job).unwrap();
        assert_eq!(flaw(&lib, empty), None);
    }
}
