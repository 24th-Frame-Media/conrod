//! Conrod's job store.
//!
//! A shoot is a *job*: a folder full of frames, each with zero or more
//! detected vehicles, each of which may have a number. The database is what
//! the review UI reads and writes, and what the XMP writer consumes at the
//! end, so a run can be interrupted and resumed without redoing work.
//!
//! Existing users have a `conrod.db` created by the retired Python app; this
//! crate opens those files too, applying the same column-adding migrations
//! so an old database is upgraded in place rather than left behind.

use conrod_core::bursts::Frame;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, Result, Row};
use serde_json::Value;
use std::collections::{hash_map::Entry, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS jobs (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    root          TEXT NOT NULL,
    label         TEXT,
    created_at    REAL NOT NULL,
    status        TEXT NOT NULL DEFAULT 'scanning',
    settings_json TEXT
);

CREATE TABLE IF NOT EXISTS images (
    id           INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id       INTEGER NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    path         TEXT NOT NULL,
    preview_path TEXT,
    width        INTEGER,
    height       INTEGER,
    status       TEXT NOT NULL DEFAULT 'pending',
    error        TEXT,
    written_at   REAL,
    stars        INTEGER,
    rejected     INTEGER NOT NULL DEFAULT 0,
    thumb_path   TEXT,
    UNIQUE (job_id, path)
);

CREATE TABLE IF NOT EXISTS detections (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    image_id      INTEGER NOT NULL REFERENCES images(id) ON DELETE CASCADE,
    x1 REAL, y1 REAL, x2 REAL, y2 REAL,
    cls           TEXT,
    conf          REAL,
    crop_path     TEXT,
    number        TEXT,
    number_source TEXT,          -- 'ocr' | 'roundel' | 'vlm' | 'manual' | pairs
    number_conf   REAL,
    plate         TEXT,
    plate_state   TEXT,
    plate_conf    REAL,
    -- The full VehicleAnalysis as JSON: make, model, colour, team, sponsors,
    -- text. Kept as one blob because the fields are read and written together
    -- and the shape is still moving.
    attributes    TEXT,
    reviewed      INTEGER NOT NULL DEFAULT 0,
    rejected      INTEGER NOT NULL DEFAULT 0,
    features      TEXT,
    heuristic     REAL,
    region_type   TEXT DEFAULT 'vehicle'
);

-- Cars this photographer has already met, keyed by plate. Not scoped to a
-- job: the point is that the same cars turn up at the same meets, so what
-- one album worked out is what the next one starts from.
CREATE TABLE IF NOT EXISTS known_vehicles (
    plate       TEXT PRIMARY KEY,
    make        TEXT,
    model       TEXT,
    colour      TEXT,
    body_type   TEXT,
    team        TEXT,
    sponsors    TEXT,          -- comma separated, as a CSV column would be
    race_number TEXT,
    driver      TEXT,
    country     TEXT,
    embedding   TEXT,          -- visual fingerprint for cross-album suggestions
    -- Other spellings of this plate seen on the same car, comma separated.
    -- Not guesses: grouping joins 43111J to 73111J only on visual evidence
    -- inside one burst, so these are readings of a plate this car was
    -- actually wearing. That makes a lookup on a misread safe here in a way
    -- that fuzzy-matching an arbitrary plate never is.
    aliases     TEXT,
    updated_at  REAL
);

-- Confirmed people are deliberately separate from vehicle metadata. A face
-- match is only ever surfaced as a suggestion; the reviewer supplies the name.
CREATE TABLE IF NOT EXISTS known_people (
    name        TEXT PRIMARY KEY,
    country     TEXT,
    embedding   TEXT NOT NULL,
    updated_at  REAL
);

-- Sharpness rated by hand on the Train screen. Keyed by the frame and the box
-- rather than by detection id: an album scanned again gets new detection ids
-- and the rating is about the photograph, not about the row. The features are
-- kept here, taken when the rating was given, so training does not depend on
-- a crop still being in the cache -- see sharp_model.
CREATE TABLE IF NOT EXISTS sharpness_labels (
    path            TEXT NOT NULL,
    x1 REAL NOT NULL, y1 REAL NOT NULL, x2 REAL NOT NULL, y2 REAL NOT NULL,
    stars           INTEGER NOT NULL,   -- 1..5 of the subject, 0 = cannot tell
    pan             INTEGER NOT NULL DEFAULT 0,
    heur_pan        INTEGER,            -- what the measure said, for scoring it
    features        TEXT,
    feature_version INTEGER,
    created_at      REAL NOT NULL,
    PRIMARY KEY (path, x1, y1, x2, y2)
);

-- What Conrod last wrote into a photo's file, as conrod_io::writer::Written in
-- JSON: the next write replaces that and leaves alone what anybody else put
-- there. Keyed by the path, since it is about the file: two albums may hold the
-- same photo, and it outlives an album that is reset or removed.
CREATE TABLE IF NOT EXISTS written_files (
    path TEXT PRIMARY KEY,
    said TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_images_job    ON images(job_id, status);
CREATE INDEX IF NOT EXISTS idx_images_path   ON images(path);
CREATE INDEX IF NOT EXISTS idx_det_image     ON detections(image_id);
CREATE INDEX IF NOT EXISTS idx_det_number    ON detections(number);
";

/// Columns added after the first release. SQLite has no "ADD COLUMN IF NOT
/// EXISTS", so they are applied against the existing table and skipped when
/// already present -- simpler and safer than a version table for a local tool.
const MIGRATIONS: &[(&str, &str, &str)] = &[
    ("detections", "plate", "TEXT"),
    ("detections", "plate_state", "TEXT"),
    ("detections", "plate_conf", "REAL"),
    ("detections", "attributes", "TEXT"),
    // When Identify last read this subject. NULL means nobody has read it yet,
    // which is what the album's "Needs identify" state turns on. Kept apart
    // from `reviewed`, which records the photographer accepting the reading.
    ("detections", "read_at", "REAL"),
    ("detections", "signature", "TEXT"),
    ("detections", "group_key", "INTEGER"),
    ("detections", "group_size", "INTEGER"),
    ("detections", "group_agreement", "REAL"),
    ("detections", "colour_hex", "TEXT"),
    ("detections", "group_colour_hex", "TEXT"),
    // Which body shot it and which burst it belongs to -- see conrod-core::bursts.
    ("images", "camera", "TEXT"),
    ("images", "burst_key", "INTEGER"),
    // The time burst a frame belongs to: frames shot within the album's burst
    // gap of each other, per camera. `burst_key` holds the moment inside it.
    ("images", "time_burst", "INTEGER"),
    ("images", "taken_at", "REAL"),
    // Measured on the crop, not the frame, so a panning shot is not marked
    // down for the blur that makes it good.
    ("detections", "sharpness", "REAL"),
    ("detections", "sharpness_verdict", "TEXT"),
    // Why a detection was cut before it was ever identified.
    ("detections", "cull_reason", "TEXT"),
    // How many frame edges the subject runs off, and the rating combining
    // that with focus. Kept apart from sharpness, a pure focus measure.
    ("detections", "clipped", "INTEGER"),
    ("detections", "rating", "REAL"),
    ("detections", "rating_verdict", "TEXT"),
    // A star given by hand, which outranks the measured one everywhere. Its
    // own column so re-culling an album cannot quietly erase it.
    ("detections", "stars", "INTEGER"),
    // A vehicle in the photograph that is not what the photograph is of.
    ("detections", "bystander", "INTEGER"),
    // Who set `bystander`: 1 the camera's focus area (the subject is elsewhere,
    // so a re-measure may take the mark back), 0 a person (never overridden),
    // NULL untouched.
    ("detections", "af_bystander", "INTEGER"),
    // Where the sharpness is, not how much: a held pan has a sharp subject
    // against a smeared background.
    ("detections", "panning", "INTEGER"),
    ("detections", "background", "REAL"),
    ("detections", "sharp_end", "TEXT"),
    // A close-call cull that a person should still see.
    ("detections", "uncertain", "INTEGER"),
    // What the file already said before Conrod looked at it.
    ("images", "rating_in_file", "INTEGER"),
    ("images", "label_in_file", "TEXT"),
    // What the crop looks like to the similarity model, for re-grouping a
    // whole shoot without opening a crop again.
    ("detections", "embedding", "TEXT"),
    // The star this photographer would probably give, learned from the ones
    // already given. Stored because the review grid sorts on it in SQL.
    ("detections", "predicted_stars", "INTEGER"),
    // 1 on the one frame of a pass worth keeping. Stored for the same reason.
    ("detections", "burst_pick", "INTEGER"),
    // The same flag at frame level, for a frame with no subject to mark.
    ("images", "burst_pick", "INTEGER"),
    // The learned taste score, 0..1: a sort signal inside a burst, never a
    // keeper. Written by `taste_rank` from the cached preview.
    ("images", "taste", "REAL"),
    // Other readings of the same car's plate. See known_vehicles.
    ("known_vehicles", "aliases", "TEXT"),
    ("known_vehicles", "driver", "TEXT"),
    ("known_vehicles", "country", "TEXT"),
    ("known_vehicles", "embedding", "TEXT"),
    ("images", "sharpness", "REAL"),
    // The whole frame's score of a subject-less frame, before the in-focus
    // area rescues it: what the frame reads as when the detector missed the
    // subject. See `bare_frame`.
    ("images", "sharpness_whole", "REAL"),
    // The camera's autofocus area, as fractions of the upright frame (see
    // conrod_io::af). A real subject box on a frame the detector missed.
    ("images", "af_x1", "REAL"),
    ("images", "af_y1", "REAL"),
    ("images", "af_x2", "REAL"),
    ("images", "af_y2", "REAL"),
    ("images", "af_mode", "INTEGER"),
    // The edge-blur rating measured inside that box: what a missed frame is
    // rated on before either whole-frame rule can speak.
    ("images", "af_sharpness", "REAL"),
    // How much of a panning frame is sharp, 0..1: the frame rating's cap.
    ("images", "pan_share", "REAL"),
    ("images", "rating", "REAL"),
    ("images", "rating_verdict", "TEXT"),
    ("images", "stars", "INTEGER"),
    ("images", "rejected", "INTEGER NOT NULL DEFAULT 0"),
    // Manually flagged as a keeper, mutually exclusive with rejected.
    ("images", "picked", "INTEGER NOT NULL DEFAULT 0"),
    ("images", "thumb_path", "TEXT"),
    // Perceptual hash of the thumbnail, and the near-duplicate stack it landed in
    // (the stack's smallest image id). See bursts::near_dupes.
    ("images", "phash", "INTEGER"),
    ("images", "dupe_key", "INTEGER"),
    // Another frame this one is a byte-identical copy of; the copy is hidden
    // from bursts, picks, counts and XMP writes (see `copies.rs`).
    ("images", "copy_of", "INTEGER"),
    // What the frame looks like, as hex (see `conrod_vision::look`): two colour
    // histograms read from the thumbnail, which the moment splitter compares.
    ("images", "look", "TEXT"),
    ("detections", "features", "TEXT"),
    ("detections", "heuristic", "REAL"),
    ("detections", "region_type", "TEXT DEFAULT 'vehicle'"),
    // NIMA technical quality, 0..1. NULL when the model is off or absent.
    ("detections", "quality", "REAL"),
    // Keep-together sets found in the EXIF (brackets, focus stacks, intervals).
    ("images", "set_id", "INTEGER"),
    ("images", "set_kind", "TEXT"),
    // What a judge saw in the frame: the shoot's moment tags with probabilities (JSON).
    ("images", "moments", "TEXT"),
    // Experimental Dealership Shot Tagger prediction/confirmation (JSON).
    ("images", "dealer_tag", "TEXT"),
    // The exposure settings themselves, so a regroup can find sets again
    // without opening a file.
    ("images", "exposure_time", "REAL"),
    ("images", "exposure_bias", "REAL"),
    ("images", "f_number", "REAL"),
    ("images", "focal_length", "REAL"),
    ("images", "focus_distance", "REAL"),
    // What the photograph was taken with: the lens as the file names it, the
    // ISO, and the file's size on disk. Filled at scan time, and backfilled by
    // `shoot_stats` for an album scanned before these columns existed.
    ("images", "lens", "TEXT"),
    ("images", "iso", "INTEGER"),
    ("images", "file_size", "INTEGER"),
    // Measured exposure: a flag, and the only exposure cull (`dark_frame`).
    ("images", "exposure_verdict", "TEXT"),
    ("images", "highlight_clip", "REAL"),
    ("images", "shadow_clip", "REAL"),
    ("images", "dark_frame", "INTEGER"),
    // What the frame holds in absolute terms, measured once from the pixels and
    // judged at rating time (`flaw`): the strong edge pixels anywhere in it, and
    // the shares of clipped white and clipped black over the subject (or the
    // whole frame). NULL until a scan or re-score has read the frame.
    ("images", "detail_edges", "INTEGER"),
    ("images", "white_clip", "REAL"),
    ("images", "black_clip", "REAL"),
    // A foreground edge (fence, armco, pole, marshal) crossed over the judged
    // subject: stored so a re-rate and a re-score agree, and shown as
    // `images.flaw = 'obstructed'`.
    ("images", "obstructed", "INTEGER"),
    // Other photos of the album show the same view with a vehicle in it, and
    // this one has none (`empty_view`). NULL until the album was looked at
    // since the photo was measured.
    ("images", "empty_view", "INTEGER"),
    // The frame's own cull reason: `blurred` (nothing in it is in focus),
    // `overexposed` or `underexposed`. NULL for a frame with no such fault.
    ("images", "flaw", "TEXT"),
    // Level: property, interiors, landscape. Flag only.
    ("images", "tilt_deg", "REAL"),
    ("images", "converge_deg", "REAL"),
    ("images", "level_verdict", "TEXT"),
    // Continuous expression for the people presets; NULL without the models.
    ("images", "eye_open_min", "REAL"),
    ("images", "smile_max", "REAL"),
    // Framing, measured from the chosen subject box.
    ("detections", "cut_sides", "INTEGER"),
    ("detections", "subject_frac", "REAL"),
    ("detections", "lead_room", "REAL"),
    ("detections", "framing_score", "REAL"),
    // Rodeo/equestrian only: how much the animal is rearing under its rider.
    ("images", "buck_score", "REAL"),
    // Composition, read off the thumbnail with the frame's main subject box
    // (see conrod_vision::composition): where the subject sits, how the frame
    // balances, how busy the background is, and whether a leading line runs
    // into it. `comp_at` stamps the last measurement attempt, Unix seconds:
    // the value columns stay NULL when the thumbnail was missing or unreadable,
    // so a skipped frame is attempted once, not on every pass, until its
    // detections or thumbnail change (see the `comp_invalidate` triggers in
    // `migrate`). A re-run rewrites all of them.
    ("images", "comp_placement", "REAL"),
    ("images", "comp_mode", "TEXT"),
    ("images", "comp_balance_x", "REAL"),
    ("images", "comp_balance_y", "REAL"),
    ("images", "comp_symmetry", "REAL"),
    ("images", "comp_clutter", "REAL"),
    ("images", "comp_lines", "INTEGER"),
    ("images", "comp_subject_share", "REAL"),
    ("images", "comp_at", "REAL"),
    // What Lightroom Classic said about the frame -- the Conrod Bridge
    // plugin's `to-conrod` package, or a read-only `.lrcat`. A second opinion
    // and a training label, never a command: conrod's own stars/picked/
    // rejected are left alone. `catalog_at` is when the entry was applied, so
    // an album can say how many of its frames have a catalog entry at all.
    ("images", "catalog_rating", "INTEGER"),
    ("images", "catalog_pick", "INTEGER"),
    ("images", "catalog_label", "TEXT"),
    ("images", "catalog_at", "REAL"),
    // The seeded work unit (frames within MERGE_GAP of each other, per camera),
    // and whether its last stage has finished. Legacy albums have no unit and
    // every frame visible, so nothing changes until they are scanned again.
    ("images", "unit_id", "INTEGER"),
    ("images", "visible", "INTEGER NOT NULL DEFAULT 1"),
    // The shoot type the Decision stage suggested for an `auto` album, and how
    // sure it was. A suggestion only: `scan_profile` stays `auto` until the
    // photographer accepts it.
    ("jobs", "shoot_type_suggested", "TEXT"),
    ("jobs", "shoot_type_confidence", "REAL"),
    // The type accepted for this album's not-yet-run vision stage. NULL while
    // the suggestion is still only shown.
    ("jobs", "shoot_type_accepted", "TEXT"),
];

fn now_unix() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs_f64()
}

// --- paths -------------------------------------------------------------------

/// Where the database (and everything else churny) lives. Deliberately NOT
/// %LOCALAPPDATA%: a sandboxed or Store-packaged host redirects that into a
/// per-app container the venv and models are not in. `CONROD_HOME` overrides
/// it; otherwise it's `%USERPROFILE%\.conrod` (`.conrod-dev` in dev mode).
/// One resolution for the whole workspace: [`conrod_core::settings::data_root`].
pub fn data_root() -> PathBuf {
    conrod_core::settings::data_root()
}

/// Path to the job database, `conrod.db` under [`data_root`].
pub fn db_path() -> PathBuf {
    data_root().join("conrod.db")
}

// --- connecting --------------------------------------------------------------

/// Which database files this process has already prepared (schema +
/// migrations + WAL pragmas), keyed by the resolved path. Those are writes,
/// so doing them on every connection would queue every request behind the
/// analysis workers' write lock.
fn prepared() -> &'static Mutex<HashSet<String>> {
    static PREPARED: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    PREPARED.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Open a connection, creating the schema and running migrations at most once
/// per process per path.
pub fn connect(path: Option<&Path>) -> Result<Connection> {
    let target = path.map(PathBuf::from).unwrap_or_else(db_path);
    let conn = Connection::open(&target)?;
    // Autocommit (rusqlite's default -- no BEGIN is ever issued here) is the
    // point: it avoids holding the single write lock for the whole of a
    // multi-second analysis batch. Every statement below is its own
    // transaction, which is what WAL is for.
    conn.execute_batch("PRAGMA foreign_keys=ON; PRAGMA busy_timeout=30000;")?;
    // Per connection, none of it touches the file: a 64 MiB page cache (default
    // 2 MiB; allocated as it fills), sort and index scratch in memory, and
    // reads served from a 256 MiB memory map (address space, not RAM).
    conn.execute_batch(
        "PRAGMA cache_size=-65536; PRAGMA temp_store=MEMORY; PRAGMA mmap_size=268435456;",
    )?;
    register_needs_review(&conn)?;

    let init = || -> Result<()> {
        // WAL lets the UI read while a scan writes; NORMAL is the matching
        // durability setting -- a crash can lose the last commits, which for
        // a re-runnable scan is a fair trade for not fsyncing every frame.
        conn.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;")?;
        conn.execute_batch(SCHEMA)?;
        migrate(&conn)?;
        Ok(())
    };
    let key = target.to_string_lossy();
    if key.is_empty() || key == ":memory:" {
        init()?;
    } else {
        let mut done = prepared().lock().unwrap_or_else(|e| e.into_inner());
        if !done.contains(key.as_ref()) {
            init()?;
            done.insert(key.into_owned());
        }
    }
    Ok(conn)
}

fn migrate(conn: &Connection) -> Result<()> {
    let mut columns: HashMap<&str, HashSet<String>> = HashMap::new();
    for &(table, column, kind) in MIGRATIONS {
        let existing = match columns.entry(table) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => {
                let mut cols = HashSet::new();
                let mut stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
                let mut rows = stmt.query([])?;
                while let Some(row) = rows.next()? {
                    cols.insert(row.get::<_, String>(1)?);
                }
                entry.insert(cols)
            }
        };
        if existing.insert(column.to_string()) {
            conn.execute_batch(&format!("ALTER TABLE {table} ADD COLUMN {column} {kind}"))?;
        }
    }
    // Existing albums need the hand-pick index too: the first identify-scope
    // or library-stats query would otherwise scan the album once per frame.
    conn.execute_batch(
        "CREATE INDEX IF NOT EXISTS idx_images_path ON images(path);
         CREATE INDEX IF NOT EXISTS idx_images_job_burst ON images(job_id, burst_key);
         CREATE INDEX IF NOT EXISTS idx_images_hand_pick ON images(job_id, burst_key)
             WHERE COALESCE(picked,0)=1;
         CREATE INDEX IF NOT EXISTS idx_images_job_visible ON images(job_id, visible);
         CREATE INDEX IF NOT EXISTS idx_det_group ON detections(group_key)
             WHERE group_key IS NOT NULL;",
    )?;
    // A composition measurement is about the frame's main subject box, so any
    // change to a frame's detections -- a replaced set (rescan, re-detect), a
    // moved box, a bystander mark that changes which subject is main -- takes
    // the measurement back to NULL and the next measurement pass redoes it.
    // Readers and identifiers write other detection columns (numbers, plates,
    // attributes, picks) and leave a still-valid measurement alone. Created
    // here, after the columns above exist, so an older library gains them on
    // its first open by this build.
    conn.execute_batch(
        "CREATE TRIGGER IF NOT EXISTS comp_invalidate_insert
             AFTER INSERT ON detections BEGIN
                 UPDATE images SET comp_placement=NULL,comp_mode=NULL,comp_balance_x=NULL,
                     comp_balance_y=NULL,comp_symmetry=NULL,comp_clutter=NULL,comp_lines=NULL,
                     comp_subject_share=NULL,comp_at=NULL WHERE id=NEW.image_id;
             END;
         CREATE TRIGGER IF NOT EXISTS comp_invalidate_delete
             AFTER DELETE ON detections BEGIN
                 UPDATE images SET comp_placement=NULL,comp_mode=NULL,comp_balance_x=NULL,
                     comp_balance_y=NULL,comp_symmetry=NULL,comp_clutter=NULL,comp_lines=NULL,
                     comp_subject_share=NULL,comp_at=NULL WHERE id=OLD.image_id;
             END;
         CREATE TRIGGER IF NOT EXISTS comp_invalidate_update
             AFTER UPDATE OF x1,y1,x2,y2,bystander,af_bystander,region_type,image_id
             ON detections
             WHEN NEW.x1 IS NOT OLD.x1 OR NEW.y1 IS NOT OLD.y1
               OR NEW.x2 IS NOT OLD.x2 OR NEW.y2 IS NOT OLD.y2
               OR NEW.bystander IS NOT OLD.bystander
               OR NEW.af_bystander IS NOT OLD.af_bystander
               OR NEW.region_type IS NOT OLD.region_type
               OR NEW.image_id IS NOT OLD.image_id
             BEGIN
                 UPDATE images SET comp_placement=NULL,comp_mode=NULL,comp_balance_x=NULL,
                     comp_balance_y=NULL,comp_symmetry=NULL,comp_clutter=NULL,comp_lines=NULL,
                     comp_subject_share=NULL,comp_at=NULL WHERE id=OLD.image_id;
                 UPDATE images SET comp_placement=NULL,comp_mode=NULL,comp_balance_x=NULL,
                     comp_balance_y=NULL,comp_symmetry=NULL,comp_clutter=NULL,comp_lines=NULL,
                     comp_subject_share=NULL,comp_at=NULL WHERE id=NEW.image_id;
             END;",
    )?;
    backfill_read_at(conn)?;
    clear_leftover_frame_rejects(conn)?;
    repair_number_passes(conn)?;
    Ok(())
}

/// The stamp `clear_leftover_frame_rejects` writes into `library_migrations`
/// once it has run, so it never runs twice on one library.
pub const LEFTOVER_REJECTS_MIGRATION: &str = "frame_rejects_leave_subjects_v1";

/// One-time repair for libraries written before frame marks stopped touching
/// subjects (8193318c): up to beta 2, rejecting a frame wrote rejected=1 on
/// every subject and taking it back cleared them, so a frame rejected then
/// and taken back now kept its subjects rejected. For every frame still
/// rejected whose subjects are ALL rejected, clear the subjects' rejected
/// and leave each cull reason standing, so an auto-cull stays set aside on
/// its own reason and only the frame's mark is lost. Frames with a mix of
/// subjects, frames not rejected, and frames with no subjects are untouched.
///
/// The update and the stamp land in one transaction: a crash between them
/// rolls both back and the next open runs it again, and once stamped it
/// never runs again. A library made by this version is stamped at creation,
/// before any mark exists, so it is never touched either. While such a
/// frame stays rejected nothing visible changes: the frame itself still
/// sets its subjects aside everywhere they are read.
fn clear_leftover_frame_rejects(conn: &Connection) -> Result<usize> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS library_migrations (
             name TEXT PRIMARY KEY,
             applied_at REAL NOT NULL
         );",
    )?;
    let stamped: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM library_migrations WHERE name=?1)",
        [LEFTOVER_REJECTS_MIGRATION],
        |row| row.get(0),
    )?;
    if stamped {
        return Ok(0);
    }
    in_transaction(conn, |conn| {
        let cleared = conn.execute(
            "UPDATE detections SET rejected=0
              WHERE COALESCE(rejected,0)=1
                AND image_id IN (
                    SELECT i.id FROM images i
                     WHERE COALESCE(i.rejected,0)=1
                       AND EXISTS (SELECT 1 FROM detections d WHERE d.image_id=i.id)
                       AND NOT EXISTS (SELECT 1 FROM detections d2
                                        WHERE d2.image_id=i.id
                                          AND COALESCE(d2.rejected,0)=0)
                )",
            [],
        )?;
        conn.execute(
            "INSERT INTO library_migrations(name,applied_at) VALUES(?,?)",
            (LEFTOVER_REJECTS_MIGRATION, now_unix()),
        )?;
        Ok(cleared)
    })
}

/// Beta 2 stamped unfinished number passes when opening a library. Vision
/// replaces the OCR JSON and saves a crop, even on an entry-list hit. OCR
/// can also run last, so keep rows with a crop or a name. Skip and vision
/// off wrote indistinguishable stamps: don't reopen a whole finished album
/// of number-only readings. Look for evidence once per job, not per car.
fn repair_number_passes(conn: &Connection) -> Result<()> {
    const NAME: &str = "beta2_ocr_read_v1";
    in_transaction(conn, |conn| {
        if conn.execute(
            "INSERT INTO library_migrations(name,applied_at) VALUES(?,?) ON CONFLICT(name) DO NOTHING",
            (NAME, now_unix()),
        )? == 0 {
            return Ok(());
        }
        conn.execute(
            "WITH eligible_jobs AS MATERIALIZED (
                 SELECT j.id FROM jobs j
                  WHERE CASE WHEN json_valid(j.settings_json) THEN
                      COALESCE(json_extract(j.settings_json,'$.use_vlm'),1)<>0
                      AND NOT EXISTS (SELECT 1 FROM json_each(j.settings_json,'$.native_stage_skip')
                                       WHERE value='identify:vision')
                  ELSE 1 END
                  AND (j.status NOT IN ('done','done_errors') OR EXISTS (
                      SELECT 1 FROM images f JOIN detections d ON d.image_id=f.id
                       WHERE f.job_id=j.id AND d.read_at IS NOT NULL
                         AND COALESCE(d.region_type,'vehicle')='vehicle'
                         AND COALESCE(d.reviewed,0)=0 AND d.attributes IS NOT NULL
                         AND instr(d.attributes,'\"ocr_read\":true')=0
                  ))
             )
             UPDATE detections SET read_at=NULL
             WHERE read_at IS NOT NULL AND COALESCE(reviewed,0)=0
               AND COALESCE(region_type,'vehicle')='vehicle'
               AND COALESCE(number_source,'')<>'manual' AND COALESCE(crop_path,'')=''
               AND instr(attributes,'\"ocr_read\":true')>0
               AND CASE WHEN json_valid(attributes) THEN
                   json_type(attributes,'$.ocr_read')='true'
                   AND json_extract(attributes,'$.hand') IS NULL
                   AND COALESCE(json_extract(attributes,'$.number_source'),'')<>'manual'
                   AND json_extract(attributes,'$.make') IS NULL
                   AND json_extract(attributes,'$.model') IS NULL
                   AND json_extract(attributes,'$.model_evidence') IS NULL
                   AND json_extract(attributes,'$.team') IS NULL
                   AND COALESCE(json_array_length(attributes,'$.sponsors'),0)=0
                   AND json_extract(attributes,'$.fast_path') IS NULL
               END
               AND image_id IN (SELECT id FROM images WHERE job_id IN eligible_jobs)",
            [],
        )?;
        Ok(())
    })
}

/// Albums identified before `read_at` existed already carry the reading in
/// `attributes`; stamp it so they do not ask to identify again.
///
/// A one-time migration for rows the engine wrote before the column existed:
/// `read_at IS NULL` on a row with attributes is that signature, and every
/// hand edit stamps `read_at` itself now (`update_detection_review` here, the
/// engine's `edit_detection`), so a manual annotation can no longer be caught
/// by it. A car whose number is read but which is still to be named looks the
/// same except for `"ocr_read":true`, a mark younger than the column, so those
/// are left for the next identify run. It is idempotent -- the condition empties after the first pass -- and
/// `migrate` runs once per album per process.
fn backfill_read_at(conn: &Connection) -> Result<usize> {
    let stamped = conn.execute(
        "UPDATE detections SET read_at=unixepoch('now')
             WHERE read_at IS NULL AND attributes IS NOT NULL
               AND INSTR(attributes,'\"ocr_read\":true')=0
               AND COALESCE(region_type,'vehicle')='vehicle'",
        [],
    )?;
    Ok(stamped)
}

/// Open a connection, run `f`, and close it. Autocommit means every write in
/// `f` is already durable by the time it returns.
pub fn session<T>(path: Option<&Path>, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    let conn = connect(path)?;
    f(&conn)
}

fn in_transaction<T>(conn: &Connection, f: impl FnOnce(&Connection) -> Result<T>) -> Result<T> {
    if conn.is_autocommit() {
        let tx = conn.unchecked_transaction()?;
        let out = f(&tx)?;
        tx.commit()?;
        Ok(out)
    } else {
        f(conn)
    }
}

// --- the `_needs_review` SQL function ----------------------------------------

/// Register `_needs_review(number_conf, reviewed, rejected, uncertain,
/// threshold)` on this connection, so review queries can filter on it in SQL
/// instead of pulling every row into Rust to check.
pub fn register_needs_review(conn: &Connection) -> Result<()> {
    conn.create_scalar_function(
        "_needs_review",
        5,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |ctx| {
            Ok(needs_review(
                ctx.get(0)?,
                ctx.get(1)?,
                ctx.get(2)?,
                ctx.get(3)?,
                ctx.get(4)?,
            ))
        },
    )
}

/// A detection a human should still look at.
///
/// A culled frame normally leaves review: it has been dealt with. The
/// exception is a cull the measurement was not sure about -- a pan held on
/// one end of the car reads as blurred when averaged over the whole vehicle,
/// and a shoot that silently loses those is worse than one that culls
/// nothing. Those come back into review until someone has looked.
fn needs_review(
    number_conf: Option<f64>,
    reviewed: Option<i64>,
    rejected: Option<i64>,
    uncertain: Option<i64>,
    threshold: Option<f64>,
) -> i64 {
    if reviewed.unwrap_or(0) != 0 {
        return 0;
    }
    if rejected.unwrap_or(0) != 0 {
        return i64::from(uncertain.unwrap_or(0) != 0);
    }
    let threshold = match threshold {
        Some(t) if t.is_finite() && t != 0.0 => t,
        _ => 0.8,
    };
    i64::from(number_conf.is_none_or(|c| c < threshold))
}

// --- row types ---------------------------------------------------------------

#[derive(Debug, Clone, PartialEq)]
pub struct Job {
    pub id: i64,
    pub root: String,
    pub label: Option<String>,
    pub created_at: f64,
    pub status: String,
    pub settings_json: Option<Value>,
    pub shoot_type_suggested: Option<String>,
    pub shoot_type_confidence: Option<f64>,
    pub shoot_type_accepted: Option<String>,
}

pub fn job_from_row(row: &Row<'_>) -> Result<Job> {
    Ok(Job {
        id: row.get("id")?,
        root: row.get("root")?,
        label: row.get("label")?,
        created_at: row.get("created_at")?,
        status: row.get("status")?,
        settings_json: opt_json(row.get("settings_json")?),
        shoot_type_suggested: row.get("shoot_type_suggested").ok(),
        shoot_type_confidence: row.get("shoot_type_confidence").ok(),
        shoot_type_accepted: row.get("shoot_type_accepted").ok(),
    })
}

/// A job plus the counts `list_jobs` computes alongside it.
#[derive(Debug, Clone, PartialEq)]
pub struct JobSummary {
    pub id: i64,
    pub root: String,
    pub label: Option<String>,
    pub created_at: f64,
    pub status: String,
    pub settings_json: Option<Value>,
    pub image_count: i64,
    pub detection_count: i64,
    /// Frames nobody has looked at yet -- not "status != 'detected'", which
    /// would count unreadable frames as still to come forever.
    pub unfinished_count: i64,
    pub failed_count: i64,
    /// Whether grouping has ever run: an album that was culled and stopped
    /// has none, and review needs to say that.
    pub grouped_count: i64,
}

fn job_summary_from_row(row: &Row<'_>) -> Result<JobSummary> {
    Ok(JobSummary {
        id: row.get("id")?,
        root: row.get("root")?,
        label: row.get("label")?,
        created_at: row.get("created_at")?,
        status: row.get("status")?,
        settings_json: opt_json(row.get("settings_json")?),
        image_count: row.get("image_count")?,
        detection_count: row.get("detection_count")?,
        unfinished_count: row.get("unfinished_count")?,
        failed_count: row.get("failed_count")?,
        grouped_count: row.get("grouped_count")?,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub id: i64,
    pub job_id: i64,
    pub path: String,
    pub preview_path: Option<String>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub status: String,
    pub error: Option<String>,
    pub written_at: Option<f64>,
    pub stars: Option<i64>,
    pub rejected: bool,
    pub thumb_path: Option<String>,
    pub camera: Option<String>,
    pub burst_key: Option<i64>,
    pub taken_at: Option<f64>,
    pub rating_in_file: Option<i64>,
    pub label_in_file: Option<String>,
    pub sharpness: Option<f64>,
    pub rating: Option<f64>,
    pub rating_verdict: Option<String>,
}

pub fn image_from_row(row: &Row<'_>) -> Result<Image> {
    Ok(Image {
        id: row.get("id")?,
        job_id: row.get("job_id")?,
        path: row.get("path")?,
        preview_path: row.get("preview_path")?,
        width: row.get("width")?,
        height: row.get("height")?,
        status: row.get("status")?,
        error: row.get("error")?,
        written_at: row.get("written_at")?,
        stars: row.get("stars")?,
        rejected: row.get::<_, i64>("rejected")? != 0,
        thumb_path: row.get("thumb_path")?,
        camera: row.get("camera")?,
        burst_key: row.get("burst_key")?,
        taken_at: row.get("taken_at")?,
        rating_in_file: row.get("rating_in_file")?,
        label_in_file: row.get("label_in_file")?,
        sharpness: row.get("sharpness")?,
        rating: row.get("rating")?,
        rating_verdict: row.get("rating_verdict")?,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Detection {
    pub id: i64,
    pub image_id: i64,
    pub x1: Option<f64>,
    pub y1: Option<f64>,
    pub x2: Option<f64>,
    pub y2: Option<f64>,
    pub cls: Option<String>,
    pub conf: Option<f64>,
    pub crop_path: Option<String>,
    pub number: Option<String>,
    pub number_source: Option<String>,
    pub number_conf: Option<f64>,
    pub plate: Option<String>,
    pub plate_state: Option<String>,
    pub plate_conf: Option<f64>,
    pub attributes: Option<Value>,
    pub reviewed: bool,
    pub rejected: bool,
    pub signature: Option<String>,
    pub group_key: Option<i64>,
    pub group_size: Option<i64>,
    pub group_agreement: Option<f64>,
    pub colour_hex: Option<String>,
    pub group_colour_hex: Option<String>,
    pub sharpness: Option<f64>,
    pub sharpness_verdict: Option<String>,
    pub cull_reason: Option<String>,
    pub clipped: Option<i64>,
    pub rating: Option<f64>,
    pub rating_verdict: Option<String>,
    pub stars: Option<i64>,
    pub bystander: Option<i64>,
    pub panning: Option<i64>,
    pub background: Option<f64>,
    pub sharp_end: Option<String>,
    pub uncertain: Option<i64>,
    pub embedding: Option<String>,
    pub predicted_stars: Option<i64>,
    pub burst_pick: Option<i64>,
    pub features: Option<Value>,
    pub heuristic: Option<f64>,
    pub region_type: Option<String>,
}

pub fn detection_from_row(row: &Row<'_>) -> Result<Detection> {
    Ok(Detection {
        id: row.get("id")?,
        image_id: row.get("image_id")?,
        x1: row.get("x1")?,
        y1: row.get("y1")?,
        x2: row.get("x2")?,
        y2: row.get("y2")?,
        cls: row.get("cls")?,
        conf: row.get("conf")?,
        crop_path: row.get("crop_path")?,
        number: row.get("number")?,
        number_source: row.get("number_source")?,
        number_conf: row.get("number_conf")?,
        plate: row.get("plate")?,
        plate_state: row.get("plate_state")?,
        plate_conf: row.get("plate_conf")?,
        attributes: opt_json(row.get("attributes")?),
        reviewed: row.get("reviewed")?,
        rejected: row.get("rejected")?,
        signature: row.get("signature")?,
        group_key: row.get("group_key")?,
        group_size: row.get("group_size")?,
        group_agreement: row.get("group_agreement")?,
        colour_hex: row.get("colour_hex")?,
        group_colour_hex: row.get("group_colour_hex")?,
        sharpness: row.get("sharpness")?,
        sharpness_verdict: row.get("sharpness_verdict")?,
        cull_reason: row.get("cull_reason")?,
        clipped: row.get("clipped")?,
        rating: row.get("rating")?,
        rating_verdict: row.get("rating_verdict")?,
        stars: row.get("stars")?,
        bystander: row.get("bystander")?,
        panning: row.get("panning")?,
        background: row.get("background")?,
        sharp_end: row.get("sharp_end")?,
        uncertain: row.get("uncertain")?,
        embedding: row.get("embedding")?,
        predicted_stars: row.get("predicted_stars")?,
        burst_pick: row.get("burst_pick")?,
        features: opt_json(row.get("features")?),
        heuristic: row.get("heuristic")?,
        region_type: row.get("region_type")?,
    })
}

/// A candidate handed to the Train screen by [`next_to_rate`].
#[derive(Debug, Clone, PartialEq)]
pub struct NextToRate {
    pub id: i64,
    pub crop_path: Option<String>,
    pub x1: Option<f64>,
    pub y1: Option<f64>,
    pub x2: Option<f64>,
    pub y2: Option<f64>,
    pub frame: String,
    pub preview_path: Option<String>,
}

fn next_to_rate_from_row(row: &Row<'_>) -> Result<NextToRate> {
    Ok(NextToRate {
        id: row.get("id")?,
        crop_path: row.get("crop_path")?,
        x1: row.get("x1")?,
        y1: row.get("y1")?,
        x2: row.get("x2")?,
        y2: row.get("y2")?,
        frame: row.get("frame")?,
        preview_path: row.get("preview_path")?,
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct SharpnessLabelRow {
    pub stars: i64,
    pub pan: i64,
    pub heur_pan: Option<i64>,
    pub features: Option<Value>,
}

fn sharpness_label_from_row(row: &Row<'_>) -> Result<SharpnessLabelRow> {
    Ok(SharpnessLabelRow {
        stars: row.get("stars")?,
        pan: row.get("pan")?,
        heur_pan: row.get("heur_pan")?,
        features: opt_json(row.get("features")?),
    })
}

/// What `set_analysis` stores against a detection: the identifying fields
/// plus `attributes`, the full vehicle analysis as JSON (kept as a `Value`
/// rather than a fixed struct because that shape is still moving, and the
/// `attributes` column has always been an opaque blob to this crate).
#[derive(Debug, Clone, PartialEq)]
pub struct Analysis {
    pub race_number: Option<String>,
    pub number_source: Option<String>,
    pub number_conf: Option<f64>,
    pub plate: Option<String>,
    pub plate_state: Option<String>,
    pub plate_conf: Option<f64>,
    pub attributes: Value,
}

/// Parse a JSON column leniently: a malformed or absent value reads as
/// absent rather than an error, since a stale or hand-edited row should not
/// take down a read.
fn opt_json(text: Option<String>) -> Option<Value> {
    text.and_then(|t| serde_json::from_str(&t).ok())
}

// --- jobs --------------------------------------------------------------------

pub fn create_job(
    conn: &Connection,
    root: &Path,
    label: Option<&str>,
    settings: &Value,
) -> Result<i64> {
    let label = label
        .map(str::to_string)
        .or_else(|| root.file_name().map(|n| n.to_string_lossy().into_owned()));
    let settings_json = serde_json::to_string(settings)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    conn.execute(
        "INSERT INTO jobs (root, label, created_at, settings_json) VALUES (?,?,?,?)",
        (
            root.to_string_lossy().as_ref(),
            label,
            now_unix(),
            settings_json,
        ),
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn set_job_status(conn: &Connection, job_id: i64, status: &str) -> Result<()> {
    conn.execute("UPDATE jobs SET status=? WHERE id=?", (status, job_id))?;
    Ok(())
}

pub fn latest_job(conn: &Connection) -> Result<Option<Job>> {
    conn.query_row(
        "SELECT * FROM jobs ORDER BY id DESC LIMIT 1",
        [],
        job_from_row,
    )
    .optional()
}

pub fn list_jobs(conn: &Connection) -> Result<Vec<JobSummary>> {
    let mut stmt = conn.prepare(
        "SELECT j.*,
               (SELECT COUNT(*) FROM images i WHERE i.job_id = j.id) AS image_count,
               (SELECT COUNT(*) FROM detections d
                  JOIN images i2 ON i2.id = d.image_id
                 WHERE i2.job_id = j.id) AS detection_count,
               (SELECT COUNT(*) FROM images i3
                 WHERE i3.job_id = j.id AND i3.status = 'pending')
                 AS unfinished_count,
               (SELECT COUNT(*) FROM images i5
                 WHERE i5.job_id = j.id AND i5.status = 'error')
                 AS failed_count,
               (SELECT COUNT(*) FROM detections d2
                  JOIN images i4 ON i4.id = d2.image_id
                 WHERE i4.job_id = j.id AND d2.group_key IS NOT NULL)
                 AS grouped_count
          FROM jobs j ORDER BY j.id DESC",
    )?;
    let rows = stmt.query_map([], job_summary_from_row)?;
    rows.collect()
}

// --- images ------------------------------------------------------------------

pub fn add_images(conn: &Connection, job_id: i64, paths: &[PathBuf]) -> Result<()> {
    // Paths are stored as UTF-8 text: a non-UTF-8 path stored lossily
    // names a different file that does not exist, and every later read by
    // that spelling would silently miss. Refuse the whole batch (nothing
    // is inserted) instead of storing a spelling nobody can open.
    if let Some(bad) = paths.iter().find(|path| path.to_str().is_none()) {
        return Err(rusqlite::Error::ToSqlConversionFailure(Box::new(
            std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                format!(
                    "{}: path is not valid UTF-8 and cannot be stored exactly; rename it to a UTF-8 name",
                    bad.display()
                ),
            ),
        )));
    }
    in_transaction(conn, |conn| {
        let mut stmt = conn.prepare("INSERT OR IGNORE INTO images (job_id, path) VALUES (?,?)")?;
        for p in paths {
            stmt.execute((job_id, p.to_string_lossy().as_ref()))?;
        }
        Ok(())
    })
}

pub fn pending_images(conn: &Connection, job_id: i64, status: &str) -> Result<Vec<Image>> {
    let mut stmt = conn.prepare("SELECT * FROM images WHERE job_id=? AND status=? ORDER BY id")?;
    let rows = stmt.query_map((job_id, status), image_from_row)?;
    rows.collect()
}

/// List an album's frames in contact-sheet order.
pub fn list_images(
    conn: &Connection,
    job_id: i64,
    limit: Option<i64>,
    offset: i64,
) -> Result<Vec<Image>> {
    let limit = limit.unwrap_or(500).clamp(1, 5000);
    let mut stmt =
        conn.prepare("SELECT * FROM images WHERE job_id=? ORDER BY id LIMIT ? OFFSET ?")?;
    let rows = stmt.query_map((job_id, limit, offset.max(0)), image_from_row)?;
    rows.collect()
}

pub fn get_image(conn: &Connection, image_id: i64) -> Result<Option<Image>> {
    conn.query_row(
        "SELECT * FROM images WHERE id=?",
        [image_id],
        image_from_row,
    )
    .optional()
}

/// Apply the hand review state for a frame, including frames with no subjects.
/// `None` leaves the corresponding value unchanged; `Some(0)` clears stars.
pub fn update_image_review(
    conn: &Connection,
    image_id: i64,
    stars: Option<i64>,
    rejected: Option<bool>,
) -> Result<bool> {
    let changed = match (stars, rejected) {
        (Some(stars), Some(rejected)) => conn.execute(
            "UPDATE images SET stars=?, rejected=? WHERE id=?",
            (
                if stars == 0 { None } else { Some(stars) },
                rejected as i64,
                image_id,
            ),
        )?,
        (Some(stars), None) => conn.execute(
            "UPDATE images SET stars=? WHERE id=?",
            (if stars == 0 { None } else { Some(stars) }, image_id),
        )?,
        (None, Some(rejected)) => conn.execute(
            "UPDATE images SET rejected=? WHERE id=?",
            (rejected as i64, image_id),
        )?,
        (None, None) => 0,
    };
    Ok(changed != 0)
}

pub fn delete_image(conn: &Connection, image_id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM images WHERE id=?", [image_id])? != 0)
}

/// A photo to compare vision models on: the biggest car on it is what they are
/// shown, and `close_up` the picture naming has left of it.
pub struct BenchPick {
    pub image: i64,
    pub path: String,
    pub car: i64,
    pub close_up: Option<String>,
}

/// Sharp photos of a car, a fresh sample every time: first the ones where it is
/// big, and of those the ones whose close-up need not be cut. There are more than
/// are shown: a drive may be away.
///
/// Sharpness is ranked within each album: cameras and lenses score on different
/// scales, so a global ranking hands one album every slot. An album's sharpest
/// photos often share the highest score, and share its rank.
pub fn bench_pick(conn: &Connection) -> Result<Vec<BenchPick>> {
    let mut stmt = conn.prepare(
        "WITH cars AS (
            SELECT i.id AS image, i.path, i.job_id, d.id AS car, d.crop_path, d.sharpness,
                   (d.x2 - d.x1) * (d.y2 - d.y1) / MAX(1.0, 1.0 * i.width * i.height) AS share,
                   ROW_NUMBER() OVER (PARTITION BY i.id
                                      ORDER BY (d.x2 - d.x1) * (d.y2 - d.y1) DESC) AS place
              FROM images i JOIN detections d ON d.image_id = i.id
             WHERE COALESCE(i.copy_of, 0) = 0 AND d.sharpness IS NOT NULL
               AND (d.region_type IS NULL OR d.region_type = 'vehicle')
        ), ranked AS (
            SELECT *, CUME_DIST() OVER (PARTITION BY job_id ORDER BY sharpness) AS rank
              FROM cars WHERE place = 1
        )
        SELECT image, path, car, crop_path FROM ranked WHERE rank >= 0.8
         ORDER BY COALESCE(share, 0) < 0.06, crop_path IS NULL, random() LIMIT 40",
    )?;
    let rows = stmt.query_map([], |row| {
        Ok(BenchPick {
            image: row.get(0)?,
            path: row.get(1)?,
            car: row.get(2)?,
            close_up: row.get(3)?,
        })
    })?;
    rows.collect()
}

/// Whether `path` is a frame of a scanned album. `DescribeImage` is a webview
/// command, so it may only read a photograph the library already holds: an
/// arbitrary filesystem path would put any file's preview in front of the
/// cloud model.
pub fn frame_exists(conn: &Connection, path: &str) -> Result<bool> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM images WHERE path = ?1)",
        [path],
        |row| row.get(0),
    )
}

/// The largest vehicle box on a photo, in the embedded preview's pixels.
pub fn largest_vehicle_box(conn: &Connection, path: &str) -> Result<Option<[f64; 4]>> {
    conn.query_row(
        "SELECT d.x1, d.y1, d.x2, d.y2 FROM detections d JOIN images i ON i.id = d.image_id
          WHERE i.path = ? AND (d.region_type IS NULL OR d.region_type = 'vehicle')
          ORDER BY (d.x2 - d.x1) * (d.y2 - d.y1) DESC LIMIT 1",
        [path],
        |row| Ok([row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
    )
    .optional()
}

pub fn set_image_result(
    conn: &Connection,
    image_id: i64,
    status: &str,
    preview_path: Option<&str>,
    width: Option<i64>,
    height: Option<i64>,
    error: Option<&str>,
) -> Result<()> {
    conn.execute(
        "UPDATE images
              SET status=?, preview_path=COALESCE(?, preview_path),
                  width=COALESCE(?, width), height=COALESCE(?, height), error=?
            WHERE id=?",
        (status, preview_path, width, height, error, image_id),
    )?;
    Ok(())
}

/// Store frame-level focus/rating for images where no detection supplied a
/// subject score. This keeps no-subject frames reviewable and sortable.
pub fn set_image_quality(
    conn: &Connection,
    image_id: i64,
    sharpness: Option<f64>,
    rating: Option<f64>,
    rating_verdict: Option<&str>,
    stars: Option<i64>,
    rejected: Option<bool>,
) -> Result<bool> {
    in_transaction(conn, |conn| {
        if conn
            .query_row("SELECT 1 FROM images WHERE id=?", [image_id], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?
            .is_none()
        {
            return Ok(false);
        }
        if sharpness.is_some() || rating.is_some() || rating_verdict.is_some() {
            conn.execute(
                "UPDATE images SET sharpness=COALESCE(?, sharpness), rating=COALESCE(?, rating),
                 rating_verdict=COALESCE(?, rating_verdict) WHERE id=?",
                (sharpness, rating, rating_verdict, image_id),
            )?;
        }
        if let Some(stars) = stars {
            conn.execute(
                "UPDATE images SET stars=? WHERE id=?",
                (if stars == 0 { None } else { Some(stars) }, image_id),
            )?;
        }
        if let Some(rejected) = rejected {
            conn.execute(
                "UPDATE images SET rejected=? WHERE id=?",
                (rejected as i64, image_id),
            )?;
        }
        Ok(true)
    })
}

// --- detections --------------------------------------------------------------

pub fn add_detection(
    conn: &Connection,
    image_id: i64,
    bbox: [f64; 4],
    cls: &str,
    conf: f64,
    crop_path: &str,
) -> Result<i64> {
    conn.execute(
        "INSERT INTO detections (image_id, x1, y1, x2, y2, cls, conf, crop_path)
           VALUES (?,?,?,?,?,?,?,?)",
        (
            image_id, bbox[0], bbox[1], bbox[2], bbox[3], cls, conf, crop_path,
        ),
    )?;
    Ok(conn.last_insert_rowid())
}

pub fn set_number(
    conn: &Connection,
    det_id: i64,
    number: Option<&str>,
    source: &str,
    confidence: f64,
) -> Result<()> {
    conn.execute(
        "UPDATE detections SET number=?, number_source=?, number_conf=? WHERE id=?",
        (number, source, confidence, det_id),
    )?;
    Ok(())
}

/// Store a completed [`Analysis`] against a detection.
pub fn set_analysis(
    conn: &Connection,
    det_id: i64,
    analysis: &Analysis,
    colour_hex: Option<&str>,
    sharpness: Option<f64>,
    sharpness_verdict: Option<&str>,
) -> Result<()> {
    let attributes = serde_json::to_string(&analysis.attributes)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    conn.execute(
        "UPDATE detections
              SET number=?, number_source=?, number_conf=?,
                  plate=?, plate_state=?, plate_conf=?, attributes=?,
                  colour_hex=COALESCE(?, colour_hex),
                  sharpness=COALESCE(?, sharpness),
                  sharpness_verdict=COALESCE(?, sharpness_verdict)
            WHERE id=?",
        (
            &analysis.race_number,
            &analysis.number_source,
            analysis.number_conf,
            &analysis.plate,
            &analysis.plate_state,
            analysis.plate_conf,
            attributes,
            colour_hex,
            sharpness,
            sharpness_verdict,
            det_id,
        ),
    )?;
    Ok(())
}

/// Record which camera took each frame and which burst it belongs to.
///
/// Written after the folder is read, before any frame is analysed, so
/// grouping and the review screen can both lean on it. Frames the scan has
/// never heard of are ignored: this only annotates, it does not decide what
/// is in the job. Returns how many images were matched.
pub fn set_frame_origin(conn: &Connection, job_id: i64, frames: &[Frame]) -> Result<usize> {
    in_transaction(conn, |conn| {
        let known = images_by_path_key(conn, job_id)?;
        let mut update =
            conn.prepare("UPDATE images SET camera=?, burst_key=?, taken_at=? WHERE id=?")?;
        let mut n = 0;
        for frame in frames {
            if let Some(&image_id) = known.get(&path_key(&frame.path)) {
                update.execute((&frame.camera, frame.burst as i64, frame.taken, image_id))?;
                n += 1;
            }
        }
        Ok(n)
    })
}

/// Record the rating and colour label each file already carried.
///
/// `marks` is keyed by path, holding `(rating, label)`. A rating of zero is
/// not a rating: every camera writes 0 for "not rated", so treating it as a
/// deliberate one star would put a floor under the whole shoot. Returns how
/// many images got a rating (as opposed to just a label, or nothing).
pub fn set_existing_marks(
    conn: &Connection,
    job_id: i64,
    marks: &HashMap<String, (Option<i64>, Option<String>)>,
) -> Result<usize> {
    in_transaction(conn, |conn| {
        let known = images_by_path_key(conn, job_id)?;
        let mut update =
            conn.prepare("UPDATE images SET rating_in_file=?, label_in_file=? WHERE id=?")?;
        let mut with_rating = 0;
        for (path, (rating, label)) in marks {
            let Some(&image_id) = known.get(&path_key(path)) else {
                continue;
            };
            let stars = rating.filter(|r| (1..=5).contains(r));
            let label = label.as_deref().map(str::trim).filter(|s| !s.is_empty());
            update.execute((stars, label, image_id))?;
            if stars.is_some() {
                with_rating += 1;
            }
        }
        Ok(with_rating)
    })
}

fn images_by_path_key(conn: &Connection, job_id: i64) -> Result<HashMap<String, i64>> {
    let mut stmt = conn.prepare("SELECT id, path FROM images WHERE job_id=?")?;
    let mut rows = stmt.query([job_id])?;
    let mut known = HashMap::new();
    while let Some(row) = rows.next()? {
        let id: i64 = row.get(0)?;
        let path: String = row.get(1)?;
        known.insert(path_key(&path), id);
    }
    Ok(known)
}

/// Matches `os.path.normcase(os.path.normpath(path))` closely enough for the
/// absolute Windows paths this tool ever sees: forward slashes become
/// backslashes, repeated separators collapse, and case folds.
///
/// exiftool reports `SourceFile` with forward slashes and the database holds
/// what Windows gave us, so comparing the strings directly matched nothing at
/// all -- see `set_frame_origin` and `set_existing_marks` below.
///
/// ponytail: does not resolve "." or ".." components. Every caller hands this
/// an absolute path from exiftool or a directory walk, neither of which ever
/// produces one, so a full lexical normpath would be dead code here.
fn path_key(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut prev_sep = false;
    for ch in path.chars() {
        let ch = if ch == '/' { '\\' } else { ch };
        if ch == '\\' {
            if prev_sep {
                continue;
            }
            prev_sep = true;
        } else {
            prev_sep = false;
        }
        out.push(ch);
    }
    if out.len() > 3 && out.ends_with('\\') {
        out.pop();
    }
    out.to_lowercase()
}

/// Everything known about the picture, as opposed to what is in it. Defaults
/// used elsewhere for an unmeasured detection: `panning = false`,
/// `sharp_end = "even"`, `background = -1.0`, `uncertain = false`.
// Kept as one keyword-style setter rather than a builder or options struct:
// there's only this one call site.
#[allow(clippy::too_many_arguments)]
pub fn set_quality(
    conn: &Connection,
    det_id: i64,
    sharpness: f64,
    sharpness_verdict: &str,
    clipped: i64,
    rating: f64,
    rating_verdict: &str,
    panning: bool,
    sharp_end: &str,
    background: f64,
    uncertain: bool,
) -> Result<()> {
    conn.execute(
        "UPDATE detections
              SET sharpness=?, sharpness_verdict=?, clipped=?,
                  rating=?, rating_verdict=?, panning=?, background=?,
                  sharp_end=?, uncertain=?
            WHERE id=?",
        (
            sharpness,
            sharpness_verdict,
            clipped,
            rating,
            rating_verdict,
            panning as i64,
            background,
            sharp_end,
            uncertain as i64,
            det_id,
        ),
    )?;
    Ok(())
}

/// Cut a detection before it is identified, and say why.
///
/// Rejected rather than deleted: the crop and its score stay, so the
/// Rejected view can show what was cut and put anything back that should not
/// have been. `uncertain` marks a cull that was a close call, so review can
/// surface it rather than leaving it to be found by someone counting frames.
pub fn cull_detection(conn: &Connection, det_id: i64, reason: &str, uncertain: bool) -> Result<()> {
    conn.execute(
        "UPDATE detections SET rejected=1, cull_reason=?, uncertain=? WHERE id=?",
        (reason, uncertain as i64, det_id),
    )?;
    Ok(())
}

pub fn unread_detections(conn: &Connection, job_id: i64) -> Result<Vec<Detection>> {
    let mut stmt = conn.prepare(
        "SELECT d.* FROM detections d
             JOIN images i ON i.id = d.image_id
            WHERE i.job_id=? AND d.number_source IS NULL
            ORDER BY d.id",
    )?;
    let rows = stmt.query_map([job_id], detection_from_row)?;
    rows.collect()
}

/// List all detections in an album. Callers can filter rejected rows in SQL
/// when they need the review, rejected, or all views.
pub fn list_detections(conn: &Connection, job_id: i64) -> Result<Vec<Detection>> {
    let mut stmt = conn.prepare(
        "SELECT d.* FROM detections d JOIN images i ON i.id=d.image_id
         WHERE i.job_id=? ORDER BY d.id",
    )?;
    let rows = stmt.query_map([job_id], detection_from_row)?;
    rows.collect()
}

pub fn get_detection(conn: &Connection, det_id: i64) -> Result<Option<Detection>> {
    conn.query_row(
        "SELECT * FROM detections WHERE id=?",
        [det_id],
        detection_from_row,
    )
    .optional()
}

/// Update fields a reviewer can change without this crate needing its own
/// copy of the full vehicle-analysis model.
#[allow(clippy::too_many_arguments)]
pub fn update_detection_review(
    conn: &Connection,
    det_id: i64,
    number: Option<Option<&str>>,
    plate: Option<Option<&str>>,
    attributes: Option<&Value>,
    rejected: Option<bool>,
    reviewed: Option<bool>,
    stars: Option<Option<i64>>,
    bystander: Option<bool>,
) -> Result<bool> {
    in_transaction(conn, |conn| {
        if conn
            .query_row("SELECT 1 FROM detections WHERE id=?", [det_id], |row| {
                row.get::<_, i64>(0)
            })
            .optional()?
            .is_none()
        {
            return Ok(false);
        }
        if let Some(number) = number {
            conn.execute(
                "UPDATE detections SET number=?, number_source='manual', number_conf=CASE WHEN ? IS NULL THEN NULL ELSE 1.0 END WHERE id=?",
                (number, number, det_id),
            )?;
        }
        if let Some(plate) = plate {
            conn.execute("UPDATE detections SET plate=? WHERE id=?", (plate, det_id))?;
        }
        if let Some(attributes) = attributes {
            let attributes = serde_json::to_string(attributes)
                .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
            // A hand-written reading settles the box: it counts as read (`read_at`,
            // so Identify never offers it as unread again) and as reviewed (so the
            // engine's own pass may not write over it). An explicit `reviewed` in
            // the same call still wins where it is applied below.
            conn.execute(
                "UPDATE detections SET attributes=?, read_at=unixepoch('now') WHERE id=?",
                (attributes, det_id),
            )?;
            if reviewed.is_none() {
                conn.execute("UPDATE detections SET reviewed=1 WHERE id=?", [det_id])?;
            }
        }
        if let Some(rejected) = rejected {
            conn.execute(
                "UPDATE detections SET rejected=? WHERE id=?",
                (rejected as i64, det_id),
            )?;
        }
        if let Some(reviewed) = reviewed {
            conn.execute(
                "UPDATE detections SET reviewed=? WHERE id=?",
                (reviewed as i64, det_id),
            )?;
        }
        if let Some(stars) = stars {
            conn.execute("UPDATE detections SET stars=? WHERE id=?", (stars, det_id))?;
        }
        if let Some(bystander) = bystander {
            conn.execute(
                "UPDATE detections SET bystander=? WHERE id=?",
                (bystander as i64, det_id),
            )?;
        }
        Ok(true)
    })
}

pub fn delete_detection(conn: &Connection, det_id: i64) -> Result<bool> {
    Ok(conn.execute("DELETE FROM detections WHERE id=?", [det_id])? != 0)
}

/// Store grouping's per-detection result. Passing `None` clears a previous
/// grouping, which is how regroup/reset returns an album to its initial state.
pub fn set_detection_group(
    conn: &Connection,
    det_id: i64,
    group_key: Option<i64>,
    group_size: Option<i64>,
    agreement: Option<f64>,
    group_colour_hex: Option<&str>,
) -> Result<bool> {
    Ok(conn.execute(
        "UPDATE detections SET group_key=?, group_size=?, group_agreement=?, group_colour_hex=? WHERE id=?",
        (group_key, group_size, agreement, group_colour_hex, det_id),
    )? != 0)
}

pub fn clear_groups(conn: &Connection, job_id: Option<i64>) -> Result<usize> {
    let changed = match job_id {
        Some(job_id) => conn.execute(
            "UPDATE detections SET group_key=NULL, group_size=NULL, group_agreement=NULL,
             group_colour_hex=NULL WHERE image_id IN (SELECT id FROM images WHERE job_id=?)",
            [job_id],
        )?,
        None => conn.execute(
            "UPDATE detections SET group_key=NULL, group_size=NULL, group_agreement=NULL,
             group_colour_hex=NULL",
            [],
        )?,
    };
    Ok(changed)
}

/// Persist cull/training measurements produced by the Rust engine.
pub fn set_detection_measurement(
    conn: &Connection,
    det_id: i64,
    features: Option<&[f64]>,
    heuristic: Option<f64>,
    region_type: Option<&str>,
) -> Result<bool> {
    let features = features
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    Ok(conn.execute(
        "UPDATE detections SET features=?, heuristic=?, region_type=COALESCE(?, region_type) WHERE id=?",
        (features, heuristic, region_type, det_id),
    )? != 0)
}

/// What the crop looks like to the similarity model.
pub fn set_embedding(conn: &Connection, det_id: i64, packed: &str) -> Result<()> {
    conn.execute(
        "UPDATE detections SET embedding=? WHERE id=?",
        (packed, det_id),
    )?;
    Ok(())
}

// --- sharpness training -------------------------------------------------------

/// A crop nobody has rated yet, from one slice of the measured range.
///
/// The caller picks the slice: a random crop of a shoot is mostly blur and
/// would spend the whole session on the easy cases, so asking for every
/// slice in turn is what puts the borderline frames in front of a person.
pub fn next_to_rate(
    conn: &Connection,
    pan: i64,
    low: f64,
    high: f64,
    job_id: Option<i64>,
) -> Result<Option<NextToRate>> {
    conn.query_row(
        "SELECT d.id, d.crop_path, d.x1, d.y1, d.x2, d.y2,
                  i.path AS frame, i.preview_path
             FROM detections d
             JOIN images i ON i.id = d.image_id
        LEFT JOIN sharpness_labels l
               ON l.path = i.path AND l.x1 = d.x1 AND l.y1 = d.y1
              AND l.x2 = d.x2 AND l.y2 = d.y2
            WHERE l.path IS NULL AND d.crop_path IS NOT NULL
              AND d.sharpness IS NOT NULL
              AND COALESCE(d.panning, 0) = ?
              AND d.sharpness >= ? AND d.sharpness < ?
              AND (? IS NULL OR i.job_id = ?)
            ORDER BY random() LIMIT 1",
        (pan, low, high, job_id, job_id),
        next_to_rate_from_row,
    )
    .optional()
}

// Same call as `set_quality` above: a direct port of a keyword-argument setter.
#[allow(clippy::too_many_arguments)]
pub fn add_sharpness_label(
    conn: &Connection,
    frame: &str,
    bbox: [f64; 4],
    stars: i64,
    pan: bool,
    heur_pan: bool,
    features: Option<&[f64]>,
    version: i64,
) -> Result<()> {
    let features_json = features
        .filter(|f| !f.is_empty())
        .map(serde_json::to_string)
        .transpose()
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    conn.execute(
        "INSERT OR REPLACE INTO sharpness_labels
               (path, x1, y1, x2, y2, stars, pan, heur_pan, features,
                feature_version, created_at)
           VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        (
            frame,
            bbox[0],
            bbox[1],
            bbox[2],
            bbox[3],
            stars,
            pan as i64,
            heur_pan as i64,
            features_json,
            version,
            now_unix(),
        ),
    )?;
    Ok(())
}

pub fn undo_sharpness_label(conn: &Connection) -> Result<()> {
    conn.execute(
        "DELETE FROM sharpness_labels WHERE rowid = \
         (SELECT max(rowid) FROM sharpness_labels)",
        [],
    )?;
    Ok(())
}

/// Every rating that can be learned from: rated, and measured the way the
/// current features are measured.
pub fn sharpness_labels(conn: &Connection, version: i64) -> Result<Vec<SharpnessLabelRow>> {
    let mut stmt = conn.prepare(
        "SELECT stars, pan, heur_pan, features FROM sharpness_labels
            WHERE stars > 0 AND features IS NOT NULL AND feature_version = ?",
    )?;
    let rows = stmt.query_map([version], sharpness_label_from_row)?;
    rows.collect()
}

pub fn sharpness_label_counts(conn: &Connection) -> Result<HashMap<i64, i64>> {
    let mut stmt =
        conn.prepare("SELECT stars, count(*) AS n FROM sharpness_labels GROUP BY stars")?;
    let rows = stmt.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?)))?;
    rows.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn columns(conn: &Connection, table: &str) -> HashSet<String> {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .unwrap();
        let rows = stmt.query_map([], |row| row.get::<_, String>(1)).unwrap();
        rows.map(Result::unwrap).collect()
    }

    #[test]
    fn a_fresh_jobs_table_gets_the_type_suggestion_columns() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        migrate(&conn).unwrap();
        let cols = columns(&conn, "jobs");
        for col in [
            "shoot_type_suggested",
            "shoot_type_confidence",
            "shoot_type_accepted",
        ] {
            assert!(cols.contains(col), "missing jobs.{col}: {cols:?}");
        }
        conn.execute(
            "INSERT INTO jobs(id,root,created_at) VALUES(1,'C:\\Photos',0)",
            [],
        )
        .unwrap();
        let (suggested, confidence, accepted): (Option<String>, Option<f64>, Option<String>) =
            conn.query_row(
                "SELECT shoot_type_suggested,shoot_type_confidence,shoot_type_accepted FROM jobs WHERE id=1",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(
            (suggested, confidence, accepted),
            (None, None, None),
            "an existing album has no suggestion and no accepted type"
        );
    }

    #[test]
    fn beta_two_repairs_only_interrupted_numbers_once() {
        let conn = connect(Some(Path::new(":memory:"))).unwrap();
        conn.execute_batch(
            r#"
            DELETE FROM library_migrations WHERE name='beta2_ocr_read_v1';
            INSERT INTO jobs(id,root,created_at,status,settings_json) VALUES
                (1,'a',0,'stopped','{}'),
                (2,'b',0,'done','{}'),
                (3,'c',0,'stopped','{"vlm_inherit":1,"use_vlm":false}'),
                (4,'d',0,'stopped','{"native_stage_skip":["identify:vision"]}');
            INSERT INTO images(id,job_id,path) SELECT id,id,root FROM jobs;
            INSERT INTO detections(id,image_id,read_at,attributes)
                SELECT id,id,123,'{"ocr_read":true}' FROM jobs;
            INSERT INTO detections(image_id,read_at,attributes) VALUES
                (1,123,'{"ocr_read":true,"make":"Ford"}'),
                (1,123,'{"ocr_read":true,"number_source":"manual"}'),
                (1,123,'{"ocr_read":true,"fast_path":true}'),
                (1,123,'{"ocr_read":true,"team":"Test"}'),
                (1,123,'{"ocr_read":true');
        "#,
        )
        .unwrap();
        migrate(&conn).unwrap();
        let unread = || {
            conn.query_row(
                "SELECT group_concat(id) FROM detections WHERE read_at IS NULL",
                [],
                |r| r.get::<_, Option<String>>(0),
            )
            .unwrap()
        };
        assert_eq!(unread().as_deref(), Some("1"));
        conn.execute("UPDATE detections SET read_at=456 WHERE id=1", [])
            .unwrap();
        migrate(&conn).unwrap();
        assert_eq!(unread(), None, "a later OCR-only run stays finished");
    }

    #[test]
    fn the_read_at_backfill_stamps_a_legacy_engine_reading_once_and_spares_a_hand_edit() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        // `read_at` is added by the migrations, not the first schema.
        migrate(&conn).unwrap();
        conn.execute(
            "INSERT INTO jobs(id,root,created_at) VALUES(1,'C:\\Photos',0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images(id,job_id,path,status) VALUES(1,1,'C:\\Photos\\a.CR3','done')",
            [],
        )
        .unwrap();
        // A reading the engine wrote before `read_at` existed: attributes, no stamp.
        conn.execute(
            "INSERT INTO detections(image_id,cls,conf,attributes) VALUES(1,'car',0.9,'{\"make\":\"Ford\"}')",
            [],
        )
        .unwrap();
        // A reading the photographer typed, through the review API.
        conn.execute(
            "INSERT INTO detections(image_id,cls,conf) VALUES(1,'car',0.9)",
            [],
        )
        .unwrap();
        let manual = conn.last_insert_rowid();
        let typed = serde_json::json!({"make": "Hand", "own_make": "Ford"});
        update_detection_review(
            &conn,
            manual,
            None,
            None,
            Some(&typed),
            None,
            None,
            None,
            None,
        )
        .unwrap();
        let (read_at, reviewed): (Option<f64>, i64) = conn
            .query_row(
                "SELECT read_at,reviewed FROM detections WHERE id=?",
                [manual],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!(
            read_at.is_some(),
            "a hand-written reading settles the box: Identify must not offer it as unread"
        );
        assert_eq!(
            reviewed, 1,
            "and the engine may not write over it on a full run"
        );

        assert_eq!(
            backfill_read_at(&conn).unwrap(),
            1,
            "only the legacy engine row needed the stamp"
        );
        assert_eq!(
            backfill_read_at(&conn).unwrap(),
            0,
            "the backfill runs once: nothing is left to stamp"
        );
        let attributes = get_detection(&conn, manual).unwrap().unwrap().attributes;
        assert_eq!(
            attributes,
            Some(typed.clone()),
            "the hand-written reading is exactly as it was left"
        );
    }

    #[test]
    fn the_catalog_columns_are_added_without_touching_the_frames() {
        let conn = Connection::open_in_memory().unwrap();
        conn.execute_batch(SCHEMA).unwrap();
        conn.execute(
            "INSERT INTO jobs(id,root,created_at) VALUES(1,'C:\\Photos',0)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO images(job_id,path,status,stars) VALUES(1,'C:\\Photos\\a.CR3','done',4)",
            [],
        )
        .unwrap();
        migrate(&conn).unwrap();
        let columns = columns(&conn, "images");
        for column in [
            "catalog_rating",
            "catalog_pick",
            "catalog_label",
            "catalog_at",
            "unit_id",
            "visible",
        ] {
            assert!(columns.contains(column), "{column} is missing: {columns:?}");
        }
        // Additive only: the frame the photographer already rated is intact,
        // and an album from before units existed stays visible.
        let (stars, catalog, visible): (i64, Option<i64>, i64) = conn
            .query_row(
                "SELECT stars,catalog_pick,visible FROM images WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .unwrap();
        assert_eq!((stars, catalog, visible), (4, None, 1));
    }

    #[test]
    fn in_memory_connect_always_initializes_schema() {
        let a = connect(Some(Path::new(":memory:"))).unwrap();
        let b = connect(Some(Path::new(":memory:"))).unwrap();
        for conn in [&a, &b] {
            let count: i64 = conn
                .query_row("SELECT COUNT(*) FROM jobs", [], |r| r.get(0))
                .unwrap();
            assert_eq!(count, 0);
        }
    }

    #[test]
    fn needs_review_ignores_non_finite_threshold() {
        assert_eq!(
            needs_review(Some(0.5), Some(0), Some(0), Some(0), Some(f64::NAN)),
            1
        );
        assert_eq!(
            needs_review(Some(0.5), Some(0), Some(0), Some(0), Some(f64::INFINITY)),
            1
        );
        assert_eq!(
            needs_review(Some(0.5), Some(0), Some(0), Some(0), Some(0.0)),
            1
        );
        assert_eq!(
            needs_review(Some(0.9), Some(0), Some(0), Some(0), Some(f64::NAN)),
            0
        );
    }
}
