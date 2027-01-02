//! What Conrod writes into an album's files, and the writing of it.
//!
//! Stars, a colour label, keywords, a caption and Greycard's flag are worked
//! out once for each photo, from the verdict Review shows ([`crate::verdict`])
//! and the album's settings. The write, the look ahead of it in the Export
//! sheet and the Lightroom package all start from [`photos`], so they cannot
//! say different things of one photo.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use conrod_core::analysis::VehicleAnalysis;
use conrod_core::keywords::{self, KeywordOptions};
use conrod_core::mapping::NumberMap;
use conrod_core::models;
use conrod_core::settings::Settings;
use conrod_core::tasks::Task;
use conrod_io::writer::{Before, MetadataWriter, Rule, Rules, Values, Written};
use rusqlite::params;
use serde_json::{json, Value};

use crate::desktop::{rows, Desktop};
use crate::review_types::{self, ReviewDetection, ReviewFrame};
use crate::verdict::{self, Verdict};
use crate::{err, lock, now, setup};

type Result<T> = std::result::Result<T, String>;

/// The operation of a write somebody asked for.
pub(crate) const ASKED: &str = "Writing metadata";
/// The operation of the one that follows a scan by itself.
pub(crate) const AUTOMATIC: &str = "Applying stars and picks";

/// So many files in a row that cannot be written are a drive that is full,
/// gone or read-only, and the rest would fare no better.
const HOPELESS: usize = 25;
/// How often a write goes back to the photos that were marked in Review while
/// it ran.
const ROUNDS: usize = 3;

/// The shell turns this on: only the desktop app applies verdicts by itself,
/// so the CLI and the tests never write a file they were not asked to.
static AUTO_APPLY: AtomicBool = AtomicBool::new(false);

pub fn enable_auto_apply() {
    AUTO_APPLY.store(true, Ordering::Release);
}

pub(crate) fn auto_apply_enabled() -> bool {
    AUTO_APPLY.load(Ordering::Acquire)
}

/// Tests only: the shell's own switch, so a scan test can prove the
/// read-only gate against the same flag production reads.
#[cfg(test)]
pub(crate) fn set_auto_apply_enabled(on: bool) {
    AUTO_APPLY.store(on, Ordering::Release);
}

// --- what is decided ----------------------------------------------------------

/// What the photographer has said of a photo by hand. A write reads it with the
/// album and again just before it touches the file: Review stays open the while.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Hand {
    stars: Option<i64>,
    picked: bool,
    rejected: bool,
    /// Another photo of its burst is picked by hand, which takes the engine's
    /// own pick away.
    burst: bool,
}

/// One photo as it is decided, for its file and for Lightroom.
pub(crate) struct Photo {
    pub frame: ReviewFrame,
    pub subjects: Vec<ReviewDetection>,
    pub verdict: Verdict,
    /// By hand, else by measure; none for a photo that has neither.
    pub stars: Option<i64>,
    /// The colour label, in the word every program uses for it.
    pub label: Option<&'static str>,
    hand: Hand,
}

/// The colour a setting's word stands for; none for "None".
fn colour(name: &str) -> Option<&'static str> {
    match name.trim().to_ascii_lowercase().as_str() {
        "red" => Some("Red"),
        "yellow" => Some("Yellow"),
        "green" => Some("Green"),
        "blue" => Some("Blue"),
        "purple" => Some("Purple"),
        _ => None,
    }
}

/// The label a photo gets, by the colours the settings name.
pub fn label_for(
    verdict: Verdict,
    stars: Option<i64>,
    settings: &Settings,
) -> Option<&'static str> {
    colour(match (verdict, stars) {
        (Verdict::Rejected, _) => &settings.low_star_label,
        (Verdict::Keeper, _) => &settings.pick_label,
        (_, Some(4..)) => &settings.high_star_label,
        (_, Some(3)) => &settings.mid_star_label,
        (_, Some(1..=2)) => &settings.low_star_label,
        _ => return None,
    })
}

/// The album's photos, judged as Review judges them. Two settings hold some of
/// that back: what the engine alone rejects or suggests stays in Conrod when
/// they are off.
pub(crate) fn photos(d: &Desktop, job: i64, settings: &Settings) -> Result<Vec<Photo>> {
    let (frames, detections) = {
        let db = lock(&d.reader);
        (
            review_types::frames(&db, job)?,
            review_types::detections(&db, job, false)?,
        )
    };
    let mut subjects: HashMap<i64, Vec<ReviewDetection>> = HashMap::new();
    for detection in detections {
        subjects
            .entry(detection.image_id)
            .or_default()
            .push(detection);
    }
    let verdicts = verdict::verdicts(&frames, &subjects);
    let bursts: HashSet<i64> = frames
        .iter()
        .filter(|frame| frame.picked != 0 && frame.rejected == 0)
        .filter_map(|frame| frame.burst_key)
        .collect();
    Ok(frames
        .into_iter()
        .zip(verdicts)
        .filter(|(frame, _)| frame.status == "done")
        .map(|(frame, verdict)| {
            let verdict = match verdict {
                Verdict::Rejected if frame.rejected == 0 && !settings.respect_culling => {
                    Verdict::Undecided
                }
                Verdict::Keeper if frame.picked == 0 && !settings.mark_burst_picks => {
                    Verdict::Undecided
                }
                verdict => verdict,
            };
            let stars = Some(verdict::frame_stars(&frame)).filter(|stars| *stars > 0);
            Photo {
                label: label_for(verdict, stars, settings),
                stars,
                verdict,
                hand: Hand {
                    stars: frame.manual_stars,
                    picked: frame.picked != 0,
                    rejected: frame.rejected != 0,
                    burst: frame.burst_key.is_some_and(|key| bursts.contains(&key)),
                },
                subjects: subjects.remove(&frame.id).unwrap_or_default(),
                frame,
            }
        })
        .collect())
}

fn hand_now(d: &Desktop, image: i64) -> Result<Hand> {
    let found = rows(
        &lock(&d.reader),
        "SELECT COALESCE(i.stars,(SELECT max(d.stars) FROM detections d WHERE d.image_id=i.id)) AS stars,
                i.picked, i.rejected,
                EXISTS(SELECT 1 FROM images p
                        WHERE p.job_id=i.job_id AND p.burst_key=i.burst_key
                          AND COALESCE(p.picked,0)=1 AND COALESCE(p.rejected,0)=0
                          AND COALESCE(p.copy_of,0)=0) AS burst
           FROM images i WHERE i.id=?",
        [image],
    )?;
    let row = found.first().ok_or("The photo is no longer in the album")?;
    let on = |key: &str| row[key].as_i64().unwrap_or(0) != 0;
    Ok(Hand {
        stars: row["stars"].as_i64(),
        picked: on("picked"),
        rejected: on("rejected"),
        burst: on("burst"),
    })
}

/// Whether a photo still is as it was judged. `false` means it was marked in
/// Review since, and that the marks come first.
pub(crate) fn stands(d: &Desktop, photo: &Photo) -> Result<bool> {
    Ok(photo.hand == hand_now(d, photo.frame.id)?)
}

// --- what its file is to say --------------------------------------------------

/// What was read of a photo's subjects, structured for Lightroom's Metadata panel.
pub(crate) struct SubjectFields {
    pub number: Option<String>,
    pub driver: Option<String>,
    pub team: Option<String>,
    pub car_collections: Vec<String>,
}

/// The parts of the settings that turn a photo's subjects into words.
pub(crate) struct Words {
    entries: Option<Arc<conrod_core::entrylist::EntryList>>,
    /// The album's entry list group or class.
    group: String,
    numbers: Option<NumberMap>,
    options: KeywordOptions,
    pick: String,
    caption: bool,
    use_dealer_tagger: bool,
    dealer_drive_side: String,
    single_vehicle: bool,
    dealer_plate: Option<String>,
}

impl Words {
    fn dealer_plate(d: &Desktop, job: i64, settings: &Settings) -> Option<String> {
        let workflow =
            conrod_core::profile::ShootPreset::parse(&settings.scan_profile).workflow(settings);
        workflow
            .is_single_vehicle()
            .then(|| d.dealer_car_info(job).ok().map(|info| info.plate))
            .flatten()
    }

    fn for_job(d: &Desktop, job: i64, settings: &Settings) -> Result<Words> {
        let numbers = crate::catalog::mapping(&d.root, settings)?;
        let dealer_plate = Words::dealer_plate(d, job, settings);
        Ok(Words::with(numbers, settings, dealer_plate))
    }

    /// As [`Words::for_job`], but an entry list that cannot be read only costs
    /// the words that come from it. True says that this happened.
    pub(crate) fn even_without_entry_list(
        d: &Desktop,
        job: i64,
        settings: &Settings,
    ) -> (Words, bool) {
        let dealer_plate = Words::dealer_plate(d, job, settings);
        match crate::catalog::mapping(&d.root, settings) {
            Ok(numbers) => (Words::with(numbers, settings, dealer_plate), false),
            Err(_) => (Words::with(None, settings, dealer_plate), true),
        }
    }

    fn with(
        numbers: Option<NumberMap>,
        settings: &Settings,
        dealer_plate: Option<String>,
    ) -> Words {
        let workflow =
            conrod_core::profile::ShootPreset::parse(&settings.scan_profile).workflow(settings);
        Words {
            entries: crate::analyze::entries_for(settings),
            group: settings.entry_group.clone(),
            numbers,
            options: KeywordOptions {
                prefix: settings.keyword_prefix.clone(),
                write_plate: settings.write_plate_keyword,
            },
            pick: format!("{}Pick", settings.keyword_prefix),
            caption: settings.write_caption,
            use_dealer_tagger: settings.use_dealer_tagger,
            dealer_drive_side: settings.dealer_drive_side().to_string(),
            single_vehicle: workflow.is_single_vehicle(),
            dealer_plate: dealer_plate
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty()),
        }
    }

    /// What was read of the photo's subjects, as its file is to tell it. A
    /// rejected photo tells nothing of them.
    fn read(&self, photo: &Photo) -> Vec<VehicleAnalysis> {
        let rejected = photo.verdict == Verdict::Rejected;
        photo
            .subjects
            .iter()
            .filter(|subject| {
                !rejected
                    && subject.rejected == 0
                    && match subject.region_type.as_deref().unwrap_or("vehicle") {
                        "vehicle" => true,
                        // A jersey read off a player.
                        "person" => subject.number.is_some(),
                        _ => false,
                    }
            })
            .map(|subject| {
                let mut attributes = crate::edits::attributes_of(subject.attributes.as_deref());
                if let Some(list) = self.entries.as_deref() {
                    let number = subject.number.as_deref();
                    conrod_core::reconcile::reconcile(
                        list,
                        &mut attributes,
                        number,
                        Some(&self.group),
                    );
                }
                let mut read = VehicleAnalysis::from_map(&attributes);
                read.plate = subject.plate.clone().or(read.plate);
                read.race_number = subject.number.clone().or(read.race_number);
                read
            })
            .collect()
    }

    /// The keywords the photo's file gets for what is in it, apart from the
    /// "Pick" of a keeper. The same words go to Lightroom.
    pub(crate) fn subject_keywords(&self, photo: &Photo) -> Vec<String> {
        keywords::for_frame(&self.read(photo), &self.options, self.numbers.as_ref())
    }

    /// Structured competitor details (`number`, `driver`, `team`) and optional
    /// per-car collection labels for Lightroom's custom Metadata fields.
    pub(crate) fn subject_fields(&self, photo: &Photo) -> SubjectFields {
        let subjects = self.read(photo);
        let join_unique = |pick: fn(&VehicleAnalysis) -> Option<&str>| -> Option<String> {
            let mut seen = HashSet::new();
            let mut out = Vec::new();
            for s in &subjects {
                if let Some(val) = pick(s).map(str::trim).filter(|v| !v.is_empty()) {
                    if seen.insert(val.to_ascii_lowercase()) {
                        out.push(val.to_string());
                    }
                }
            }
            (!out.is_empty()).then(|| out.join(", "))
        };
        let mut car_collections = Vec::new();
        let mut seen_collections = HashSet::new();
        for s in &subjects {
            let num = s
                .race_number
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty());
            let driver = s.driver.as_deref().map(str::trim).filter(|v| !v.is_empty());
            let name = match (num, driver) {
                (Some(n), Some(d)) => Some(format!("#{n} {d}")),
                (Some(n), None) => Some(format!("#{n}")),
                (None, Some(d)) => Some(d.to_string()),
                (None, None) => None,
            };
            if let Some(name) = name {
                if seen_collections.insert(name.to_ascii_lowercase()) {
                    car_collections.push(name);
                }
            }
        }
        SubjectFields {
            number: join_unique(|s| s.race_number.as_deref()),
            driver: join_unique(|s| s.driver.as_deref()),
            team: join_unique(|s| s.team.as_deref()),
            car_collections,
        }
    }

    fn values(&self, photo: &Photo) -> Values {
        let rejected = photo.verdict == Verdict::Rejected;
        let read = self.read(photo);
        let mut keywords = keywords::for_frame(&read, &self.options, self.numbers.as_ref());
        if photo.verdict == Verdict::Keeper {
            keywords.push(self.pick.clone());
        }
        if !rejected {
            if let Some(tag) =
                conrod_core::dealer::DealerTag::from_json(photo.frame.dealer_tag.as_deref())
            {
                if tag.confirmed
                    || (self.use_dealer_tagger && tag.prob >= conrod_core::dealer::HIGH_CONF)
                {
                    for kw in tag.xmp_keywords(&self.dealer_drive_side) {
                        if !keywords.contains(&kw) {
                            keywords.push(kw);
                        }
                    }
                }
                if self.single_vehicle && tag.flags.plate_visible && self.options.write_plate {
                    if let Some(plate) = self.dealer_plate.as_deref() {
                        let kw = format!("{}{plate}", self.options.prefix);
                        if !keywords.contains(&kw) {
                            keywords.push(kw);
                        }
                    }
                }
            }
        }
        Values {
            rating: if rejected { Some(-1) } else { photo.stars },
            label: photo.label.map(str::to_string),
            keywords,
            caption: Some(keywords::caption_for(&read))
                .filter(|caption| self.caption && !caption.is_empty()),
            flag: match photo.verdict {
                Verdict::Keeper => Some("pick".into()),
                Verdict::Rejected => Some("reject".into()),
                Verdict::Undecided => None,
            },
            by_hand: photo.hand.rejected || photo.hand.stars.is_some(),
        }
    }
}

fn rules_of(settings: &Settings, embed_in_raw: bool) -> Rules {
    let rule = |on: bool, over: bool| match (on, over) {
        (false, _) => Rule::Off,
        (true, false) => Rule::Fill,
        (true, true) => Rule::Replace,
    };
    Rules {
        rating: rule(settings.write_rating, settings.overwrite_rating),
        label: rule(settings.write_label, settings.overwrite_label),
        caption: rule(settings.write_caption, settings.overwrite_caption),
        flag: rule(settings.greycard_sync || crate::greycard::found(), false),
        sidecar: settings.write_sidecar_for_raw && !embed_in_raw,
    }
}

/// One photo, what its file is to say, and what is known of the file.
struct Plan {
    photo: Photo,
    path: PathBuf,
    wanted: Values,
    rules: Rules,
    before: Before,
}

fn plans(d: &Desktop, job: i64, settings: &Settings, embed_in_raw: bool) -> Result<Vec<Plan>> {
    let words = Words::for_job(d, job, settings)?;
    let rules = rules_of(settings, embed_in_raw);
    let mut known: HashMap<i64, Before> = rows(
        &lock(&d.reader),
        "SELECT i.id,w.said AS written,i.written_at,i.rating_in_file
           FROM images i LEFT JOIN written_files w ON w.path=i.path WHERE i.job_id=?",
        [job],
    )?
    .iter()
    .filter_map(|row| {
        let written = row["written"]
            .as_str()
            .and_then(|w| serde_json::from_str(w).ok());
        let before = Before {
            written,
            at: row["written_at"].as_f64(),
            star: row["rating_in_file"].as_i64(),
        };
        Some((row["id"].as_i64()?, before))
    })
    .collect();
    let photos = photos(d, job, settings)?;
    // A RAW file and the camera's JPEG of it share one name, and so one
    // sidecar. Greycard reads such a one only while it holds nothing but stars
    // and a label.
    let shot = |path: &str| {
        Path::new(path)
            .with_extension("")
            .to_string_lossy()
            .to_lowercase()
    };
    let mut shots: HashMap<String, usize> = HashMap::new();
    for photo in &photos {
        *shots.entry(shot(&photo.frame.path)).or_default() += 1;
    }
    Ok(photos
        .into_iter()
        .map(|photo| {
            let paired = shots
                .get(&shot(&photo.frame.path))
                .is_some_and(|files| *files > 1);
            Plan {
                path: PathBuf::from(&photo.frame.path),
                wanted: words.values(&photo),
                rules: Rules {
                    flag: if paired { Rule::Off } else { rules.flag },
                    ..rules
                },
                before: known.remove(&photo.frame.id).unwrap_or_default(),
                photo,
            }
        })
        .collect())
}

/// Keep what a photo's file says now that is Conrod's.
fn remember(d: &Desktop, photo: &Photo, written: &Written) -> Result<()> {
    let record = serde_json::to_string(written).map_err(err)?;
    lock(&d.db)
        .execute(
            "INSERT INTO written_files(path,said) VALUES(?,?)
             ON CONFLICT(path) DO UPDATE SET said=excluded.said",
            params![photo.frame.path, record],
        )
        .map_err(err)?;
    Ok(())
}

// --- the look ahead -----------------------------------------------------------

/// What a write would put into each file, for the Export sheet. Touches no
/// photo. To say which files it would change (`compare`) it reads the sidecars
/// that are not as Conrod last wrote them; without that it only knows what
/// Conrod has to say.
pub fn preview(d: &Desktop, job: i64, compare: bool) -> Result<Value> {
    crate::library::require_job(d, job)?;
    let settings = crate::operations::settings(d, job)?;
    let root: String = lock(&d.reader)
        .query_row("SELECT root FROM jobs WHERE id=?", [job], |row| row.get(0))
        .map_err(err)?;
    let plans = plans(d, job, &settings, false)?;
    let mut changed = 0;
    let photos: Vec<Value> = plans
        .iter()
        .map(|plan| {
            let look = compare
                .then(|| MetadataWriter::look(&plan.path, &plan.wanted, &plan.rules, &plan.before))
                .flatten();
            // Only ExifTool can say it of a JPEG.
            let change = look.as_ref().is_none_or(|look| look.changed);
            changed += i64::from(change);
            if let Some(look) = look.as_ref().filter(|look| !look.changed) {
                if plan.before.written.as_ref() != Some(&look.written) {
                    let _ = remember(d, &plan.photo, &look.written);
                }
            }
            let name = plan.path.strip_prefix(&root).unwrap_or(&plan.path);
            let stars = plan.wanted.rating.filter(|stars| *stars > 0);
            let written = look
                .map(|look| look.written)
                .or(plan.before.written.clone());
            json!({
                "id": plan.photo.frame.id,
                "name": name.to_string_lossy(),
                "thumb": plan.photo.frame.thumb_path,
                "verdict": plan.photo.verdict,
                "stars": stars,
                "label": plan.wanted.label,
                "keywords": plan.wanted.keywords,
                "caption": plan.wanted.caption,
                "change": compare.then_some(change),
                "keeps": written.map(|written| written.kept).unwrap_or_default(),
            })
        })
        .collect();
    let beside = plans
        .iter()
        .filter(|plan| plan.rules.beside(&plan.path))
        .count();
    Ok(json!({
        "photos": photos,
        "changed": compare.then_some(changed),
        "beside": beside,
        "stars": settings.write_rating,
        "label": settings.write_label,
        "caption": settings.write_caption,
    }))
}

// --- the write ------------------------------------------------------------------

/// How a write was asked for.
#[derive(Debug, Clone, Copy, Default)]
pub struct Order {
    /// Say what would be written and touch nothing.
    pub dry_run: bool,
    /// Put a RAW file's words inside it rather than beside.
    pub embed_in_raw: bool,
    /// Nobody asked: a scan just ended.
    pub automatic: bool,
}

#[derive(Default)]
struct Tally {
    written: usize,
    /// The first file that could not be written, with why, and how many.
    failure: Option<String>,
    failures: usize,
    in_a_row: usize,
    /// Files whose marks could not be carried into darktable's sidecar.
    dt_warnings: usize,
}

impl Tally {
    fn failed(&mut self, path: &Path, why: impl std::fmt::Display) {
        self.failures += 1;
        self.in_a_row += 1;
        self.failure
            .get_or_insert_with(|| format!("{}: {why}", path.display()));
    }

    /// What the task ends on.
    fn outcome(self, total: usize, task: &Task) -> Result<()> {
        let mut detail = format!("{} of {total} files written", self.written);
        if self.dt_warnings > 0 {
            detail.push_str(&format!(
                ". darktable may still show the old stars for {} {}.",
                self.dt_warnings,
                if self.dt_warnings == 1 {
                    "photo"
                } else {
                    "photos"
                }
            ));
        }
        task.detail(detail);
        let rest = if self.in_a_row >= HOPELESS {
            ". The others were not tried"
        } else {
            ""
        };
        match self.failure {
            None => Ok(()),
            Some(first) if self.failures == 1 => Err(first),
            Some(first) => Err(format!(
                "{first}, and {} more like it{rest}",
                self.failures - 1
            )),
        }
    }
}

/// Put what is decided about an album into its files, in the background.
pub fn write(d: &Arc<Desktop>, job: i64, order: Order) -> Result<Value> {
    let settings = crate::operations::settings(d, job)?;
    if d.status()["activeJob"].as_i64() == Some(job) {
        return Err("Finish or stop scanning this album before writing metadata".into());
    }
    let kind = if order.automatic { AUTOMATIC } else { ASKED };
    crate::operations::launch(d, job, kind, move |d, stop, task| {
        run(d, job, &settings, order, stop, task)
    })
}

fn exiftool() -> String {
    models::exiftool().map_or_else(|| "exiftool".into(), |p| p.to_string_lossy().into_owned())
}

fn run(
    d: &Desktop,
    job: i64,
    settings: &Settings,
    order: Order,
    stop: &AtomicBool,
    task: &Task,
) -> Result<()> {
    let mut plans = plans(d, job, settings, order.embed_in_raw)?;
    let total = plans.len();
    let folders: BTreeSet<PathBuf> = plans
        .iter()
        .filter_map(|plan| plan.path.parent().map(Path::to_path_buf))
        .collect();
    // A sidecar needs nothing but this program.
    if !order.dry_run && plans.iter().any(|plan| !plan.rules.beside(&plan.path)) {
        setup::ensure(&d.hub, stop, setup::WRITE)?;
    }
    let mut writer = MetadataWriter::new(exiftool());
    let mut tally = Tally::default();
    for round in 0..ROUNDS {
        let mut moved: HashSet<i64> = HashSet::new();
        for (at, plan) in plans.iter().enumerate() {
            if stop.load(Ordering::Relaxed) || tally.in_a_row >= HOPELESS {
                break;
            }
            if round == 0 {
                let name = plan.path.file_name().unwrap_or_default();
                task.detail(name.to_string_lossy());
                task.progress((at + 1) as u64, total as u64);
            }
            if order.dry_run {
                let words = plan.wanted.keywords.join(", ");
                d.hub
                    .note(format!("Dry run: {}: {words}", plan.path.display()));
                continue;
            }
            let image = plan.photo.frame.id;
            // Marked in Review since it was judged: that is the photographer's
            // last word, so it is judged anew once the others are written.
            if !stands(d, &plan.photo)? {
                moved.insert(image);
                continue;
            }
            match writer.write(&plan.path, &plan.wanted, &plan.rules, &plan.before) {
                Ok(done) => {
                    tally.in_a_row = 0;
                    tally.written += usize::from(done.changed);
                    if let Some(warning) = &done.warning {
                        tally.dt_warnings += 1;
                        d.hub.note(format!("{}: {warning}", plan.path.display()));
                    }
                    if plan.before.written.as_ref() != Some(&done.written) {
                        remember(d, &plan.photo, &done.written)?;
                    }
                    if done.changed || plan.before.at.is_none() {
                        lock(&d.db)
                            .execute(
                                "UPDATE images SET written_at=? WHERE id=?",
                                params![now(), image],
                            )
                            .map_err(err)?;
                    }
                }
                Err(e) => tally.failed(&plan.path, e),
            }
        }
        if moved.is_empty() || stop.load(Ordering::Relaxed) {
            break;
        }
        plans = self::plans(d, job, settings, order.embed_in_raw)?;
        plans.retain(|plan| moved.contains(&plan.photo.frame.id));
    }
    if tally.written > 0 && settings.greycard_sync {
        let folders: Vec<PathBuf> = folders.into_iter().collect();
        crate::greycard::follow(&d.hub, folders);
    }
    // No file carries Lightroom's own pick flag: its plug-in sets it.
    let bridge = lock(&d.settings).lightroom_bridge;
    // An album that came from Lightroom got its results when its scan ended,
    // just before this write: a second package would only be the same again.
    let sent_at_scan_end =
        order.automatic && crate::lightroom_requests::came_from_lightroom(d, job);
    let sent = if bridge && !order.dry_run && !stop.load(Ordering::Relaxed) && !sent_at_scan_end {
        crate::lightroom::export(d, job).map(|_| ())
    } else {
        Ok(())
    };
    tally.outcome(total, task).and(sent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use conrod_io::writer::sidecar_for;
    use conrod_io::xmp::{self, Packet};

    /// An album of RAW files that are really there.
    fn album(name: &str, files: &[&str]) -> (Lib, Vec<i64>) {
        let lib = Lib::new(name);
        let ids = files
            .iter()
            .map(|file| {
                std::fs::write(lib.root.join(file), b"raw").unwrap();
                let image = lib.frame(file, None);
                lib.sql("UPDATE images SET rating=0.9 WHERE id=?", [image]);
                image
            })
            .collect();
        (lib, ids)
    }

    fn patch(lib: &Lib, patch: Value) {
        lib.run(
            "update_job_settings",
            json!({"jobId": lib.job, "patch": patch}),
        )
        .unwrap();
    }

    fn write_out(lib: &Lib) -> Value {
        lib.run("write", json!({"jobId": lib.job})).unwrap();
        lib.wait_idle();
        lib.task("Writing metadata")
    }

    fn said(lib: &Lib, file: &str) -> Packet {
        let text = std::fs::read_to_string(sidecar_for(&lib.root.join(file))).unwrap();
        xmp::read(&text).unwrap()
    }

    #[test]
    fn stars_and_verdicts_choose_the_colours_the_settings_name() {
        let mut settings = Settings::default();
        let label = |verdict, stars, settings: &Settings| label_for(verdict, stars, settings);
        use Verdict::{Keeper, Rejected, Undecided};
        assert_eq!(label(Keeper, Some(3), &settings), Some("Blue"));
        assert_eq!(label(Rejected, Some(5), &settings), Some("Red"));
        assert_eq!(label(Undecided, Some(5), &settings), Some("Green"));
        assert_eq!(label(Undecided, Some(4), &settings), Some("Green"));
        assert_eq!(label(Undecided, Some(3), &settings), Some("Yellow"));
        assert_eq!(label(Undecided, Some(1), &settings), Some("Red"));
        assert_eq!(label(Undecided, None, &settings), None, "never measured");
        settings.pick_label = "Purple".into();
        settings.mid_star_label = "None".into();
        settings.low_star_label = "Yellow".into();
        assert_eq!(label(Keeper, None, &settings), Some("Purple"));
        assert_eq!(label(Undecided, Some(3), &settings), None);
        assert_eq!(label(Rejected, None, &settings), Some("Yellow"));
    }

    /// What Review shows is what lands in the files, and a change of mind
    /// follows it there.
    #[test]
    fn the_files_say_what_review_shows() {
        let (lib, ids) = album("files", &["keep.CR3", "soft.CR3", "fence.CR3", "plain.CR3"]);
        patch(&lib, json!({"greycard_sync": false}));
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [ids[0]]);
        // Rejected in Review by a fault of the photo and by a subject that is
        // only passing through: neither is a cull of every subject.
        lib.sql(
            "UPDATE images SET flaw='blurred',burst_pick=1 WHERE id=?",
            [ids[1]],
        );
        let passing = lib.detection(ids[2], "vehicle", 0.9);
        lib.sql("UPDATE detections SET bystander=1 WHERE id=?", [passing]);
        let car = lib.detection(ids[0], "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET number='12',attributes='{\"make\":\"Ford\"}' WHERE id=?",
            [car],
        );

        let task = write_out(&lib);
        assert_eq!(task["state"], "done", "{task}");
        assert_eq!(task["detail"], "4 of 4 files written");
        let keep = said(&lib, "keep.CR3");
        assert_eq!(
            (keep.rating.as_deref(), keep.label.as_deref()),
            (Some("4"), Some("Blue"))
        );
        let words = keep.keywords.unwrap();
        assert!(["12", "Car 12", "Ford", "Pick"]
            .iter()
            .all(|w| words.contains(&w.to_string())));
        for rejected in ["soft.CR3", "fence.CR3"] {
            let packet = said(&lib, rejected);
            assert_eq!(packet.rating.as_deref(), Some("-1"), "{rejected}");
            assert_eq!(packet.label.as_deref(), Some("Red"));
        }
        assert_eq!(said(&lib, "plain.CR3").label.as_deref(), Some("Green"));

        // Nothing new, nothing written.
        assert_eq!(write_out(&lib)["detail"], "0 of 4 files written");

        // The pick goes to another, the number was wrong, a reject is undone.
        lib.sql(
            "UPDATE images SET burst_pick=0,rating=0.75 WHERE id=?",
            [ids[0]],
        );
        lib.sql("UPDATE detections SET number='7' WHERE id=?", [car]);
        lib.run("mark", json!({"imageId": ids[1], "stars": 5}))
            .unwrap();
        lib.run("mark", json!({"imageId": ids[3], "picked": true}))
            .unwrap();
        assert_eq!(write_out(&lib)["detail"], "3 of 4 files written");
        let keep = said(&lib, "keep.CR3");
        assert_eq!(
            (keep.rating.as_deref(), keep.label.as_deref()),
            (Some("3"), Some("Yellow"))
        );
        let words = keep.keywords.unwrap();
        assert!(words.contains(&"Car 7".to_string()), "{words:?}");
        assert!(
            !words.iter().any(|w| w == "Car 12" || w == "Pick"),
            "{words:?}"
        );
        assert_eq!(said(&lib, "soft.CR3").rating.as_deref(), Some("5"));
        assert_eq!(said(&lib, "plain.CR3").label.as_deref(), Some("Blue"));
    }

    #[test]
    fn dealer_tag_writes_hierarchical_xmp_and_plate_flag() {
        let (lib, ids) = album("dealer-xmp", &["front34.CR3", "med.CR3"]);
        patch(
            &lib,
            json!({"greycard_sync": false, "scan_profile": "auto-dealer", "use_dealer_tagger": true, "dealer_drive_side": "rhd"}),
        );
        let high = json!({
            "tag": "ext_front34",
            "prob": 0.91,
            "side": "R",
            "side_prob": 0.94,
            "flags": {"plate_visible": true, "reflection": false, "people": false},
            "top3": [{"tag": "ext_front34", "prob": 0.91}],
            "confirmed": false
        });
        let med = json!({
            "tag": "ext_rear",
            "prob": 0.65,
            "flags": {"plate_visible": false, "reflection": false, "people": false},
            "top3": [{"tag": "ext_rear", "prob": 0.65}],
            "confirmed": false
        });
        lib.sql(
            "UPDATE images SET dealer_tag=? WHERE id=?",
            params![high.to_string(), ids[0]],
        );
        lib.sql(
            "UPDATE images SET dealer_tag=? WHERE id=?",
            params![med.to_string(), ids[1]],
        );

        let task = write_out(&lib);
        assert_eq!(task["state"], "done", "{task}");

        let pkt = said(&lib, "front34.CR3");
        let subjects = pkt.keywords.unwrap_or_default();
        let paths = pkt.paths.unwrap_or_default();
        for want in [
            "Dealer|Exterior|Front 3/4 Driver",
            "Dealer|Flag|Plate Visible",
        ] {
            assert!(
                subjects.contains(&want.to_string()),
                "dc:subject={subjects:?}"
            );
            assert!(
                paths.contains(&want.to_string()),
                "lr:hierarchicalSubject={paths:?}"
            );
        }

        // Unconfirmed medium-confidence tag must NOT be exported to XMP.
        let med_pkt = said(&lib, "med.CR3");
        let med_subjects = med_pkt.keywords.unwrap_or_default();
        assert!(
            !med_subjects.iter().any(|k| k.starts_with("Dealer|")),
            "medium tag leaked: {med_subjects:?}"
        );
    }

    #[test]
    fn dealer_car_info_plate_keyword_writes_only_on_plate_visible_frames() {
        let (lib, ids) = album("dealer-plate-xmp", &["front.CR3", "dash.CR3"]);
        patch(
            &lib,
            json!({
                "greycard_sync": false,
                "scan_profile": "auto-dealer",
                "use_dealer_tagger": true,
                "dealer_drive_side": "rhd",
                "write_plate_keyword": true
            }),
        );
        lib.run(
            "set_dealer_car_info",
            json!({
                "jobId": lib.job,
                "info": { "plate": "ABC123" }
            }),
        )
        .unwrap();
        let front = json!({
            "tag": "ext_front", "prob": 0.94,
            "flags": {"plate_visible": true, "reflection": false, "people": false},
            "top3": [{"tag": "ext_front", "prob": 0.94}],
            "confirmed": false
        });
        let dash = json!({
            "tag": "int_dash", "prob": 0.96,
            "flags": {"plate_visible": false, "reflection": false, "people": false},
            "top3": [{"tag": "int_dash", "prob": 0.96}],
            "confirmed": false
        });
        lib.sql(
            "UPDATE images SET dealer_tag=? WHERE id=?",
            params![front.to_string(), ids[0]],
        );
        lib.sql(
            "UPDATE images SET dealer_tag=? WHERE id=?",
            params![dash.to_string(), ids[1]],
        );

        let task = write_out(&lib);
        assert_eq!(task["state"], "done", "{task}");

        let front_kw = said(&lib, "front.CR3").keywords.unwrap_or_default();
        assert!(
            front_kw.contains(&"ABC123".to_string()),
            "plate_visible frame should carry plate keyword: {front_kw:?}"
        );
        assert!(front_kw.contains(&"Dealer|Exterior|Front".to_string()));
        assert!(front_kw.contains(&"Dealer|Flag|Plate Visible".to_string()));

        let dash_kw = said(&lib, "dash.CR3").keywords.unwrap_or_default();
        assert!(
            !dash_kw.contains(&"ABC123".to_string()),
            "non-plate frame must NOT carry plate keyword: {dash_kw:?}"
        );
        assert!(dash_kw.contains(&"Dealer|Interior|Dashboard".to_string()));
    }

    #[test]
    fn trouble_with_a_darktable_sidecar_warns_once_per_photo_and_never_fails() {
        let (lib, ids) = album("dt-warn", &["keep.CR3"]);
        patch(&lib, json!({"greycard_sync": false}));
        let dt = conrod_io::darktable::sidecar_for(&lib.root.join("keep.CR3"));
        // What stands where darktable's sidecar would be cannot be written:
        // the write still stands, and says so in its ending words.
        std::fs::create_dir(&dt).unwrap();
        let task = write_out(&lib);
        assert_eq!(task["state"], "done", "{task}");
        let detail = task["detail"].as_str().unwrap_or_default();
        assert_eq!(
            detail,
            "1 of 1 files written. darktable may still show the old stars for 1 photo."
        );
        let stars = said(&lib, "keep.CR3").rating.clone();
        assert!(stars.is_some(), "the stars landed in IMG_1.xmp's name");
        // Restored, the next write carries them over as usual.
        std::fs::remove_dir(&dt).unwrap();
        std::fs::write(
            &dt,
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
             <rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" \
             darktable:xmp_version=\"5\" darktable:history_end=\"1\">\
             <darktable:history><rdf:Seq>\
             <rdf:li darktable:num=\"0\" darktable:operation=\"exposure\" darktable:enabled=\"1\" \
             darktable:modversion=\"7\" darktable:params=\"00\" darktable:multi_name=\"\" \
             darktable:multi_name_hand_edited=\"0\" darktable:multi_priority=\"0\" \
             darktable:blendop_version=\"13\" darktable:blendop_params=\"\"/>\
             </rdf:Seq></darktable:history></rdf:Description></rdf:RDF></x:xmpmeta>",
        )
        .unwrap();
        lib.sql("UPDATE images SET rating=0.3 WHERE id=?", [ids[0]]);
        let task = write_out(&lib);
        assert_eq!(task["state"], "done", "{task}");
        let detail = task["detail"].as_str().unwrap_or_default();
        assert!(!detail.contains("old stars"), "{detail}");
        let dt_text = std::fs::read_to_string(&dt).unwrap();
        let now = said(&lib, "keep.CR3").rating.unwrap_or_default();
        assert!(
            dt_text.contains(&format!("xmp:Rating=\"{now}\"")),
            "{dt_text}"
        );
    }

    #[test]
    fn the_look_ahead_agrees_with_the_write_and_touches_nothing() {
        let (lib, ids) = album("ahead", &["a.CR3", "b.CR3", "c.jpg"]);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [ids[0]]);
        lib.sql("UPDATE images SET rejected=1 WHERE id=?", [ids[1]]);
        let quick = json!({"jobId": lib.job, "compare": false});
        let quick = lib.run("write_preview", quick).unwrap();
        assert_eq!(
            (&quick["changed"], &quick["photos"][0]["change"]),
            (&Value::Null, &Value::Null)
        );
        assert_eq!(quick["photos"][0]["label"], "Blue");
        let ahead = lib.run("write_preview", json!({"jobId": lib.job})).unwrap();
        assert_eq!(
            (&ahead["changed"], &ahead["beside"]),
            (&json!(3), &json!(2))
        );
        let photo = |at: usize| ahead["photos"][at].clone();
        assert_eq!(photo(0)["name"], "a.CR3");
        assert_eq!(photo(0)["verdict"], "keeper");
        assert_eq!(
            (&photo(0)["stars"], &photo(0)["label"]),
            (&json!(4), &json!("Blue"))
        );
        assert_eq!(photo(0)["keywords"], json!(["Pick"]));
        assert_eq!(
            (&photo(1)["verdict"], &photo(1)["stars"]),
            (&json!("rejected"), &Value::Null)
        );
        assert!(!lib.root.join("a.xmp").exists() && !lib.root.join("b.xmp").exists());
        assert_eq!(
            lib.one::<i64>("SELECT count(*) FROM written_files", []),
            0,
            "nothing was written, so there is nothing to remember"
        );
        lib.sql("DELETE FROM images WHERE id=?", [ids[2]]);
        write_out(&lib);
        let after = lib.run("write_preview", json!({"jobId": lib.job})).unwrap();
        assert_eq!(after["changed"], 0, "{after}");
        assert!(lib.run("write_preview", json!({"jobId": 404})).is_err());
    }

    /// The stars somebody gave in another program are theirs, and the sheet
    /// says which photos keep them.
    #[test]
    fn stars_from_elsewhere_stay_and_are_named() {
        let (lib, ids) = album("theirs", &["a.CR3"]);
        let mut theirs = Packet::default();
        theirs.rating = Some("2".into());
        std::fs::write(lib.root.join("a.xmp"), theirs.text()).unwrap();
        let ahead = lib.run("write_preview", json!({"jobId": lib.job})).unwrap();
        assert_eq!(ahead["photos"][0]["keeps"], json!(["rating"]), "{ahead}");
        write_out(&lib);
        let packet = said(&lib, "a.CR3");
        assert_eq!(
            (packet.rating.as_deref(), packet.label.as_deref()),
            (Some("2"), Some("Green"))
        );
        // Their own star in Conrod is the later one, once the scan saw the first.
        lib.sql("UPDATE images SET rating_in_file=2 WHERE id=?", [ids[0]]);
        lib.run("mark", json!({"imageId": ids[0], "stars": 5}))
            .unwrap();
        write_out(&lib);
        assert_eq!(said(&lib, "a.CR3").rating.as_deref(), Some("5"));
    }

    #[test]
    fn one_file_that_cannot_be_written_stops_none_of_the_others() {
        let (lib, _) = album("failure", &["a.CR3", "b.CR3", "c.CR3", "d.CR3"]);
        std::fs::write(lib.root.join("a.xmp"), "broken").unwrap();
        std::fs::remove_file(lib.root.join("c.CR3")).unwrap();
        std::env::set_var("CONROD_EXIFTOOL", "/nonexistent/exiftool");
        let task = write_out(&lib);
        assert_eq!(task["state"], "failed", "{task}");
        assert_eq!(task["detail"], "2 of 4 files written");
        let error = task["error"].as_str().unwrap();
        assert!(
            error.contains("a.CR3: ") && error.ends_with(", and 1 more like it"),
            "{error}"
        );
        assert_eq!(said(&lib, "b.CR3").rating.as_deref(), Some("4"));
        assert_eq!(said(&lib, "d.CR3").rating.as_deref(), Some("4"));
        assert_eq!(
            std::fs::read_to_string(lib.root.join("a.xmp")).unwrap(),
            "broken"
        );
    }

    /// A drive that is gone or read-only ends the write, and it says so.
    #[test]
    fn a_drive_that_takes_nothing_is_given_up() {
        let names: Vec<String> = (0..HOPELESS + 5).map(|at| format!("{at:02}.CR3")).collect();
        let names: Vec<&str> = names.iter().map(String::as_str).collect();
        let (lib, _) = album("hopeless", &names);
        for name in &names {
            std::fs::remove_file(lib.root.join(name)).unwrap();
        }
        let task = write_out(&lib);
        let error = task["error"].as_str().unwrap();
        assert!(
            error.ends_with(", and 24 more like it. The others were not tried"),
            "{error}"
        );
    }

    /// Lightroom's plug-in is told as well, where it is in use.
    #[test]
    fn a_write_hands_lightroom_its_package() {
        let (lib, _) = album("bridge", &["a.CR3"]);
        let waiting = |lib: &Lib| {
            let found = lib.run("lightroom_pending", json!({"dir": "out"})).unwrap();
            found["packages"].as_array().unwrap().len()
        };
        write_out(&lib);
        assert_eq!(waiting(&lib), 0);
        lock(&lib.d().settings).lightroom_bridge = true;
        assert_eq!(write_out(&lib)["state"], "done");
        assert_eq!(waiting(&lib), 1);
    }

    fn results_in(lib: &Lib) -> Vec<(String, Value)> {
        let mut found: Vec<(String, Value)> = std::fs::read_dir(lib.root.join("bridge/out"))
            .map(|entries| {
                entries
                    .flatten()
                    .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
                    .filter_map(|entry| {
                        let value = serde_json::from_slice(&std::fs::read(entry.path()).ok()?);
                        Some((
                            entry.file_name().to_string_lossy().into_owned(),
                            value.ok()?,
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default();
        found.sort_by(|a, b| a.0.cmp(&b.0));
        found
    }

    fn package_keywords(package: &Value, file: &str) -> Vec<String> {
        package["photos"]
            .as_array()
            .unwrap()
            .iter()
            .find(|photo| {
                photo["path"]
                    .as_str()
                    .is_some_and(|path| path.ends_with(file))
            })
            .unwrap()["keywords"]
            .as_array()
            .unwrap()
            .iter()
            .map(|keyword| keyword.as_str().unwrap().to_string())
            .collect()
    }

    /// What the photographer sees in Lightroom is what the files say: the same
    /// words, from the same place, except the bare "Pick".
    #[test]
    fn the_results_carry_the_keywords_the_files_get() {
        let (lib, ids) = album("lr-keywords", &["keep.CR3", "soft.CR3", "plain.CR3"]);
        patch(&lib, json!({"greycard_sync": false}));
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [ids[0]]);
        lib.sql("UPDATE images SET rejected=1 WHERE id=?", [ids[1]]);
        let attributes = r#"{"make":"BMW","model":"M3","colour":"black"}"#;
        for (image, number) in [(ids[0], "12"), (ids[1], "34")] {
            let car = lib.detection(image, "vehicle", 0.9);
            lib.sql(
                "UPDATE detections SET number=?,attributes=? WHERE id=?",
                params![number, attributes, car],
            );
        }
        let task = write_out(&lib);
        assert_eq!(task["state"], "done", "{task}");

        lib.run("lightroom_export", json!({"jobId": lib.job}))
            .unwrap();
        let package = &results_in(&lib)[0].1;
        let sent = package_keywords(package, "keep.CR3");
        let files: Vec<String> = said(&lib, "keep.CR3")
            .keywords
            .unwrap()
            .into_iter()
            .filter(|word| word != "Pick")
            .collect();
        assert!(files.contains(&"BMW".to_string()) && files.contains(&"Car 12".to_string()));
        let mut wanted = vec!["Conrod keeper".to_string()];
        wanted.extend(files);
        let lower = |list: &[String]| -> std::collections::BTreeSet<String> {
            list.iter().map(|word| word.to_lowercase()).collect()
        };
        assert_eq!(lower(&sent), lower(&wanted), "{sent:?}");
        assert_eq!(lower(&sent).len(), sent.len(), "no duplicates: {sent:?}");
        assert!(!sent.contains(&"Pick".to_string()));

        // A rejected photo says nothing of what is in it, in files or here.
        assert_eq!(package_keywords(package, "soft.CR3"), ["Conrod cull"]);
        assert_eq!(
            said(&lib, "soft.CR3").keywords.unwrap_or_default(),
            Vec::<String>::new()
        );
        assert_eq!(package_keywords(package, "plain.CR3"), Vec::<String>::new());
    }

    /// The stars must not wait for a spreadsheet, and the photographer must
    /// not wonder where the drivers went.
    #[test]
    fn an_entry_list_that_cannot_be_read_costs_only_its_own_words_and_is_told() {
        let (lib, ids) = album("lr-keywords-list", &["a.CR3"]);
        let car = lib.detection(ids[0], "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET number='12',attributes=? WHERE id=?",
            params![r#"{"make":"BMW"}"#, car],
        );
        lib.run("lightroom_export", json!({"jobId": lib.job}))
            .unwrap();
        assert!(results_in(&lib)[0].1.get("entry_list_unread").is_none());

        let gone = lib.root.join("entries/gone.csv");
        lib.sql(
            "UPDATE jobs SET settings_json=json_set(settings_json,'$.extra.map_path',?) WHERE id=?",
            params![gone.to_string_lossy(), lib.job],
        );
        let made = lib
            .run("lightroom_export", json!({"jobId": lib.job}))
            .unwrap();
        let bytes = std::fs::read(made["path"].as_str().unwrap()).unwrap();
        let package: Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(package["entry_list_unread"], true);
        assert!(package_keywords(&package, "a.CR3").contains(&"BMW".to_string()));
    }

    /// Review said the first driver of a number listed twice, and the file got
    /// the last one's name.
    #[test]
    fn a_number_listed_for_two_drivers_writes_neither_until_the_group_is_set() {
        let (lib, ids) = album("two-drivers", &["a.CR3"]);
        crate::catalog::entries(
            lib.d(),
            "number,driver,make,group\n78,Garnet Gray,Mazda,Group A\n78,Mark Moss,Mazda,Group B\n",
        )
        .unwrap();
        // An album keeps the list it was made with; this one is older.
        let list = lock(&lib.d().settings).extra["map_path"].clone();
        lib.sql(
            "UPDATE jobs SET settings_json=json_set(settings_json,'$.extra.map_path',?) WHERE id=?",
            params![list.as_str(), lib.job],
        );
        patch(&lib, json!({"keyword_prefix": ""}));
        let car = lib.detection(ids[0], "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET number='78',attributes='{\"race_number\":\"78\"}' WHERE id=?",
            [car],
        );
        let words = |lib: &Lib| {
            let settings = crate::operations::settings(lib.d(), lib.job).unwrap();
            let photos = photos(lib.d(), lib.job, &settings).unwrap();
            Words::for_job(lib.d(), lib.job, &settings)
                .unwrap()
                .subject_keywords(&photos[0])
        };
        let shown = |lib: &Lib| {
            let review = lib.d().review_data(lib.job).unwrap();
            crate::edits::attributes_of(review.detections[0].attributes.as_deref())
        };
        let unset = words(&lib);
        assert!(unset.contains(&"#78".into()), "{unset:?}");
        assert!(unset.contains(&"Mazda".into()), "{unset:?}");
        assert!(
            !unset.iter().any(|w| w == "Garnet Gray" || w == "Mark Moss"),
            "{unset:?}"
        );
        assert_eq!(shown(&lib)["entry"], "ambiguous");

        patch(&lib, json!({"entry_group": "Group A"}));
        let set = words(&lib);
        assert!(set.contains(&"Garnet Gray".into()), "{set:?}");
        assert!(!set.contains(&"Mark Moss".into()), "{set:?}");
        // Review and the file name the same driver.
        assert_eq!(shown(&lib)["driver"], "Garnet Gray");
        assert_eq!(shown(&lib)["entry"], "confirmed");
    }

    #[test]
    fn a_keyword_that_the_burst_or_keeper_words_already_say_is_sent_once() {
        let (lib, ids) = album("lr-keywords-once", &["a.CR3"]);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [ids[0]]);
        patch(&lib, json!({"keyword_prefix": ""}));
        let car = lib.detection(ids[0], "vehicle", 0.9);
        lib.sql(
            "UPDATE detections SET attributes=? WHERE id=?",
            params![r#"{"make":"CONROD KEEPER"}"#, car],
        );
        lib.run("lightroom_export", json!({"jobId": lib.job}))
            .unwrap();
        let sent = package_keywords(&results_in(&lib)[0].1, "a.CR3");
        assert_eq!(sent.len(), 1, "{sent:?}");
        assert_eq!(sent[0], "Conrod keeper");
    }

    #[test]
    fn a_big_album_is_exported_with_its_keywords_in_one_pass() {
        let lib = Lib::new("lr-keywords-big");
        let car_attributes = r#"{"make":"BMW","model":"M3"}"#;
        for index in 0..600 {
            let image = lib.frame(&format!("{index:04}.CR3"), None);
            lib.sql("UPDATE images SET rating=0.9 WHERE id=?", [image]);
            let car = lib.detection(image, "vehicle", 0.9);
            lib.sql(
                "UPDATE detections SET number=?,attributes=? WHERE id=?",
                params![format!("{}", index % 50), car_attributes, car],
            );
        }
        let started = std::time::Instant::now();
        lib.run("lightroom_export", json!({"jobId": lib.job}))
            .unwrap();
        assert!(started.elapsed().as_secs() < 20, "{:?}", started.elapsed());
        let package = &results_in(&lib)[0].1;
        assert_eq!(package["photos"].as_array().unwrap().len(), 600);
        assert!(package_keywords(package, "0007.CR3").contains(&"BMW".to_string()));
    }

    /// An album that came from Lightroom got its results when its scan ended;
    /// the write that follows must not make a second package, a second later.
    #[test]
    fn a_scan_end_writes_one_package_not_two() {
        let (lib, _) = album("lr-one-package", &["a.CR3"]);
        lock(&lib.d().settings).lightroom_bridge = true;
        crate::lightroom_requests::set_origin(lib.d(), lib.job, "Pictures");
        crate::lightroom_requests::scan_finished(lib.d(), lib.job, "done");
        let first = results_in(&lib);
        assert_eq!(first.len(), 1);
        let order = Order {
            automatic: true,
            ..Order::default()
        };
        write(lib.d(), lib.job, order).unwrap();
        lib.wait_idle();
        assert_eq!(lib.task(AUTOMATIC)["state"], "done");
        let after = results_in(&lib);
        assert_eq!(
            after.iter().map(|found| &found.0).collect::<Vec<_>>(),
            first.iter().map(|found| &found.0).collect::<Vec<_>>(),
            "the package of the scan's end is the only one, and untouched"
        );

        // An album that did not come from Lightroom gets its package from the write.
        let (other, _) = album("lr-one-package-plain", &["a.CR3"]);
        lock(&other.d().settings).lightroom_bridge = true;
        write(other.d(), other.job, order).unwrap();
        other.wait_idle();
        assert_eq!(results_in(&other).len(), 1);
    }

    /// Review stays open while an album is written: a mark made meanwhile is the
    /// photographer's last word and lands in the file as well.
    #[test]
    fn a_mark_made_during_the_write_is_seen() {
        let (lib, ids) = album("race", &["a.CR3", "b.CR3", "c.CR3"]);
        lib.sql(
            "UPDATE images SET burst_key=7 WHERE id IN (?,?)",
            [ids[1], ids[2]],
        );
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [ids[1]]);
        let settings = crate::operations::settings(lib.d(), lib.job).unwrap();
        let judged = photos(lib.d(), lib.job, &settings).unwrap();
        let all = |judged: &[Photo]| -> Vec<bool> {
            judged
                .iter()
                .map(|photo| stands(lib.d(), photo).unwrap())
                .collect()
        };
        assert_eq!(all(&judged), [true, true, true]);
        lib.run("mark", json!({"imageId": ids[0], "stars": 4}))
            .unwrap();
        lib.run("mark", json!({"imageId": ids[2], "picked": true}))
            .unwrap();
        assert_eq!(
            all(&judged),
            [false, false, false],
            "its burst has another pick now"
        );
        let judged = photos(lib.d(), lib.job, &settings).unwrap();
        assert_eq!(judged[1].verdict, Verdict::Undecided);
        assert_eq!(judged[2].verdict, Verdict::Keeper);
    }

    /// Greycard has a flag of its own for a pick, which XMP has not. The one
    /// sidecar a RAW file and its JPEG share is no place for it.
    #[test]
    fn picks_reach_greycard_unless_two_files_share_the_sidecar() {
        let (lib, ids) = album("flag", &["a.CR3", "b.CR3", "b.jpg"]);
        lib.sql(
            "UPDATE images SET burst_pick=1 WHERE id IN (?,?)",
            [ids[0], ids[1]],
        );
        let mut settings = crate::operations::settings(lib.d(), lib.job).unwrap();
        settings.greycard_sync = true;
        let plans = plans(lib.d(), lib.job, &settings, false).unwrap();
        let flag = |at: usize| (plans[at].rules.flag, plans[at].wanted.flag.as_deref());
        assert_eq!(flag(0), (Rule::Fill, Some("pick")));
        assert_eq!(flag(1).0, Rule::Off);
        assert_eq!(flag(2), (Rule::Off, None));
    }
}
