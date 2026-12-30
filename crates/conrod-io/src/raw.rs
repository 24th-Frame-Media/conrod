//! A frame as the cull needs it: the camera's own full-size JPEG, which way up
//! it goes, and the tags that say which body took it and when.
//!
//! Replaces exiftool's preview extraction and tag read (`conrod/exif.py`).
//! Only the byte ranges that matter are read, never the whole RAW: the header
//! (a CR3's `moov` box, a CR2's IFDs), the preview, and for a CR3 the few KB of
//! Canon timed metadata. On a slow card or a hard drive that is a few MB a
//! frame instead of thirty. Serial, capture time and the lens come from rawler,
//! which decodes the Canon makernotes (verified against exiftool); it is handed
//! a stand-in built from those ranges, not the file. The other makers' files are
//! found their way around in [`crate::makers`].

use crate::af::{self, AfArea};
use crate::canon_af::{self, CanonAf};
use crate::drive;
use crate::makers::{self, Embedded, Layout};
use crate::tiff::{self, Tiff};
use conrod_core::bursts::{self, Tags};
use rawler::rawsource::RawSource;
use serde_json::Value;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::SystemTime;

/// The file types the cull reads, in lower case. A type is here only when real
/// files of it were read through (docs/raw-support.md).
pub const EXTENSIONS: [&str; 12] = [
    "cr3", "cr2", "nef", "arw", "raf", "orf", "rw2", "rwl", "pef", "srw", "jpg", "jpeg",
];

fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

/// Whether the cull reads files of this name.
pub fn is_photo(path: &Path) -> bool {
    EXTENSIONS.contains(&extension(path).as_str())
}

/// Whether this is a RAW file the cull reads, whoever made the camera.
pub fn is_raw(path: &Path) -> bool {
    is_photo(path) && !matches!(extension(path).as_str(), "jpg" | "jpeg")
}

/// Whether this is a Canon RAW file: the kind whose focus point is read during
/// the scan, and the only kind Conrod may write into.
pub fn is_canon_raw(path: &Path) -> bool {
    matches!(extension(path).as_str(), "cr3" | "cr2")
}

pub struct Frame {
    pub path: PathBuf,
    /// The embedded full-size JPEG (or the file itself, for a JPEG).
    pub preview: Vec<u8>,
    /// EXIF orientation of the frame: 1 upright, 3 upside down, 6 and 8 on
    /// their side. The preview is stored in sensor order and ignores it.
    pub orientation: u16,
    /// In exiftool's names, so conrod-core's bursts logic reads them as-is.
    pub tags: Tags,
    /// Shutter, aperture, ISO and friends: what tells a bracket from a burst.
    pub exposure: Exposure,
    /// The Canon makernote's AF record: every point's area and the bitmaps
    /// saying which points the camera focused on, in the AF image's own
    /// pixels. Turn it into a box with [`Frame::af_area`].
    pub af: Option<CanonAf>,
    /// Another maker's focus point tags, for the same method.
    pub af_tags: Option<Value>,
}

/// A frame's exposure settings, as the keep-together finder needs them.
///
/// Every field is optional, because the files genuinely vary: an exported JPEG
/// may carry none of it, and no Canon body writes focus distance to standard
/// EXIF -- it lives in per-model makernote arrays (see [`Exposure::focus_distance`]).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Exposure {
    /// Shutter time in seconds.
    pub exposure_time: Option<f64>,
    pub f_number: Option<f64>,
    pub iso: Option<u32>,
    /// Exposure compensation in EV, as dialled in, not as metered. An
    /// auto-exposure bracket leaves it at 0 on every frame and moves the
    /// shutter instead, so it is no substitute for `exposure_time`.
    pub exposure_bias: Option<f64>,
    pub focal_length: Option<f64>,
    /// Focus distance in metres, from EXIF's SubjectDistance. Canon writes
    /// 0xFFFFFFFF there and puts FocusDistanceUpper/Lower in its makernote's
    /// model-specific ShotInfo and CameraSettings arrays, which rawler does not
    /// decode, so on a Canon body this is normally `None`.
    pub focus_distance: Option<f64>,
    /// True when the body flagged the frame as one shot of an auto-exposure
    /// bracket. Also a Canon makernote array field, so normally `None`; the set
    /// finder works from the exposures themselves instead of trusting it.
    pub aeb: Option<bool>,
    /// The sub-second part of the capture time, as text.
    pub subsec: Option<String>,
    /// The lens as the file names it (EXIF `LensModel`). Carried here as well
    /// as in the frame's tags, so an old album can backfill its lens column
    /// from [`exposure_meta`] without decoding a preview.
    pub lens: Option<String>,
    /// The body, as [`bursts::camera_of`] names it: what the seed pass groups
    /// by before any pixel is read.
    pub camera: Option<String>,
    /// When the shutter fired, as [`bursts::taken_at`] reads the same tags.
    pub taken: Option<f64>,
}

impl Exposure {
    /// Take `newer`'s values wherever it has them. The RAW reader is more
    /// trustworthy than the header walk, so it is applied second.
    fn overlay(&mut self, newer: Exposure) {
        macro_rules! take {
            ($($field:ident),*) => {$(
                if newer.$field.is_some() {
                    self.$field = newer.$field;
                }
            )*};
        }
        take!(
            exposure_time,
            f_number,
            iso,
            exposure_bias,
            focal_length,
            focus_distance,
            aeb,
            subsec,
            lens,
            camera,
            taken
        );
    }
}

/// A setting of zero or a non-finite value means "not recorded", not "zero".
fn recorded(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite() && *v > 0.0)
}

impl Frame {
    pub fn camera(&self, fallback: &str) -> String {
        bursts::camera_of(&self.tags, fallback)
    }

    pub fn taken(&self) -> Option<f64> {
        bursts::taken_at(&self.tags)
    }

    /// The camera's AF area as fractions of the upright frame, the same box
    /// [`crate::af::read`] gets from exiftool. `frame` is the upright frame's
    /// size, in the orientation this frame is displayed in.
    pub fn af_area(&self, frame: (u32, u32)) -> Option<AfArea> {
        area(&self.af, &self.af_tags, frame, self.orientation)
    }
}

/// The AF area of a frame's Canon record, or of another maker's tags.
fn area(
    canon: &Option<CanonAf>,
    tags: &Option<Value>,
    frame: (u32, u32),
    orientation: u16,
) -> Option<AfArea> {
    match canon {
        Some(record) => af::from_canon(record, frame, orientation),
        None => af::parse(tags.as_ref()?, frame, orientation),
    }
}

/// Only what the AF area needs, read from the file header: no preview, no
/// decode. A scan that already holds a [`Frame`] reads [`Frame::af`] instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfHeader {
    /// EXIF orientation, as in [`Frame::orientation`].
    pub orientation: u16,
    pub af: Option<CanonAf>,
    /// As in [`Frame::af_tags`].
    pub af_tags: Option<Value>,
}

impl AfHeader {
    /// As [`Frame::af_area`].
    pub fn area(&self, frame: (u32, u32)) -> Option<AfArea> {
        area(&self.af, &self.af_tags, frame, self.orientation)
    }
}

/// Orientation and the AF record of a RAW file, by reading the header alone (one
/// `moov` box for a CR3, the first 64 KB of a CR2).
pub fn af_header(path: &Path) -> Result<AfHeader> {
    let kind = Kind::of(path)?;
    let _turn = drive::turn(path);
    let mut file = open(path)?;
    let (header, af) = match kind {
        Kind::Cr3 => {
            let moov = cr3_moov(&mut file)?;
            (cmt1(&moov), cr3_af(&moov))
        }
        Kind::Cr2 => {
            let header = header_prefix(&mut file)?;
            let af = cr2_af(&header);
            (header, af)
        }
        Kind::Maker(_) => {
            let head = read_head(&mut file, kind)?;
            return Ok(AfHeader {
                orientation: orientation_of(&head.tiff),
                af: None,
                af_tags: head.af_tags(),
            });
        }
        Kind::Jpeg => return Err(format!("{}: a JPEG has no AF record", path.display())),
    };
    Ok(AfHeader {
        orientation: orientation_of(&header),
        af,
        af_tags: None,
    })
}

fn orientation_of(header: &[u8]) -> u16 {
    Tiff::new(header)
        .and_then(|t| t.first_ifd().map(|o| t.ifd(o)))
        .and_then(|ifd0| ifd0.get(&tiff::ORIENTATION).and_then(tiff::Value::first))
        .map_or(1, |o| o as u16)
}

pub type Result<T> = std::result::Result<T, String>;

fn open(path: &Path) -> Result<File> {
    File::open(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The file types the cull reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cr3,
    Cr2,
    /// A RAW file of another maker (see [`crate::makers`]).
    Maker(Layout),
    Jpeg,
}

impl Kind {
    fn of(path: &Path) -> Result<Kind> {
        match extension(path).as_str() {
            "cr3" => Ok(Kind::Cr3),
            "cr2" => Ok(Kind::Cr2),
            "jpg" | "jpeg" => Ok(Kind::Jpeg),
            other => Layout::of(other)
                .map(Kind::Maker)
                .ok_or_else(|| format!("{}: .{other} is not read yet", path.display())),
        }
    }
}

/// The parts of a file its metadata lives in, read once.
struct Head {
    kind: Kind,
    /// The TIFF the header walk reads: the first 64 KB of a CR2, a CR3's CMT1
    /// box, a JPEG's EXIF segment, the metadata of another maker's RAW.
    tiff: Vec<u8>,
    /// A CR3's moov box: its tracks and its AF record. Empty for the others.
    moov: Vec<u8>,
    /// What rawler decodes in place of the file, built from the ranges above;
    /// `None` when only the whole file will do.
    rawler: Option<Vec<u8>>,
    /// The JPEGs inside another maker's RAW, the largest first. Empty for the
    /// others.
    jpegs: Vec<Embedded>,
    /// The star of an embedded XMP packet (a JPEG's, or another maker's RAW's),
    /// when the packet says one. [`Head::rating`] prefers a valid EXIF star.
    xmp_rating: Option<i64>,
}

impl Head {
    fn jpeg(bytes: &[u8]) -> Head {
        Head {
            kind: Kind::Jpeg,
            tiff: jpeg_exif(bytes),
            moov: Vec::new(),
            rawler: None,
            jpegs: Vec::new(),
            // The full-image path never asks for a rating, so its XMP
            // packet is not parsed here; the scan path asks via `jpeg_head`.
            xmp_rating: None,
        }
    }

    fn size(&self) -> usize {
        self.tiff.len() + self.moov.len() + self.rawler.as_ref().map_or(0, Vec::len)
    }

    fn af(&self) -> Option<CanonAf> {
        match self.kind {
            Kind::Cr3 => cr3_af(&self.moov),
            Kind::Cr2 => cr2_af(&self.tiff),
            Kind::Maker(_) | Kind::Jpeg => None,
        }
    }

    fn af_tags(&self) -> Option<Value> {
        match self.kind {
            Kind::Maker(_) => makers::af_tags(&Tiff::new(&self.tiff)?),
            _ => None,
        }
    }

    fn rating(&self) -> Option<i64> {
        // A valid EXIF star keeps the priority it always had; the embedded
        // XMP star is read only when EXIF has none.
        rating_of(&self.tiff).or(self.xmp_rating)
    }

    /// The exposure settings, with rawler's reading laid over the header
    /// walk's for a RAW; `tags`, when offered, gets rawler's identity tags.
    fn exposure(&self, path: &Path, tags: Option<&mut Tags>) -> Exposure {
        let mut exposure = self.with_serial(exposure_from_tiff(&self.tiff));
        let bounded = match self.kind {
            // Everything a RAF knows about the photo is in its JPEG's EXIF.
            Kind::Jpeg | Kind::Maker(Layout::Fujifilm) => return exposure,
            Kind::Maker(Layout::Tiff) => Some(self.tiff.as_slice()),
            _ => self.rawler.as_deref(),
        };
        exposure.overlay(rawler_metadata(path, bounded, tags));
        exposure
    }

    /// The serial of another maker's body: its EXIF's, else its makernote's.
    fn serial(&self) -> Option<String> {
        if !matches!(self.kind, Kind::Maker(_)) {
            return None;
        }
        makers::serial(&Tiff::new(&self.tiff)?)
    }

    /// `exposure` with the body's serial in its camera, as [`read`]'s tags name
    /// it.
    fn with_serial(&self, mut exposure: Exposure) -> Exposure {
        if let Some(serial) = self.serial() {
            exposure.camera = Some(match exposure.camera {
                Some(model) => format!("{model} {serial}"),
                None => serial,
            });
        }
        exposure
    }
}

/// A file's size and modification time: what tells a kept header from a stale
/// one.
type Stamp = (u64, Option<SystemTime>);

fn stamp(file: &File) -> Result<Stamp> {
    let meta = file.metadata().map_err(|e| e.to_string())?;
    Ok((meta.len(), meta.modified().ok()))
}

/// The header of every file the seed pass read on a slow drive, for the cull's
/// [`read`] of the same file a moment later: a few hundred KB a frame that the
/// drive does not have to find again. Each is taken (and dropped) when read.
struct Kept {
    bytes: usize,
    heads: BTreeMap<PathBuf, (Stamp, Head)>,
}

/// The most the kept headers hold; past it the rest are read again.
const KEEP_BUDGET: usize = 256 * 1024 * 1024;

static KEPT: Mutex<Kept> = Mutex::new(Kept {
    bytes: 0,
    heads: BTreeMap::new(),
});

fn kept() -> MutexGuard<'static, Kept> {
    KEPT.lock().unwrap_or_else(PoisonError::into_inner)
}

fn keep(path: &Path, stamp: Stamp, head: Head) {
    let mut kept = kept();
    let size = head.size();
    if kept.bytes + size > KEEP_BUDGET {
        return;
    }
    kept.bytes += size;
    if let Some((_, old)) = kept.heads.insert(path.to_path_buf(), (stamp, head)) {
        kept.bytes -= old.size();
    }
}

fn take_kept(path: &Path, stamp: Stamp) -> Option<Head> {
    let mut kept = kept();
    let (was, head) = kept.heads.remove(path)?;
    kept.bytes -= head.size();
    (was == stamp).then_some(head)
}

/// Drop every kept header under `folder`: its gentle scan is over.
pub(crate) fn forget_kept(folder: &Path) {
    let mut kept = kept();
    kept.heads.retain(|path, _| !path.starts_with(folder));
    kept.bytes = kept.heads.values().map(|(_, head)| head.size()).sum();
}

pub fn read(path: &Path) -> Result<Frame> {
    let kind = Kind::of(path)?;
    let turn = drive::turn(path);
    let mut file = open(path)?;
    let (preview, head) = match kind {
        Kind::Jpeg => {
            let mut all = Vec::new();
            file.read_to_end(&mut all).map_err(|e| e.to_string())?;
            let head = Head::jpeg(&all);
            (all, head)
        }
        Kind::Cr2 => {
            let stamp = stamp(&file)?;
            let head = match turn.as_ref().and_then(|_| take_kept(path, stamp)) {
                Some(head) => head,
                None => cr2_head(&mut file, stamp.0)?,
            };
            (cr2_preview(&mut file, &head.tiff)?, head)
        }
        Kind::Cr3 => {
            let stamp = stamp(&file)?;
            match turn.as_ref().and_then(|_| take_kept(path, stamp)) {
                Some(head) => (cr3_preview(&mut file, &head.moov, stamp.0)?, head),
                None => {
                    // The preview sits near the start and the timed metadata
                    // at the end: read them in that order.
                    let lead = cr3_lead(&mut file, stamp.0)?;
                    let preview = cr3_preview(&mut file, &lead.moov, stamp.0)?;
                    (preview, cr3_head(&mut file, lead))
                }
            }
        }
        Kind::Maker(layout) => {
            let stamp = stamp(&file)?;
            let head = match turn.as_ref().and_then(|_| take_kept(path, stamp)) {
                Some(head) => head,
                None => maker_head(&mut file, layout, stamp.0)
                    .map_err(|e| format!("{}: {e}", path.display()))?,
            };
            let jpeg = makers::full(&head.jpegs).map_err(|e| format!("{}: {e}", path.display()))?;
            (read_embedded(&mut file, &head, jpeg)?, head)
        }
    };
    // Everything below works from memory: the next file can be read meanwhile.
    drop(turn);
    if !preview.starts_with(&[0xFF, 0xD8]) {
        return Err(format!("{}: no JPEG preview found", path.display()));
    }

    let mut tags = Tags::new();
    tags.insert(
        "SourceFile".into(),
        Value::String(path.display().to_string()),
    );
    let mut orientation = 1;
    if let Some(t) = Tiff::new(&head.tiff) {
        let ifd0 = t.first_ifd().map(|o| t.ifd(o)).unwrap_or_default();
        if let Some(model) = ifd0.get(&tiff::MODEL).and_then(tiff::Value::text) {
            tags.insert("Model".into(), Value::String(model.to_string()));
        }
        orientation = ifd0
            .get(&tiff::ORIENTATION)
            .and_then(tiff::Value::first)
            .map_or(1, |o| o as u16);
        // A JPEG carries its own EXIF; for RAW the richer source is below.
        if let Some(exif) = ifd0.get(&tiff::EXIF_IFD).and_then(tiff::Value::first) {
            let exif = t.ifd(exif as usize);
            for (tag, name) in [
                (tiff::DATE_TIME_ORIGINAL, "DateTimeOriginal"),
                (tiff::DATE_TIME_DIGITIZED, "DateTimeDigitized"),
                (tiff::SUB_SEC_TIME_ORIGINAL, "SubSecTimeOriginal"),
                (tiff::SUB_SEC_TIME, "SubSecTime"),
                (tiff::SUB_SEC_TIME_DIGITIZED, "SubSecTimeDigitized"),
                (tiff::BODY_SERIAL_NUMBER, "SerialNumber"),
                (tiff::LENS_MODEL, "LensModel"),
            ] {
                if let Some(v) = exif.get(&tag).and_then(tiff::Value::text) {
                    tags.insert(name.into(), Value::String(v.to_string()));
                }
            }
        }
        if !tags.contains_key("DateTimeOriginal") {
            if let Some(dt) = ifd0.get(&tiff::DATE_TIME).and_then(tiff::Value::text) {
                tags.insert("DateTimeOriginal".into(), Value::String(dt.to_string()));
            }
        }
    }
    if !tags.contains_key("SerialNumber") {
        if let Some(serial) = head.serial() {
            tags.insert("SerialNumber".into(), Value::String(serial));
        }
    }
    let exposure = head.exposure(path, Some(&mut tags));
    Ok(Frame {
        path: path.to_path_buf(),
        preview,
        orientation,
        tags,
        exposure,
        af: head.af(),
        af_tags: head.af_tags(),
    })
}

/// A photo before it is in the library: a picture of it to look at.
pub struct Look {
    /// In sensor order, as [`Frame::preview`] is.
    pub jpeg: Vec<u8>,
    pub orientation: u16,
}

/// The JPEG a file carries for looking at, the smallest that fills a wall's
/// tile or half a screen. For a CR3 that is one read of its first few hundred
/// KB; a CR2 has only the full size, and a JPEG is itself.
pub fn look(path: &Path) -> Result<Look> {
    let kind = Kind::of(path)?;
    let turn = drive::turn(path);
    let mut file = open(path)?;
    let (jpeg, header) = match kind {
        Kind::Cr3 => cr3_look(&mut file)?,
        Kind::Cr2 => {
            let header = header_prefix(&mut file)?;
            (cr2_preview(&mut file, &header)?, header)
        }
        Kind::Maker(_) => {
            let head = read_head(&mut file, kind)?;
            let jpeg = makers::small(&head.jpegs)
                .ok_or_else(|| format!("{}: no JPEG preview found", path.display()))?;
            (read_embedded(&mut file, &head, jpeg)?, head.tiff)
        }
        Kind::Jpeg => {
            let mut all = Vec::new();
            file.read_to_end(&mut all).map_err(|e| e.to_string())?;
            let header = jpeg_exif(&all);
            (all, header)
        }
    };
    drop(turn);
    if !jpeg.starts_with(&[0xFF, 0xD8]) {
        return Err(format!("{}: no JPEG preview found", path.display()));
    }
    Ok(Look {
        jpeg,
        orientation: orientation_of(&header),
    })
}

/// Only the exposure settings and the lens, read from the same header the
/// preview walk touches: no decode and no image data, so it is cheap enough to
/// call across a whole scan (or a backfill of an old album).
pub fn exposure_meta(path: &Path) -> Result<Exposure> {
    let kind = Kind::of(path)?;
    let head = {
        let _turn = drive::turn(path);
        read_head(&mut open(path)?, kind)?
    };
    Ok(head.exposure(path, None))
}

/// What the seed pass keeps of a file.
#[derive(Debug, Clone, PartialEq)]
pub struct Scanned {
    pub exposure: Exposure,
    /// The star the file already carries, as [`file_rating`] reads it; `None`
    /// as well when no rating was asked for.
    pub rating: Option<i64>,
    /// The file's size in bytes.
    pub len: u64,
}

/// [`exposure_meta`], [`file_rating`] and the file's size from one open and
/// one read of its header. The rating is read only when `sidecars` is given:
/// the XMP files beside the album's frames, listed once per folder. On a slow
/// drive the header is kept for the [`read`] that follows, so the cull does
/// not have to read it again.
pub fn scan_header(path: &Path, sidecars: Option<&Sidecars>) -> Result<Scanned> {
    let kind = Kind::of(path)?;
    let turn = drive::turn(path);
    let mut file = open(path)?;
    let stamp = stamp(&file)?;
    let head = read_head(&mut file, kind)?;
    let rating = sidecars.and_then(|s| s.rating(path).unwrap_or_else(|| head.rating()));
    let gentle = turn.is_some();
    drop(turn);
    let exposure = head.exposure(path, None);
    if gentle && kind != Kind::Jpeg {
        keep(path, stamp, head);
    }
    Ok(Scanned {
        exposure,
        rating,
        len: stamp.0,
    })
}

/// The header of a file of `kind`, as [`exposure_meta`] reads it.
fn read_head(file: &mut File, kind: Kind) -> Result<Head> {
    let len = file_len(file)?;
    match kind {
        Kind::Cr3 => {
            let lead = cr3_lead(file, len)?;
            Ok(cr3_head(file, lead))
        }
        Kind::Cr2 => cr2_head(file, len),
        Kind::Maker(layout) => maker_head(file, layout, len),
        // The TIFF inside the JPEG's APP1 segment is what the EXIF walk wants,
        // and its XMP APP1 segment what the rating fallback wants. Walking
        // the segments finds both wherever they sit before the scan data,
        // past the first 64 KB a flat prefix would stop at.
        Kind::Jpeg => {
            let mut buffered = BufReader::new(file);
            jpeg_head(&mut buffered, true)
        }
    }
}

fn file_len(file: &File) -> Result<u64> {
    Ok(file.metadata().map_err(|e| e.to_string())?.len())
}

/// The star rating (1 to 5) a file already carries: its sidecar XMP's
/// `xmp:Rating` first (what Lightroom and Bridge write beside a RAW), then a
/// valid EXIF `Rating` of its own header, then (a JPEG, or a RAW of a maker
/// other than Canon) the `xmp:Rating` of the XMP packet embedded in it. An XMP packet may be
/// UTF-8 or BOM-marked UTF-16. Zero is "unrated" in each
/// and a reject (-1) is not a star, so each reads as `None`. A file that
/// cannot be read has no rating either: this never fails a scan.
pub fn file_rating(path: &Path) -> Option<i64> {
    sidecar_rating(path).unwrap_or_else(|| embedded_rating(path))
}

/// XMP packet bytes as text: UTF-8 as it stands, or BOM-marked UTF-16
/// decoded. Unmarked UTF-16, odd-length UTF-16 and unpaired surrogates
/// are not text here.
fn xmp_text(bytes: &[u8]) -> Option<std::borrow::Cow<'_, str>> {
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        utf16_text(rest, true).map(std::borrow::Cow::Owned)
    } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        utf16_text(rest, false).map(std::borrow::Cow::Owned)
    } else {
        std::str::from_utf8(bytes)
            .ok()
            .map(std::borrow::Cow::Borrowed)
    }
}

fn utf16_text(bytes: &[u8], little_endian: bool) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    String::from_utf16(&units).ok()
}

/// The rating of `path`'s sidecar, by trying to open it: `Some` when there is
/// one (holding its rating, if it has one), `None` when there is none.
fn sidecar_rating(path: &Path) -> Option<Option<i64>> {
    for ext in ["xmp", "XMP"] {
        if let Ok(bytes) = std::fs::read(path.with_extension(ext)) {
            if let Some(text) = xmp_text(&bytes) {
                return Some(xmp_rating(&text));
            }
        }
    }
    None
}

/// The XMP sidecars in the folders of a set of files, from one listing of each
/// folder instead of two opens per file.
#[derive(Debug, Default)]
pub struct Sidecars {
    /// Each folder's `.xmp` names; `None` when the folder could not be listed.
    folders: HashMap<PathBuf, Option<HashSet<OsString>>>,
}

impl Sidecars {
    pub fn list<'a>(paths: impl IntoIterator<Item = &'a Path>) -> Sidecars {
        let mut folders: HashMap<PathBuf, Option<HashSet<OsString>>> = HashMap::new();
        for path in paths {
            let Some(dir) = path.parent() else {
                continue;
            };
            if folders.contains_key(dir) {
                continue;
            }
            let names = std::fs::read_dir(dir).ok().map(|entries| {
                entries
                    .filter_map(|entry| Some(entry.ok()?.file_name()))
                    .filter(|name| {
                        Path::new(name)
                            .extension()
                            .is_some_and(|ext| ext.eq_ignore_ascii_case("xmp"))
                    })
                    .collect()
            });
            folders.insert(dir.to_path_buf(), names);
        }
        Sidecars { folders }
    }

    /// As [`sidecar_rating`], answered from the listing where it can be.
    fn rating(&self, path: &Path) -> Option<Option<i64>> {
        let listed = path
            .parent()
            .and_then(|dir| self.folders.get(dir))
            .and_then(Option::as_ref);
        let Some(listed) = listed else {
            return sidecar_rating(path);
        };
        for ext in ["xmp", "XMP"] {
            let sidecar = path.with_extension(ext);
            if sidecar
                .file_name()
                .is_some_and(|name| listed.contains(name))
            {
                if let Ok(bytes) = std::fs::read(&sidecar) {
                    if let Some(text) = xmp_text(&bytes) {
                        return Some(xmp_rating(&text));
                    }
                }
            }
        }
        // A sidecar named in another case is found by the drive itself when it
        // ignores case, as opening it always did; ask it the same way.
        let wanted = path.with_extension("xmp");
        let wanted = wanted.file_name()?.to_string_lossy().to_lowercase();
        if listed
            .iter()
            .any(|name| name.to_string_lossy().to_lowercase() == wanted)
        {
            return sidecar_rating(path);
        }
        None
    }
}

/// `xmp:Rating` from an XMP packet, as an attribute or as an element.
fn xmp_rating(text: &str) -> Option<i64> {
    text.match_indices("xmp:Rating").find_map(|(at, name)| {
        let rest = text[at + name.len()..].trim_start();
        let rest = rest
            .strip_prefix('=')
            .or_else(|| rest.strip_prefix('>'))?
            .trim_start_matches(['"', '\'', ' ']);
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok().filter(|r| (1..=5).contains(r))
    })
}

/// The star the file's own header carries: the EXIF `Rating` tag, and for a
/// JPEG (when EXIF has no valid star) its embedded XMP packet's `xmp:Rating`.
pub(crate) fn embedded_rating(path: &Path) -> Option<i64> {
    let kind = Kind::of(path).ok()?;
    let _turn = drive::turn(path);
    let mut file = File::open(path).ok()?;
    match kind {
        Kind::Cr3 => rating_of(&cr3_header(&mut file).ok()?),
        Kind::Cr2 => rating_of(&header_prefix(&mut file).ok()?),
        Kind::Maker(_) => read_head(&mut file, kind).ok()?.rating(),
        Kind::Jpeg => jpeg_head(&mut BufReader::new(&mut file), true)
            .ok()
            .and_then(|head| head.rating()),
    }
}

/// The EXIF `Rating` of a header TIFF, when it is a star.
fn rating_of(header: &[u8]) -> Option<i64> {
    let t = Tiff::new(header)?;
    let ifd0 = t.first_ifd().map(|o| t.ifd(o))?;
    ifd0.get(&tiff::RATING)
        .and_then(tiff::Value::first)
        .map(|r| r as i64)
        .filter(|r| (1..=5).contains(r))
}

/// How much of a file's start the header walk reads: a CR2's IFD0 and the
/// strings it points at sit inside it. (A JPEG's APP1 segments are walked
/// by header instead, so one past this prefix is still found.)
const PREFIX: u64 = 65_536;

/// The first 64 KB of the file: IFD0 and the strings it points at sit inside.
fn header_prefix(file: &mut File) -> Result<Vec<u8>> {
    let len = file_len(file)?;
    read_at(file, 0, len.min(PREFIX) as usize)
}

/// Shutter, aperture, ISO and the rest from the EXIF IFD of a TIFF header --
/// a CR2's IFD0, a CR3's CMT1 box, or a JPEG's APP1 segment.
fn exposure_from_tiff(header: &[u8]) -> Exposure {
    let mut out = Exposure::default();
    let Some(t) = Tiff::new(header) else {
        return out;
    };
    let Some(ifd0) = t.first_ifd().map(|o| t.ifd(o)) else {
        return out;
    };
    let Some(exif) = ifd0
        .get(&tiff::EXIF_IFD)
        .and_then(tiff::Value::first)
        .map(|o| t.ifd(o as usize))
    else {
        return out;
    };
    out.exposure_time = recorded(exif.get(&tiff::EXPOSURE_TIME).and_then(tiff::Value::ratio));
    out.f_number = recorded(exif.get(&tiff::FNUMBER).and_then(tiff::Value::ratio));
    out.iso = exif
        .get(&tiff::ISO)
        .and_then(tiff::Value::first)
        .filter(|v| *v > 0)
        .map(|v| v as u32);
    out.exposure_bias = exif
        .get(&tiff::EXPOSURE_BIAS)
        .and_then(tiff::Value::ratio)
        .filter(|v| v.is_finite());
    out.focal_length = recorded(exif.get(&tiff::FOCAL_LENGTH).and_then(tiff::Value::ratio));
    // 0 metres is a macro reading, but 65535 is the "unknown" sentinel.
    out.focus_distance = recorded(
        exif.get(&tiff::SUBJECT_DISTANCE)
            .and_then(tiff::Value::ratio),
    )
    .filter(|v| *v < 10_000.0);
    out.subsec = exif
        .get(&tiff::SUB_SEC_TIME_ORIGINAL)
        .and_then(tiff::Value::text)
        .map(str::to_string);
    out.lens = exif
        .get(&tiff::LENS_MODEL)
        .and_then(tiff::Value::text)
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    // The same identity tags the preview reader offers, from the header alone:
    // the seed pass groups frames before any pixel is decoded.
    let mut tags = Tags::new();
    if let Some(model) = ifd0.get(&tiff::MODEL).and_then(tiff::Value::text) {
        tags.insert("Model".into(), Value::String(model.trim().to_string()));
    }
    for tag in [
        tiff::DATE_TIME_ORIGINAL,
        tiff::DATE_TIME_DIGITIZED,
        tiff::DATE_TIME,
    ] {
        if let Some(stamp) = exif
            .get(&tag)
            .or_else(|| (tag == tiff::DATE_TIME).then(|| ifd0.get(&tag)).flatten())
            .and_then(tiff::Value::text)
        {
            let name = if tag == tiff::DATE_TIME_ORIGINAL {
                "DateTimeOriginal"
            } else {
                "DateTime"
            };
            tags.insert(name.into(), Value::String(stamp.trim().to_string()));
        }
    }
    if let Some(sub) = &out.subsec {
        tags.insert("SubSecTimeOriginal".into(), Value::String(sub.clone()));
    }
    out.camera = Some(bursts::camera_of(&tags, "")).filter(|camera| !camera.is_empty());
    out.taken = bursts::taken_at(&tags);
    out
}

/// Everything rawler decodes: the identity tags when a `tags` map is offered,
/// and the exposure settings either way. One decode, whichever the caller
/// needs, from `bounded` (the stand-in built from the header) when given.
fn rawler_metadata(path: &Path, bounded: Option<&[u8]>, tags: Option<&mut Tags>) -> Exposure {
    let mut out = Exposure::default();
    let Some(exif) = rawler_exif(path, bounded) else {
        return out;
    };
    let mut identity = Tags::new();
    for (name, value) in [
        ("SerialNumber", exif.serial_number.clone()),
        ("DateTimeOriginal", exif.date_time_original.clone()),
        ("SubSecTimeOriginal", exif.sub_sec_time_original.clone()),
        ("LensModel", exif.lens_model.clone()),
    ] {
        if let Some(v) = value {
            let v = v.trim_end_matches('\0').trim().to_string();
            if !v.is_empty() {
                identity.insert(name.into(), Value::String(v));
            }
        }
    }
    if let Some(tags) = tags {
        tags.extend(identity.clone());
    }
    out.camera = Some(bursts::camera_of(&identity, "")).filter(|camera| !camera.is_empty());
    out.taken = bursts::taken_at(&identity);
    let ratio = |r: Option<rawler::formats::tiff::Rational>| {
        r.and_then(|r| (r.d != 0).then(|| f64::from(r.n) / f64::from(r.d)))
    };
    out.exposure_time = recorded(ratio(exif.exposure_time));
    out.f_number = recorded(ratio(exif.fnumber));
    out.iso = exif
        .iso_speed_ratings
        .map(u32::from)
        .or(exif.iso_speed)
        .filter(|v| *v > 0);
    out.exposure_bias = exif.exposure_bias.and_then(|r| {
        (r.d != 0)
            .then(|| f64::from(r.n) / f64::from(r.d))
            .filter(|v| v.is_finite())
    });
    out.focal_length = recorded(ratio(exif.focal_length));
    out.focus_distance = recorded(ratio(exif.subject_distance)).filter(|v| *v < 10_000.0);
    out.subsec = exif
        .sub_sec_time_original
        .map(|s| s.trim_end_matches('\0').trim().to_string())
        .filter(|s| !s.is_empty());
    out.lens = exif
        .lens_model
        .map(|s| s.trim_end_matches('\0').trim().to_string())
        .filter(|s| !s.is_empty());
    out
}

/// rawler's EXIF for the file at `path`: from `bounded` when rawler can read
/// it there, else from the whole file, as it always was. A body rawler does
/// not support is not helped by more bytes and is not read again.
fn rawler_exif(path: &Path, bounded: Option<&[u8]>) -> Option<rawler::exif::Exif> {
    if let Some(bytes) = bounded {
        let source = RawSource::new_from_slice(bytes).with_path(path);
        // A stand-in rawler did not expect must cost a full read, not a scan.
        match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| rawler_decode(&source))) {
            Ok(Ok(exif)) => return Some(exif),
            Ok(Err(true)) => return None,
            _ => {}
        }
    }
    let _turn = drive::turn(path);
    let source = RawSource::new(path).ok()?;
    rawler_decode(&source).ok()
}

/// One rawler metadata decode; `Err(true)` when rawler does not know the body.
fn rawler_decode(source: &RawSource) -> std::result::Result<rawler::exif::Exif, bool> {
    let decoder = rawler::get_decoder(source)
        .map_err(|e| matches!(e, rawler::RawlerError::Unsupported { .. }))?;
    decoder
        .raw_metadata(source, &rawler::decoders::RawDecodeParams::default())
        .map(|meta| meta.exif)
        .map_err(|_| false)
}

/// `len` bytes at `offset`, in one read. The range is checked against the
/// file first, so a size read out of a damaged header cannot ask for a huge
/// allocation.
pub(crate) fn read_at(file: &mut File, offset: u64, len: usize) -> Result<Vec<u8>> {
    let file_len = file_len(file)?;
    if !offset
        .checked_add(len as u64)
        .is_some_and(|end| end <= file_len)
    {
        return Err(format!(
            "{len} bytes at {offset} run past the end of the {file_len}-byte file"
        ));
    }
    let mut buf = vec![0u8; len];
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    file.read_exact(&mut buf).map_err(|e| e.to_string())?;
    Ok(buf)
}

// --- CR2: a TIFF whose first IFD is the full-size JPEG --------------------------

/// The furthest into a CR2 its metadata is looked for. The IFDs, the EXIF
/// block and the makernote sit before the first image, well inside this.
const CR2_META_MAX: u64 = 4 * 1024 * 1024;

/// The Canon makernote's AF record in a CR2's header: the makernote is a blob
/// in the EXIF IFD whose own IFD uses the file's offsets.
fn cr2_af(header: &[u8]) -> Option<CanonAf> {
    let t = Tiff::new(header)?;
    let ifd0 = t.ifd(t.first_ifd()?);
    let exif = usize::try_from(ifd0.get(&tiff::EXIF_IFD)?.first()?).ok()?;
    let (makernote, _) = t.entry_span(exif, tiff::MAKER_NOTE)?;
    canon_af::from_makernote(&t, makernote)
}

/// A CR2's header: its first 64 KB for the header walk, and for rawler the
/// whole run of metadata before the first image, when it all fits there.
fn cr2_head(file: &mut File, len: u64) -> Result<Head> {
    let prefix = read_at(file, 0, len.min(PREFIX) as usize)?;
    let rawler = cr2_meta_end(&prefix, len).and_then(|end| {
        let mut region = prefix.clone();
        let have = region.len() as u64;
        if end > have {
            region.extend_from_slice(&read_at(file, have, (end - have) as usize).ok()?);
        }
        cr2_meta_fits(&region).then_some(region)
    });
    Ok(Head {
        kind: Kind::Cr2,
        tiff: prefix,
        moov: Vec::new(),
        rawler,
        jpegs: Vec::new(),
        xmp_rating: None,
    })
}

/// Where a CR2's metadata ends at the latest: the full-size JPEG's offset, the
/// first image data in the file. At least the whole `prefix`.
fn cr2_meta_end(prefix: &[u8], len: u64) -> Option<u64> {
    let t = Tiff::new(prefix)?;
    let ifd0 = t.ifd(t.first_ifd()?);
    let image = ifd0
        .get(&tiff::STRIP_OFFSETS)
        .and_then(tiff::Value::first)?;
    (16..=CR2_META_MAX.min(len))
        .contains(&image)
        .then_some(image.max(prefix.len() as u64))
}

/// Whether every IFD rawler walks lies inside `region`: the chain from IFD0,
/// the RAW IFD a CR2's own header points at, the EXIF and GPS IFDs and the
/// makernote. When one does not, rawler is handed the whole file instead.
fn cr2_meta_fits(region: &[u8]) -> bool {
    let Some(t) = Tiff::new(region) else {
        return false;
    };
    let inside = |ifd: usize| t.next_ifd(ifd).is_some();
    let mut chain = Vec::new();
    let mut next = t.first_ifd();
    while let Some(ifd) = next.filter(|&ifd| ifd != 0) {
        if chain.len() >= 8 || !inside(ifd) {
            return false;
        }
        chain.push(ifd);
        next = t.next_ifd(ifd);
    }
    let Some(&ifd0) = chain.first() else {
        return false;
    };
    // "CR" at byte 8, then the RAW IFD's offset at byte 12.
    if region.get(8..10) == Some(b"CR".as_slice())
        && t.long_at(12)
            .is_some_and(|raw| raw != 0 && !inside(raw as usize))
    {
        return false;
    }
    let pointer = |ifd: usize, tag: u16| {
        t.ifd(ifd)
            .get(&tag)
            .and_then(tiff::Value::first)
            .map(|offset| offset as usize)
    };
    const GPS_IFD: u16 = 0x8825;
    if pointer(ifd0, GPS_IFD).is_some_and(|gps| !inside(gps)) {
        return false;
    }
    let Some(exif) = pointer(ifd0, tiff::EXIF_IFD) else {
        return true;
    };
    if !inside(exif) {
        return false;
    }
    if !t.has_entry(exif, tiff::MAKER_NOTE) {
        return true;
    }
    t.entry_span(exif, tiff::MAKER_NOTE)
        .is_some_and(|(makernote, _)| inside(makernote))
}

/// The full-size JPEG of a CR2, from where its header says it is.
fn cr2_preview(file: &mut File, header: &[u8]) -> Result<Vec<u8>> {
    let t = Tiff::new(header).ok_or("CR2: not a TIFF")?;
    let ifd0 = t.ifd(t.first_ifd().ok_or("CR2: no IFD")?);
    let offset = ifd0
        .get(&tiff::STRIP_OFFSETS)
        .and_then(tiff::Value::first)
        .ok_or("CR2: no preview offset")?;
    let size = ifd0
        .get(&tiff::STRIP_BYTE_COUNTS)
        .and_then(tiff::Value::first)
        .ok_or("CR2: no preview size")?;
    let size = usize::try_from(size).map_err(|_| "CR2: preview size out of range")?;
    read_at(file, offset, size)
}

// --- CR3: ISO base media, previews as track samples -----------------------------

/// Child boxes of `buf`: (type, body). A `uuid` box's body starts after its
/// 16-byte user type.
fn boxes(buf: &[u8]) -> Vec<([u8; 4], &[u8])> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while buf.len() - at >= 8 {
        let left = buf.len() - at;
        let size32 = u32::from_be_bytes(buf[at..at + 4].try_into().unwrap());
        let kind: [u8; 4] = buf[at + 4..at + 8].try_into().unwrap();
        let (header, size) = match size32 {
            0 => (8, left as u64),
            1 if left >= 16 => (
                16,
                u64::from_be_bytes(buf[at + 8..at + 16].try_into().unwrap()),
            ),
            n => (8, u64::from(n)),
        };
        // Sizes come from the file: compare before converting or adding.
        if size < header || size > left as u64 {
            break;
        }
        let size = size as usize;
        let skip = if &kind == b"uuid" { 16 } else { 0 };
        let body = buf
            .get(at + header as usize + skip..at + size)
            .unwrap_or(&[]);
        out.push((kind, body));
        at += size;
    }
    out
}

fn child<'a>(buf: &'a [u8], kind: &[u8; 4]) -> Option<&'a [u8]> {
    boxes(buf)
        .into_iter()
        .find(|(k, _)| k == kind)
        .map(|(_, b)| b)
}

/// A track's sample table.
fn sample_table(trak: &[u8]) -> Option<&[u8]> {
    child(child(child(trak, b"mdia")?, b"minf")?, b"stbl")
}

/// The size of a sample table's first sample.
fn first_size(stbl: &[u8]) -> Option<u64> {
    let stsz = child(stbl, b"stsz")?;
    let fixed = u32::from_be_bytes(stsz.get(4..8)?.try_into().ok()?);
    let size = if fixed != 0 {
        fixed
    } else {
        u32::from_be_bytes(stsz.get(12..16)?.try_into().ok()?)
    };
    Some(u64::from(size))
}

/// The first sample of a track: (file offset, size).
fn first_sample(trak: &[u8]) -> Option<(u64, u64)> {
    let stbl = sample_table(trak)?;
    let size = first_size(stbl)?;
    let offset = if let Some(co64) = child(stbl, b"co64") {
        u64::from_be_bytes(co64.get(8..16)?.try_into().ok()?)
    } else {
        u64::from(u32::from_be_bytes(
            child(stbl, b"stco")?.get(8..12)?.try_into().ok()?,
        ))
    };
    Some((offset, size))
}

/// The most of a moov box that is read; real ones are tens of KB.
const MAX_MOOV: u64 = 64 * 1024 * 1024;

/// How much of a CR3's start is read in one go: ftyp and moov together are
/// tens of KB, so one read nearly always holds both.
const CR3_LEAD: u64 = 256 * 1024;

/// The start of a CR3: its moov box, and the bytes before moov's body (ftyp
/// and moov's own box header) when the first read held them all.
struct Cr3Lead {
    before: Option<Vec<u8>>,
    moov: Vec<u8>,
}

/// Read a CR3's start in one go and find moov in it, walking the top level by
/// box headers alone; a moov larger than the first read is read on its own.
fn cr3_lead(file: &mut File, len: u64) -> Result<Cr3Lead> {
    let first = read_at(file, 0, len.min(CR3_LEAD) as usize)?;
    let mut at = 0u64;
    loop {
        let left = len.saturating_sub(at);
        if left < 8 {
            return Err("CR3: no moov box".into());
        }
        let want = left.min(16) as usize;
        let head = match first.get(at as usize..).and_then(|rest| rest.get(..want)) {
            Some(head) => head.to_vec(),
            None => read_at(file, at, want)?,
        };
        let size32 = u32::from_be_bytes(head[0..4].try_into().unwrap());
        let (header, size) = match size32 {
            0 => (8, left),
            1 => {
                let wide = head.get(8..16).ok_or("CR3: truncated box header")?;
                (16, u64::from_be_bytes(wide.try_into().unwrap()))
            }
            n => (8, u64::from(n)),
        };
        if size < header {
            return Err("CR3: malformed box".into());
        }
        if size > left {
            return Err("CR3: box runs past the end of the file".into());
        }
        if &head[4..8] == b"moov" {
            let body = size - header;
            if body > MAX_MOOV {
                return Err(format!("CR3: moov box is {body} bytes, too large to read"));
            }
            let (start, end) = ((at + header) as usize, (at + size) as usize);
            let moov = match first.get(start..end) {
                Some(moov) => moov.to_vec(),
                None => read_at(file, at + header, body as usize)?,
            };
            return Ok(Cr3Lead {
                before: first.get(..start).map(<[u8]>::to_vec),
                moov,
            });
        }
        at += size;
    }
}

/// The moov box, read whole: it holds every track's sample table and the EXIF
/// blocks, and is tens of KB rather than the file's megabytes.
fn cr3_moov(file: &mut File) -> Result<Vec<u8>> {
    let len = file_len(file)?;
    Ok(cr3_lead(file, len)?.moov)
}

/// Canon's metadata lives in a uuid box inside moov; CMT1 is IFD0.
fn cmt1(moov: &[u8]) -> Vec<u8> {
    let mut header = Vec::new();
    for (kind, body) in boxes(moov) {
        if &kind == b"uuid" {
            if let Some(cmt1) = child(body, b"CMT1") {
                header = cmt1.to_vec();
            }
        }
    }
    header
}

/// The Canon AF record in a CR3: CMT3 is a TIFF of its own, whose first IFD is
/// the Canon makernote.
fn cr3_af(moov: &[u8]) -> Option<CanonAf> {
    let cmt3 = boxes(moov)
        .into_iter()
        .filter(|(kind, _)| kind == b"uuid")
        .find_map(|(_, body)| child(body, b"CMT3"))?;
    let t = Tiff::new(cmt3)?;
    canon_af::from_makernote(&t, t.first_ifd()?)
}

/// The CR3's CMT1 box: Canon's IFD0, carrying the EXIF fields and pointers.
fn cr3_header(file: &mut File) -> Result<Vec<u8>> {
    Ok(cmt1(&cr3_moov(file)?))
}

/// The largest the CTMD sample is believed to be; real ones are a few KB.
const MAX_CTMD: u64 = 4 * 1024 * 1024;

/// Canon's timed metadata (CTMD) track, which rawler reads for the lens: where
/// in `moov` its 64-bit chunk offset sits, and its first sample's (offset,
/// size) in the file. rawler takes the first track whose sample description
/// is a CTMD box, and reads only a `co64` offset; so does this.
fn ctmd_sample(moov: &[u8]) -> Option<(usize, u64, u64)> {
    let stbl = boxes(moov)
        .into_iter()
        .filter(|(kind, _)| kind == b"trak")
        .filter_map(|(_, trak)| sample_table(trak))
        .find(|stbl| {
            child(stbl, b"stsd")
                .and_then(|stsd| stsd.get(8..))
                .is_some_and(|entries| boxes(entries).iter().any(|(kind, _)| kind == b"CTMD"))
        })?;
    let entry = child(stbl, b"co64")?.get(8..16)?;
    let offset = u64::from_be_bytes(entry.try_into().ok()?);
    // `entry` is a slice of `moov`: its distance from the start is its place.
    let at = entry.as_ptr() as usize - moov.as_ptr() as usize;
    Some((at, offset, first_size(stbl)?))
}

/// A CR3's header with the CTMD sample rawler wants, read from the file.
fn cr3_head(file: &mut File, lead: Cr3Lead) -> Head {
    let ctmd = ctmd_sample(&lead.moov)
        .filter(|&(_, _, size)| size <= MAX_CTMD)
        .and_then(|(at, offset, size)| Some((at, read_at(file, offset, size as usize).ok()?)));
    let rawler = lead
        .before
        .as_deref()
        .map(|before| cr3_stand_in(before, &lead.moov, ctmd.as_ref()));
    Head {
        kind: Kind::Cr3,
        tiff: cmt1(&lead.moov),
        moov: lead.moov,
        rawler,
        jpegs: Vec::new(),
        xmp_rating: None,
    }
}

/// A CR3 as rawler's metadata decode needs it, in a few hundred KB instead of
/// the file: the file's own ftyp and moov, then an mdat holding only the CTMD
/// sample, with the CTMD track's chunk offset moved to point at it. Without the
/// sample the offset is left as it was, so rawler fails where it would have
/// failed on the file, and the file is read instead.
fn cr3_stand_in(before: &[u8], moov: &[u8], ctmd: Option<&(usize, Vec<u8>)>) -> Vec<u8> {
    let sample = ctmd.map_or(&[][..], |(_, bytes)| bytes.as_slice());
    let mut out = Vec::with_capacity(before.len() + moov.len() + 8 + sample.len());
    out.extend_from_slice(before);
    let moov_at = out.len();
    out.extend_from_slice(moov);
    out.extend_from_slice(&((8 + sample.len()) as u32).to_be_bytes());
    out.extend_from_slice(b"mdat");
    if let Some((entry, _)) = ctmd {
        let at = moov_at + entry;
        let data_at = out.len() as u64;
        out[at..at + 8].copy_from_slice(&data_at.to_be_bytes());
    }
    out.extend_from_slice(sample);
    out
}

/// The full-size JPEG of a CR3: the largest track whose sample is a JPEG.
fn cr3_preview(file: &mut File, moov: &[u8], len: u64) -> Result<Vec<u8>> {
    let mut best: Option<(u64, u64)> = None;
    for (kind, body) in boxes(moov) {
        if &kind != b"trak" {
            continue;
        }
        let Some((offset, size)) = first_sample(body) else {
            continue;
        };
        if best.is_some_and(|(_, s)| s >= size)
            || !offset.checked_add(size).is_some_and(|end| end <= len)
        {
            continue;
        }
        if read_at(file, offset, 2)? == [0xFF, 0xD8] {
            best = Some((offset, size));
        }
    }
    let (offset, size) = best.ok_or("CR3: no JPEG track")?;
    let size = usize::try_from(size).map_err(|_| "CR3: preview size out of range")?;
    read_at(file, offset, size)
}

/// How much of a CR3's start is read for its small preview: moov, the XMP
/// packet and the preview itself, 300 to 500 KB on the bodies seen.
const CR3_LOOK: u64 = 768 * 1024;

/// A CR3's 1620-pixel preview and its CMT1; the full-size JPEG when the small
/// one is not in the file's first read.
fn cr3_look(file: &mut File) -> Result<(Vec<u8>, Vec<u8>)> {
    let len = file_len(file)?;
    let start = read_at(file, 0, len.min(CR3_LOOK) as usize)?;
    if let (Some(small), Some(moov)) = (cr3_small(&start), child(&start, b"moov")) {
        return Ok((small.to_vec(), cmt1(moov)));
    }
    let moov = cr3_moov(file)?;
    Ok((cr3_preview(file, &moov, len)?, cmt1(&moov)))
}

/// The JPEG of Canon's PRVW box, in a uuid box of the file's top level: after
/// that box's own version and count, behind a few words of its size.
fn cr3_small(start: &[u8]) -> Option<&[u8]> {
    boxes(start)
        .into_iter()
        .filter(|(kind, _)| kind == b"uuid")
        .find_map(|(_, body)| {
            let preview = child(body.get(8..)?, b"PRVW")?;
            let at = preview
                .windows(3)
                .take(64)
                .position(|start| start == [0xFF, 0xD8, 0xFF])?;
            Some(&preview[at..])
        })
}

// --- the other makers ------------------------------------------------------------

/// The header of another maker's RAW.
fn maker_head(file: &mut File, layout: Layout, len: u64) -> Result<Head> {
    let found = makers::header(file, layout, len)?;
    Ok(Head {
        kind: Kind::Maker(layout),
        tiff: found.tiff,
        moov: Vec::new(),
        rawler: found.region,
        jpegs: found.jpegs,
        xmp_rating: found.xmp_rating,
    })
}

/// One of its JPEGs, from the header already read when that holds it.
fn read_embedded(file: &mut File, head: &Head, jpeg: Embedded) -> Result<Vec<u8>> {
    let (from, len) = (jpeg.offset as usize, jpeg.len as usize);
    let held = head.rawler.as_deref().or(match head.kind {
        Kind::Maker(Layout::Tiff) => Some(head.tiff.as_slice()),
        _ => None,
    });
    match held.and_then(|bytes| bytes.get(from..from + len)) {
        Some(bytes) => Ok(bytes.to_vec()),
        None => read_at(file, jpeg.offset, len),
    }
}

// --- JPEG ---------------------------------------------------------------------

/// The namespace header of a JPEG's standard XMP APP1 segment.
const XMP_JPEG_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

/// Read into `buf` exactly, or report the EOF/truncation that ended it as
/// `Ok(false)`: a short file ends the walk with what was found before it,
/// while a real I/O error is kept.
fn read_exact_or_eof<R: Read>(src: &mut R, buf: &mut [u8]) -> Result<bool> {
    match src.read_exact(buf) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(e.to_string()),
    }
}

/// A JPEG's EXIF TIFF and (when asked) embedded XMP star, from one walk of
/// the segments before the scan data over any buffered reader: a
/// `BufReader` over the file on the scan path, a `Cursor` over bytes
/// already in memory on the decode path. Only an APP1 segment with the
/// "Exif" or the standard XMP namespace header counts -- the same words in
/// a comment, another segment or the image data are not this. Bodies of
/// segments not wanted are skipped by seeking, never allocated; a wanted
/// body is at most one segment (under 64 KB by its length field), and
/// EOF or a truncated segment simply ends the walk.
pub(crate) fn jpeg_segments<R: BufRead + Seek>(
    src: &mut R,
    want_xmp: bool,
) -> Result<(Vec<u8>, Option<i64>, Option<Vec<u8>>)> {
    let (mut tiff, mut xmp_rating, mut xmp_packet) = (Vec::new(), None, None);
    let (mut exif_found, mut xmp_found) = (false, false);
    let mut soi = [0u8; 2];
    if !read_exact_or_eof(src, &mut soi)? || soi != [0xFF, 0xD8] {
        return Ok((tiff, xmp_rating, xmp_packet));
    }
    'segments: loop {
        let mut byte = [0u8; 1];
        if !read_exact_or_eof(src, &mut byte)? || byte[0] != 0xFF {
            break;
        }
        // Fill bytes repeat the 0xFF; the marker is the first byte after them.
        let marker = loop {
            if !read_exact_or_eof(src, &mut byte)? {
                break 'segments;
            }
            if byte[0] != 0xFF {
                break byte[0];
            }
        };
        match marker {
            0x00 | 0xDA | 0xD9 => break,    // scan data (or the end): nothing after
            0x01 | 0xD0..=0xD8 => continue, // standalone: carries no length
            _ => {}
        }
        let mut len = [0u8; 2];
        if !read_exact_or_eof(src, &mut len)? {
            break;
        }
        let seg_len = usize::from(u16::from_be_bytes(len));
        if seg_len < 2 {
            break;
        }
        let body_len = seg_len - 2;
        if marker == 0xE1 && (!exif_found || (want_xmp && !xmp_found)) {
            let mut body = vec![0u8; body_len];
            if !read_exact_or_eof(src, &mut body)? {
                break;
            }
            if !exif_found && body.starts_with(b"Exif\0\0") {
                exif_found = true;
                tiff = body[6..].to_vec();
            } else if want_xmp && !xmp_found && body.starts_with(XMP_JPEG_HEADER) {
                xmp_found = true;
                xmp_packet = Some(body[XMP_JPEG_HEADER.len()..].to_vec());
                xmp_rating = xmp_packet_rating(&body[XMP_JPEG_HEADER.len()..]);
            }
            if exif_found && (!want_xmp || xmp_found) {
                break;
            }
        } else {
            // Keep the buffer when the next marker is already in it.
            src.seek_relative(body_len as i64)
                .map_err(|e| e.to_string())?;
        }
    }
    Ok((tiff, xmp_rating, xmp_packet))
}

/// The TIFF inside a JPEG's APP1 "Exif" segment, from bytes in memory. Its
/// XMP packet is not parsed: no caller on this path asks for a rating.
fn jpeg_exif(jpeg: &[u8]) -> Vec<u8> {
    jpeg_segments(&mut Cursor::new(jpeg), false)
        .map(|(tiff, _, _)| tiff)
        .unwrap_or_default()
}

/// A JPEG's embedded XMP packet as text, when it has one: the packet in its
/// standard APP1 segment, UTF-8 or BOM-marked UTF-16 as it stands there.
/// `darktable` needs the whole packet (not only its star) to carry a JPEG's
/// rating, colour label and keywords into a sidecar of its own.
pub(crate) fn embedded_xmp_text(path: &Path) -> Option<String> {
    if Kind::of(path).ok()? != Kind::Jpeg {
        return None;
    }
    let mut file = File::open(path).ok()?;
    let packet = jpeg_segments(&mut BufReader::new(&mut file), true)
        .ok()?
        .2?;
    let text = xmp_text(&packet)?;
    let text = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .trim_end_matches(|c: char| c == '\0' || c.is_whitespace());
    Some(text.to_string())
}

/// `xmp:Rating` of an XMP packet's bytes, when it is a star.
pub(crate) fn xmp_packet_rating(packet: &[u8]) -> Option<i64> {
    // Padding to let the packet be rewritten in place may follow it, as
    // NULs in whichever encoding the packet declared.
    let text = xmp_text(packet)?;
    let text = text
        .trim_start_matches('\u{feff}')
        .trim_start()
        .trim_end_matches(|c: char| c == '\0' || c.is_whitespace());
    let rating = crate::xmp::read(text).ok()?.rating?;
    rating
        .trim()
        .parse::<i64>()
        .ok()
        .filter(|rating| (1..=5).contains(rating))
}

/// A JPEG's header over a buffered reader: [`jpeg_segments`] with the
/// pieces in a [`Head`]. A segment past the first 64 KB, or straddling it,
/// is found as surely as one at the start.
fn jpeg_head<R: BufRead + Seek>(src: &mut R, want_xmp: bool) -> Result<Head> {
    let (tiff, xmp_rating, _) = jpeg_segments(src, want_xmp)?;
    Ok(Head {
        kind: Kind::Jpeg,
        tiff,
        moov: Vec::new(),
        rawler: None,
        jpegs: Vec::new(),
        xmp_rating,
    })
}

#[cfg(test)]
mod exposure_tests {
    use super::*;

    /// A little-endian TIFF: IFD0, an EXIF IFD with one of each exposure tag,
    /// and the rationals stored past the entries -- the layout a CR2's header
    /// and a JPEG's APP1 segment both use.
    fn exposure_tiff() -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes()); // IFD0 at 8
        out.extend_from_slice(&1u16.to_le_bytes()); // one entry: EXIF pointer
        out.extend_from_slice(&tiff::EXIF_IFD.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes()); // LONG
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&26u32.to_le_bytes()); // EXIF IFD at 26
        out.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
        assert_eq!(out.len(), 26);

        // Six entries, each one value; values past the table at 104.
        out.extend_from_slice(&6u16.to_le_bytes());
        for (tag, kind, value) in [
            (tiff::EXPOSURE_TIME, 5u16, 104u32), // 1/1000
            (tiff::FNUMBER, 5, 112),             // 28/10
            (tiff::ISO, 3, 400),                 // inline SHORT
            (tiff::EXPOSURE_BIAS, 10, 120),      // -2/1
            (tiff::FOCAL_LENGTH, 5, 128),        // 35/1
            (tiff::SUBJECT_DISTANCE, 5, 136),    // 15/10
        ] {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&kind.to_le_bytes());
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
        assert_eq!(out.len(), 104);

        for pair in [
            (1u32, 1000u32),
            (28, 10),
            (-2i32 as u32, 1),
            (35, 1),
            (15, 10),
        ] {
            out.extend_from_slice(&pair.0.to_le_bytes());
            out.extend_from_slice(&pair.1.to_le_bytes());
        }
        out
    }

    #[test]
    fn every_exposure_tag_reads_back_at_its_real_value() {
        let got = exposure_from_tiff(&exposure_tiff());
        assert_eq!(got.exposure_time, Some(1.0 / 1000.0));
        assert_eq!(got.f_number, Some(2.8));
        assert_eq!(got.iso, Some(400));
        assert_eq!(got.exposure_bias, Some(-2.0));
        assert_eq!(got.focal_length, Some(35.0));
        assert_eq!(got.focus_distance, Some(1.5));
        assert_eq!(got.subsec, None);
    }

    #[test]
    fn a_zero_denominator_is_not_a_reading() {
        // Some bodies write 0/0 where they mean "not recorded".
        let mut bytes = exposure_tiff();
        let at = 104 + 8; // f-number's numerator, denominator pair
        bytes[at..at + 8].copy_from_slice(&[0, 0, 0, 0, 0, 0, 0, 0]);
        let got = exposure_from_tiff(&bytes);
        assert_eq!(got.f_number, None);
        assert!(got.exposure_time.is_some());
    }

    #[test]
    fn a_rating_is_read_from_a_sidecar_as_attribute_or_element_and_zero_is_unrated() {
        assert_eq!(
            xmp_rating(r#"<rdf:Description xmp:Rating="4" xmp:Label="Red"/>"#),
            Some(4)
        );
        assert_eq!(xmp_rating("<xmp:Rating>5</xmp:Rating>"), Some(5));
        assert_eq!(xmp_rating(r#"xmp:Rating="0""#), None, "0 is unrated");
        assert_eq!(
            xmp_rating(r#"xmp:Rating="-1""#),
            None,
            "a reject is not a star"
        );
        assert_eq!(
            xmp_rating("<xmp:RatingPercent>50</xmp:RatingPercent>"),
            None
        );
        assert_eq!(xmp_rating("<x:xmpmeta/>"), None);
        let dir = std::env::temp_dir().join(format!("conrod-rating-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let raw = dir.join("IMG_1.CR3");
        std::fs::write(&raw, b"not a raw").unwrap();
        assert_eq!(file_rating(&raw), None);
        std::fs::write(dir.join("IMG_1.xmp"), r#"<x xmp:Rating="3"/>"#).unwrap();
        assert_eq!(file_rating(&raw), Some(3));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A TIFF whose IFD0 holds only the Rating tag.
    fn rating_tiff(rating: u16) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes()); // IFD0 at 8
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&tiff::RATING.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes()); // SHORT
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&rating.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
        out.extend_from_slice(&0u32.to_le_bytes()); // no next IFD
        out
    }

    fn jpeg_segment(marker: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![0xFF, marker];
        out.extend_from_slice(&u16::try_from(body.len() + 2).unwrap().to_be_bytes());
        out.extend_from_slice(body);
        out
    }

    fn app1(header: &[u8], body: &[u8]) -> Vec<u8> {
        let mut payload = header.to_vec();
        payload.extend_from_slice(body);
        jpeg_segment(0xE1, &payload)
    }

    const XMP_HEADER: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";

    fn xmp_packet_attribute(rating: &str) -> String {
        format!(
            "<?xpacket begin=\"{}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
             <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" \
             xmp:Rating=\"{rating}\"/>\n</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>",
            '\u{feff}'
        )
    }

    fn xmp_packet_element(rating: &str) -> String {
        format!(
            "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
             <rdf:Description rdf:about=\"\" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\n\
             <xmp:Rating>{rating}</xmp:Rating>\n</rdf:Description>\n</rdf:RDF>\n</x:xmpmeta>"
        )
    }

    #[test]
    fn a_jpeg_xmp_rating_in_an_app1_packet_is_found_when_exif_has_no_star() {
        let dir = std::env::temp_dir().join(format!("conrod-jpeg-xmp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let put = |name: &str, bytes: Vec<u8>| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let soi = [0xFF, 0xD8];
        let eoi = [0xFF, 0xD9];
        let join = |parts: &[&[u8]]| parts.concat();

        // Only an embedded XMP rating: no EXIF segment at all.
        let only = put(
            "only.jpg",
            join(&[
                &soi,
                &app1(XMP_HEADER, xmp_packet_attribute("4").as_bytes()),
                &eoi,
            ]),
        );
        assert_eq!(file_rating(&only), Some(4), "embedded XMP only");

        // EXIF present but unrated (0): the XMP star stands.
        let exif_zero = put(
            "exif-zero.jpg",
            join(&[
                &soi,
                &app1(b"Exif\0\0", &rating_tiff(0)),
                &app1(XMP_HEADER, xmp_packet_attribute("4").as_bytes()),
                &eoi,
            ]),
        );
        assert_eq!(
            file_rating(&exif_zero),
            Some(4),
            "EXIF 0 falls through to XMP"
        );

        // A valid EXIF star keeps its priority over a different XMP star.
        let exif_five = put(
            "exif-five.jpg",
            join(&[
                &soi,
                &app1(b"Exif\0\0", &rating_tiff(5)),
                &app1(XMP_HEADER, xmp_packet_attribute("4").as_bytes()),
                &eoi,
            ]),
        );
        assert_eq!(file_rating(&exif_five), Some(5), "valid EXIF wins over XMP");

        // A sidecar keeps its priority over both embedded stars.
        std::fs::write(dir.join("exif-five.xmp"), r#"<x xmp:Rating="3"/>"#).unwrap();
        assert_eq!(
            file_rating(&exif_five),
            Some(3),
            "sidecar wins over embedded"
        );

        // The same rating in a comment, a non-XMP segment, or plain text in an
        // XMP segment is not an XMP packet and is never read.
        for (name, bytes) in [
            (
                "comment.jpg",
                join(&[&soi, &jpeg_segment(0xFE, b"xmp:Rating=\"4\""), &eoi]),
            ),
            (
                "app2.jpg",
                join(&[
                    &soi,
                    &jpeg_segment(0xE2, xmp_packet_attribute("4").as_bytes()),
                    &eoi,
                ]),
            ),
            (
                "bare-text.jpg",
                join(&[&soi, &app1(XMP_HEADER, b"xmp:Rating=\"4\""), &eoi]),
            ),
        ] {
            let path = put(name, bytes);
            assert_eq!(file_rating(&path), None, "{name}: not an XMP packet");
        }

        // Unrated / reject XMP stars are no star.
        let zero = put(
            "zero.jpg",
            join(&[
                &soi,
                &app1(XMP_HEADER, xmp_packet_attribute("0").as_bytes()),
                &eoi,
            ]),
        );
        assert_eq!(file_rating(&zero), None, "XMP 0 is unrated");

        // The XMP segment starts past the first 64 KB the header walk reads
        // (two large APP2 segments precede it); it is still found, as an
        // element this time, and the seed scan sees the same star.
        let filler = jpeg_segment(0xE2, &vec![0u8; 40_000]);
        let far = put(
            "far.jpg",
            join(&[
                &soi,
                &filler,
                &filler,
                &app1(XMP_HEADER, xmp_packet_element("5").as_bytes()),
                &eoi,
            ]),
        );
        assert_eq!(file_rating(&far), Some(5), "XMP past the 64 KB prefix");
        for path in [&only, &exif_zero, &exif_five, &far] {
            let sidecars = Sidecars::list([path.as_path()]);
            assert_eq!(
                scan_header(path, Some(&sidecars)).unwrap().rating,
                file_rating(path),
                "{}: scan and file_rating agree",
                path.display()
            );
            assert_eq!(
                scan_header(path, None).unwrap().rating,
                None,
                "{}: no rating asked for, none read",
                path.display()
            );
        }
        // The seed pass disowns a scanned star Conrod wrote itself: with the
        // record of that write it does so whatever source the star came
        // from, so an embedded-XMP star Conrod measured is not mistaken for
        // the photographer's, while a by-hand star always stands.
        let conrod_wrote = |by_hand: bool| crate::writer::Before {
            written: Some(crate::writer::Written {
                said: crate::writer::Values {
                    rating: Some(4),
                    by_hand,
                    ..Default::default()
                },
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(
            crate::writer::own_stars(&only, 4, &conrod_wrote(false)).is_some(),
            "Conrod's own embedded-XMP star is disowned"
        );
        assert_eq!(
            crate::writer::own_stars(&only, 4, &conrod_wrote(true)),
            None,
            "a by-hand embedded-XMP star stands"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn utf16_packet(text: &str, little_endian: bool) -> Vec<u8> {
        let mut out = if little_endian {
            vec![0xFF, 0xFE]
        } else {
            vec![0xFE, 0xFF]
        };
        for unit in text.encode_utf16() {
            out.extend_from_slice(&if little_endian {
                unit.to_le_bytes()
            } else {
                unit.to_be_bytes()
            });
        }
        out
    }

    #[test]
    fn a_utf16_xmp_packet_is_read_embedded_and_as_a_sidecar() {
        let dir =
            std::env::temp_dir().join(format!("conrod-jpeg-xmp-utf16-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let put = |name: &str, bytes: Vec<u8>| {
            let path = dir.join(name);
            std::fs::write(&path, bytes).unwrap();
            path
        };
        let soi = [0xFF, 0xD8];
        let eoi = [0xFF, 0xD9];
        let join = |parts: &[&[u8]]| parts.concat();
        let le4 = utf16_packet(&xmp_packet_attribute("4"), true);

        // Embedded UTF-16LE, and the seed scan sees the same star.
        let le = put("le.jpg", join(&[&soi, &app1(XMP_HEADER, &le4), &eoi]));
        assert_eq!(file_rating(&le), Some(4), "embedded UTF-16LE");
        let sidecars = Sidecars::list([le.as_path()]);
        assert_eq!(
            scan_header(&le, Some(&sidecars)).unwrap().rating,
            Some(4),
            "scan reads embedded UTF-16LE"
        );

        // Embedded UTF-16BE, as an element this time.
        let be = put(
            "be.jpg",
            join(&[
                &soi,
                &app1(XMP_HEADER, &utf16_packet(&xmp_packet_element("5"), false)),
                &eoi,
            ]),
        );
        assert_eq!(file_rating(&be), Some(5), "embedded UTF-16BE");

        // EXIF 0 still falls through to a UTF-16 XMP star, and trailing
        // NUL padding in the packet's own encoding is skipped.
        assert_eq!(
            file_rating(&put(
                "exif-zero-le.jpg",
                join(&[
                    &soi,
                    &app1(b"Exif\0\0", &rating_tiff(0)),
                    &app1(XMP_HEADER, &le4),
                    &eoi,
                ]),
            )),
            Some(4),
            "EXIF 0 falls through to UTF-16 XMP"
        );
        assert_eq!(
            file_rating(&put(
                "le-padded.jpg",
                join(&[
                    &soi,
                    &app1(
                        XMP_HEADER,
                        &utf16_packet(&format!("{}\0\0", xmp_packet_attribute("4")), true),
                    ),
                    &eoi,
                ]),
            )),
            Some(4),
            "UTF-16LE with NUL padding"
        );

        // A UTF-16LE sidecar keeps its priority over an embedded star, on
        // both the direct and the listed-sidecars paths.
        let both = put("both.jpg", join(&[&soi, &app1(XMP_HEADER, &le4), &eoi]));
        std::fs::write(
            dir.join("both.xmp"),
            utf16_packet(&xmp_packet_attribute("2"), true),
        )
        .unwrap();
        assert_eq!(file_rating(&both), Some(2), "UTF-16 sidecar wins");
        let sidecars = Sidecars::list([both.as_path()]);
        assert_eq!(
            scan_header(&both, Some(&sidecars)).unwrap().rating,
            Some(2),
            "listed UTF-16 sidecar wins"
        );

        // A UTF-16LE sidecar over a JPEG carrying no star of its own.
        let bare = put("bare.jpg", join(&[&soi, &eoi]));
        std::fs::write(
            dir.join("bare.xmp"),
            utf16_packet(&xmp_packet_attribute("2"), true),
        )
        .unwrap();
        assert_eq!(file_rating(&bare), Some(2), "UTF-16 sidecar alone");

        // A decoded sidecar saying no star still suppresses the embedded
        // one, as a UTF-8 sidecar does.
        let suppressed = put(
            "suppressed.jpg",
            join(&[&soi, &app1(XMP_HEADER, &le4), &eoi]),
        );
        std::fs::write(
            dir.join("suppressed.xmp"),
            utf16_packet(&xmp_packet_attribute("0"), true),
        )
        .unwrap();
        assert_eq!(
            file_rating(&suppressed),
            None,
            "unrated UTF-16 sidecar suppresses embedded"
        );

        // Malformed UTF-16 is not a packet: odd length, an unpaired
        // surrogate, a bare BOM, and UTF-16 with no BOM at all.
        let mut odd = le4.clone();
        odd.push(0x3C);
        let mut lone_surrogate = le4.clone();
        lone_surrogate.extend_from_slice(&0xD800u16.to_le_bytes());
        for (name, packet) in [
            ("odd.jpg", odd),
            ("surrogate.jpg", lone_surrogate),
            ("bom-only.jpg", vec![0xFF, 0xFE]),
            ("no-bom.jpg", le4[2..].to_vec()),
        ] {
            let path = put(name, join(&[&soi, &app1(XMP_HEADER, &packet), &eoi]));
            assert_eq!(file_rating(&path), None, "{name}: not a readable packet");
        }

        // A malformed UTF-16 sidecar is no sidecar: the embedded star stands.
        for (stem, sidecar) in [
            ("odd-sidecar", {
                let mut bytes = utf16_packet(&xmp_packet_attribute("2"), true);
                bytes.push(0x3C);
                bytes
            }),
            (
                "nobom-sidecar",
                utf16_packet(&xmp_packet_attribute("2"), true)[2..].to_vec(),
            ),
        ] {
            let path = put(
                &format!("{stem}.jpg"),
                join(&[&soi, &app1(XMP_HEADER, &le4), &eoi]),
            );
            std::fs::write(dir.join(format!("{stem}.xmp")), &sidecar).unwrap();
            assert_eq!(
                file_rating(&path),
                Some(4),
                "{stem}: malformed sidecar falls through"
            );
        }

        // UTF-8 is unchanged, BOM bytes and all.
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(xmp_packet_attribute("3").as_bytes());
        assert_eq!(
            file_rating(&put(
                "utf8-bom.jpg",
                join(&[&soi, &app1(XMP_HEADER, &utf8_bom), &eoi]),
            )),
            Some(3),
            "leading UTF-8 BOM still read"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_jpeg_app1_segment_yields_the_same_fields() {
        let tiff = exposure_tiff();
        let mut jpeg = vec![0xFF, 0xD8];
        let len = u16::try_from(tiff.len() + 8).unwrap();
        jpeg.extend_from_slice(&[0xFF, 0xE1]);
        jpeg.extend_from_slice(&len.to_be_bytes());
        jpeg.extend_from_slice(b"Exif\0\0");
        jpeg.extend_from_slice(&tiff);
        let exif = jpeg_exif(&jpeg);
        assert!(!exif.is_empty(), "APP1 segment");
        assert_eq!(exposure_from_tiff(&exif).focal_length, Some(35.0));
    }

    #[test]
    fn a_failing_jpeg_reader_keeps_its_error_but_a_truncated_one_ends_quietly() {
        struct AlwaysFails;
        impl Read for AlwaysFails {
            fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "nope",
                ))
            }
        }
        impl BufRead for AlwaysFails {
            fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "nope",
                ))
            }
            fn consume(&mut self, _amt: usize) {}
        }
        impl Seek for AlwaysFails {
            fn seek(&mut self, _pos: SeekFrom) -> std::io::Result<u64> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "nope",
                ))
            }
        }
        let err = jpeg_segments(&mut AlwaysFails, true).unwrap_err();
        assert!(err.contains("nope"), "{err}");
        // EOF part-way through SOI, and a segment body cut short, end the
        // walk with what was found (nothing), not an error.
        for bytes in [vec![0xFF], vec![0xFF, 0xD8, 0xFF, 0xE1, 0, 10, b'E']] {
            assert_eq!(
                jpeg_segments(&mut Cursor::new(bytes), true).unwrap(),
                (Vec::new(), None, None)
            );
        }
    }

    /// IFD0 pointing at an EXIF IFD with one ASCII entry, `LensModel`.
    fn lens_tiff(lens: &str) -> Vec<u8> {
        let text = format!("{lens}\0");
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes()); // IFD0 at 8
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&tiff::EXIF_IFD.to_le_bytes());
        out.extend_from_slice(&4u16.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&26u32.to_le_bytes()); // EXIF IFD at 26
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&tiff::LENS_MODEL.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes()); // ASCII
        out.extend_from_slice(&(text.len() as u32).to_le_bytes());
        out.extend_from_slice(&44u32.to_le_bytes()); // text past the table
        out.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(out.len(), 44);
        out.extend_from_slice(text.as_bytes());
        out
    }

    #[test]
    fn the_lens_model_is_read_from_the_exif_ifd() {
        let got = exposure_from_tiff(&lens_tiff("EF100-400mm F4.5-5.6L IS II USM"));
        assert_eq!(got.lens.as_deref(), Some("EF100-400mm F4.5-5.6L IS II USM"));
        // A header with a lens still has no other reading recorded.
        assert_eq!(got.iso, None);
        assert_eq!(got.exposure_time, None);
    }
}

#[cfg(test)]
mod canon_af_tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// A little-endian TIFF whose first IFD holds one AFInfo2 entry: a single
    /// point of 100x50 at (-20, 30) on a 6000x4000 canvas.
    fn cmt3() -> Vec<u8> {
        let points = 1usize;
        let mut words = vec![0u16; 8 + 4 * points];
        words[0] = (words.len() * 2) as u16;
        words[1] = 13;
        words[2] = points as u16;
        words[3] = 1;
        words[6] = 6000;
        words[7] = 4000;
        words[8] = 100;
        words[9] = 50;
        words[10] = (-20i16) as u16;
        words[11] = 30;
        let payload: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        let mut out = b"II".to_vec();
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&0x0026u16.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&(words.len() as u32).to_le_bytes());
        out.extend_from_slice(&26u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&payload);
        out
    }

    /// A TIFF whose first IFD says only which way up the photo goes.
    fn turned(orientation: u16) -> Vec<u8> {
        let mut out = b"II".to_vec();
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&tiff::ORIENTATION.to_le_bytes());
        out.extend_from_slice(&3u16.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&u32::from(orientation).to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    #[test]
    fn a_look_at_a_cr3_is_its_small_preview_and_a_look_at_a_jpeg_is_the_file() {
        let small = [&[0xFF, 0xD8, 0xFF, 0xDB][..], b"small"].concat();
        let mut about = vec![0u8; 16];
        about.extend_from_slice(&boxed(b"CMT1", &turned(6)));
        let mut preview = vec![0u8; 16];
        preview.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        preview.extend_from_slice(&boxed(
            b"PRVW",
            &[
                &[0, 0, 0, 0, 0, 1, 6, 84, 4, 56, 0, 1, 0, 0, 0, 9][..],
                &small,
            ]
            .concat(),
        ));
        let cr3 = [
            boxed(b"ftyp", b"crx "),
            boxed(b"moov", &boxed(b"uuid", &about)),
            boxed(b"uuid", &[&[0u8; 16][..], b"<?xpacket begin"].concat()),
            boxed(b"uuid", &preview),
        ]
        .concat();
        let dir = std::env::temp_dir().join(format!("conrod-look-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let put = |name: &str, bytes: &[u8]| {
            std::fs::write(dir.join(name), bytes).unwrap();
            dir.join(name)
        };
        let got = look(&put("a.CR3", &cr3)).unwrap();
        assert_eq!((got.jpeg, got.orientation), (small.clone(), 6));
        let got = look(&put("a.jpg", &small)).unwrap();
        assert_eq!((got.jpeg, got.orientation), (small, 1));
        assert!(look(&put("b.CR3", &cr3[..60])).is_err());
        assert!(look(&put("b.jpg", b"text")).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn moov_with(cmt3: &[u8]) -> Vec<u8> {
        let mut uuid = vec![0u8; 16];
        uuid.extend_from_slice(&boxed(b"CMT3", cmt3));
        boxed(b"uuid", &uuid)
    }

    #[test]
    fn a_cr3_moov_yields_the_af_point_from_cmt3() {
        // `boxes` reads a uuid's body after its 16-byte user type, so the
        // moov here is the uuid box alone.
        let af = cr3_af(&moov_with(&cmt3())).expect("an AF record");
        let first = af.point(0).expect("a first point");
        assert_eq!(
            (first.width, first.height, first.x, first.y),
            (100, 50, -20, 30)
        );
        assert_eq!(af.mode, 13);
        assert_eq!(af.canvas, (6000, 4000));
        // This record stops before the bitmap, so the valid point is the point.
        assert_eq!(af.sole_focus(), None);
        // Centre (3000 - 20, 2000 - 30), 100 x 50, as fractions of 6000 x 4000.
        let area = af::from_canon(&af, (6000, 4000), 1).expect("a box");
        assert!((area.x1 - (2980.0 - 50.0) / 6000.0).abs() < 1e-9);
        assert!((area.y2 - (1970.0 + 25.0) / 4000.0).abs() < 1e-9);
    }

    #[test]
    fn a_damaged_cmt3_has_no_af_point() {
        let good = cmt3();
        for len in 0..good.len() {
            assert_eq!(cr3_af(&moov_with(&good[..len])), None, "len {len}");
        }
        assert_eq!(cr3_af(&[]), None);
        assert_eq!(cr3_af(&moov_with(&[0xFF; 64])), None);
    }

    /// A real R7 frame whose exiftool box is in the album database; both the
    /// full read and the header-only read must land on it.
    #[test]
    #[ignore = "reads a real CR3 from the read-only D: originals"]
    fn real_r7_frame_matches_exiftool() {
        let file = Path::new(
            r"D:\Photo Archive\Projects\2026-01-01_Race-Weekend-A\01_RAW\2026-01-02_Day-1\20260102_RACE_2130.CR3",
        );
        if !file.exists() {
            eprintln!("skipping: {} is missing", file.display());
            return;
        }
        let want = [
            0.36954022988505747,
            0.38491379310344825,
            0.7741379310344828,
            0.5866379310344828,
        ];
        let frame = read(file).expect("frame");
        let full = frame.af_area((6960, 4640)).expect("an AF area");
        let head = af_header(file).expect("header");
        let quick = af::from_canon(&head.af.expect("AF record"), (6960, 4640), head.orientation)
            .expect("an AF area");
        assert_eq!(full, quick);
        for (got, want) in [full.x1, full.y1, full.x2, full.y2].into_iter().zip(want) {
            assert!((got - want).abs() < 1e-6, "{full:?}");
        }
    }

    #[test]
    fn a_cr2_header_without_a_makernote_has_no_af_point() {
        assert_eq!(cr2_af(&[]), None);
        assert_eq!(cr2_af(&cmt3()), None);
        assert_eq!(cr2_af(&[0xFF; 64]), None);
    }
}

#[cfg(test)]
mod damaged_file_tests {
    use super::*;

    /// A file holding `bytes`, removed on drop.
    struct Scratch(PathBuf);

    impl Scratch {
        fn new(name: &str, bytes: &[u8]) -> Scratch {
            let path =
                std::env::temp_dir().join(format!("conrod-raw-{}-{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            Scratch(path)
        }

        fn moov(&self) -> Result<Vec<u8>> {
            cr3_moov(&mut File::open(&self.0).unwrap())
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn header(size32: u32, kind: &[u8; 4]) -> Vec<u8> {
        let mut out = size32.to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out
    }

    #[test]
    fn a_truncated_wide_box_header_is_an_error() {
        // size32 == 1 promises a 64-bit size, but only 12 bytes exist.
        let mut bytes = header(1, b"moov");
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        let err = Scratch::new("short-header", &bytes).moov().unwrap_err();
        assert!(err.contains("truncated"), "{err}");
    }

    #[test]
    fn a_box_larger_than_the_file_is_an_error() {
        let mut bytes = header(u32::MAX, b"moov");
        bytes.extend_from_slice(&[0; 32]);
        assert!(Scratch::new("huge32", &bytes).moov().is_err());

        let mut wide = header(1, b"moov");
        wide.extend_from_slice(&u64::MAX.to_be_bytes());
        assert!(Scratch::new("huge64", &wide).moov().is_err());
    }

    #[test]
    fn a_box_size_that_would_overflow_the_walk_is_an_error() {
        // The first box is not moov and its size, added to its offset,
        // would wrap a u64.
        let mut bytes = header(1, b"free");
        bytes.extend_from_slice(&(u64::MAX - 4).to_be_bytes());
        bytes.extend_from_slice(&[0; 32]);
        assert!(Scratch::new("overflow", &bytes).moov().is_err());
    }

    #[test]
    fn a_box_smaller_than_its_own_header_is_an_error() {
        let mut bytes = header(4, b"moov");
        bytes.extend_from_slice(&[0; 16]);
        assert!(Scratch::new("tiny", &bytes).moov().is_err());
    }

    #[test]
    fn an_oversized_moov_is_refused_before_it_is_read() {
        let size = MAX_MOOV + 64;
        let mut bytes = header(1, b"moov");
        bytes.extend_from_slice(&(size + 16).to_be_bytes());
        bytes.resize((size + 16) as usize, 0);
        let err = Scratch::new("big-moov", &bytes).moov().unwrap_err();
        assert!(err.contains("too large"), "{err}");
    }

    #[test]
    fn a_well_formed_moov_is_read() {
        let mut bytes = header(8 + 4, b"moov");
        bytes.extend_from_slice(b"body");
        assert_eq!(Scratch::new("good", &bytes).moov().unwrap(), b"body");
    }

    #[test]
    fn walking_boxes_survives_hostile_sizes() {
        let mut huge32 = header(u32::MAX, b"trak");
        huge32.extend_from_slice(&[0; 8]);
        assert!(boxes(&huge32).is_empty());

        let mut huge64 = header(1, b"trak");
        huge64.extend_from_slice(&u64::MAX.to_be_bytes());
        assert!(boxes(&huge64).is_empty());

        // A wide header cut short.
        let mut short = header(1, b"trak");
        short.extend_from_slice(&[0; 4]);
        assert!(boxes(&short).is_empty());

        // One good box, then a hostile one.
        let mut mixed = header(12, b"free");
        mixed.extend_from_slice(b"data");
        mixed.extend_from_slice(&header(u32::MAX, b"trak"));
        let found = boxes(&mixed);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1, b"data");
    }

    #[test]
    fn reading_past_the_end_of_the_file_is_an_error() {
        let scratch = Scratch::new("read-at", &[0; 16]);
        let mut file = File::open(&scratch.0).unwrap();
        assert_eq!(read_at(&mut file, 4, 12).unwrap().len(), 12);
        assert!(read_at(&mut file, 4, 13).is_err());
        assert!(read_at(&mut file, u64::MAX, 16).is_err());
        assert!(read_at(&mut file, 0, usize::MAX).is_err());
    }
}

#[cfg(test)]
mod bounded_read_tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(kind);
        out.extend_from_slice(body);
        out
    }

    /// A full box: version and flags, then `body`.
    fn full(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut inner = vec![0u8; 4];
        inner.extend_from_slice(body);
        boxed(kind, &inner)
    }

    /// A trak whose one sample is `size` bytes at `offset`, described as `entry`.
    fn trak(entry: &[u8; 4], offset: u64, size: u32) -> Vec<u8> {
        let mut stsd = 1u32.to_be_bytes().to_vec();
        stsd.extend_from_slice(&boxed(entry, &[0; 8]));
        let mut stsz = size.to_be_bytes().to_vec();
        stsz.extend_from_slice(&1u32.to_be_bytes());
        let mut co64 = 1u32.to_be_bytes().to_vec();
        co64.extend_from_slice(&offset.to_be_bytes());
        let stbl = [
            full(b"stsd", &stsd),
            full(b"stsz", &stsz),
            full(b"co64", &co64),
        ]
        .concat();
        boxed(
            b"trak",
            &boxed(b"mdia", &boxed(b"minf", &boxed(b"stbl", &stbl))),
        )
    }

    /// A CR3-shaped file: ftyp, moov with a JPEG track and a CTMD track, a
    /// big preview box, then mdat with the JPEG and the CTMD sample last.
    fn cr3_file() -> (Vec<u8>, Vec<u8>, Vec<u8>) {
        let jpeg = [vec![0xFF, 0xD8], vec![7u8; 3000]].concat();
        let ctmd = b"CTMD sample: exposure and focal length".to_vec();
        let ftyp = boxed(b"ftyp", b"crx \0\0\0\x01crx isom");
        // Offsets depend on moov's size, which does not depend on them.
        let moov_len = boxed(
            b"moov",
            &[trak(b"CRAW", 0, 0), trak(b"CTMD", 0, 0)].concat(),
        )
        .len();
        let filler = boxed(b"free", &vec![0u8; 300 * 1024]);
        let mdat_at = (ftyp.len() + moov_len + filler.len()) as u64;
        let jpeg_at = mdat_at + 8;
        let ctmd_at = jpeg_at + jpeg.len() as u64;
        let moov = boxed(
            b"moov",
            &[
                trak(b"CRAW", jpeg_at, jpeg.len() as u32),
                trak(b"CTMD", ctmd_at, ctmd.len() as u32),
            ]
            .concat(),
        );
        assert_eq!(moov.len(), moov_len);
        let mdat = boxed(b"mdat", &[jpeg.clone(), ctmd.clone()].concat());
        ([ftyp, moov, filler, mdat].concat(), jpeg, ctmd)
    }

    fn scratch(name: &str, bytes: &[u8]) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("conrod-bounded-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_cr3_stand_in_carries_the_ctmd_sample_where_its_track_now_points() {
        let (bytes, jpeg, ctmd) = cr3_file();
        let path = scratch("stand-in.CR3", &bytes);
        let mut file = File::open(&path).unwrap();
        let len = bytes.len() as u64;
        let lead = cr3_lead(&mut file, len).unwrap();
        let before = lead
            .before
            .clone()
            .expect("ftyp and moov in the first read");
        assert_eq!(&before[before.len() - 4..], b"moov");
        assert_eq!(cr3_preview(&mut file, &lead.moov, len).unwrap(), jpeg);
        let head = cr3_head(&mut file, lead);
        let stand_in = head.rawler.expect("a stand-in");
        assert!(stand_in.len() < 4096, "a few KB, not the {len}-byte file");
        // The stand-in's own moov says where the sample is, and it is there.
        let moov_body = &stand_in[before.len()..];
        let (_, offset, size) = ctmd_sample(moov_body).expect("the CTMD track");
        let at = usize::try_from(offset).unwrap();
        assert_eq!(&stand_in[at..at + size as usize], ctmd.as_slice());
        // And the boxes after moov are one mdat that ends the buffer.
        let tail = &stand_in[before.len() + head.moov.len()..];
        assert_eq!(&tail[4..8], b"mdat");
        assert_eq!(
            u32::from_be_bytes(tail[..4].try_into().unwrap()) as usize,
            tail.len()
        );
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn a_cr3_without_a_ctmd_track_still_gets_an_mdat() {
        let moov = boxed(b"moov", &trak(b"CRAW", 99, 10));
        let stand_in = cr3_stand_in(&moov[..8], &moov[8..], None);
        assert_eq!(&stand_in[stand_in.len() - 4..], b"mdat");
        assert_eq!(ctmd_sample(&moov[8..]), None);
    }

    /// A CR2-shaped header: "II*", IFD0 at 16 with a strip offset (the
    /// preview) and an EXIF pointer, "CR" at 8 and the RAW IFD at 12.
    fn cr2_header(preview: u32, exif: u32, raw: u32) -> Vec<u8> {
        let mut out = b"II".to_vec();
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(b"CR\x02\x00");
        out.extend_from_slice(&raw.to_le_bytes());
        out.extend_from_slice(&2u16.to_le_bytes());
        for (tag, value) in [(tiff::STRIP_OFFSETS, preview), (tiff::EXIF_IFD, exif)] {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&4u16.to_le_bytes());
            out.extend_from_slice(&1u32.to_le_bytes());
            out.extend_from_slice(&value.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        // An empty IFD for EXIF and RAW to point at.
        let empty = out.len() as u32;
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(empty, 46);
        out.resize(4096, 0);
        out
    }

    #[test]
    fn a_cr2s_metadata_runs_to_its_preview_and_must_all_be_inside() {
        let good = cr2_header(200_000, 46, 46);
        assert_eq!(cr2_meta_end(&good, 30_000_000), Some(200_000));
        assert_eq!(
            cr2_meta_end(&cr2_header(1000, 46, 46), 30_000_000),
            Some(4096),
            "never less than what was read"
        );
        assert_eq!(
            cr2_meta_end(&cr2_header(9_000_000, 46, 46), 30_000_000),
            None
        );
        assert_eq!(cr2_meta_end(b"not a tiff", 100), None);
        assert!(cr2_meta_fits(&good));
        assert!(
            !cr2_meta_fits(&cr2_header(200_000, 90_000, 46)),
            "EXIF past the end"
        );
        assert!(
            !cr2_meta_fits(&cr2_header(200_000, 46, 90_000)),
            "RAW IFD past the end"
        );
        assert!(!cr2_meta_fits(b"garbage"));
    }

    #[test]
    fn the_seed_read_gives_what_the_separate_reads_gave() {
        let dir = std::env::temp_dir().join(format!("conrod-sidecars-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let files: Vec<PathBuf> = ["IMG_1.CR3", "IMG_2.CR3", "IMG_3.CR3", "IMG_4.JPG"]
            .iter()
            .map(|name| dir.join(name))
            .collect();
        for file in &files {
            std::fs::write(file, b"not a raw").unwrap();
        }
        std::fs::write(dir.join("IMG_1.XMP"), r#"<x xmp:Rating="4"/>"#).unwrap();
        std::fs::write(dir.join("img_3.xmp"), r#"<x xmp:Rating="2"/>"#).unwrap();
        std::fs::write(dir.join("IMG_2.txt"), "not a sidecar").unwrap();
        let sidecars = Sidecars::list(files.iter().map(PathBuf::as_path));
        for file in &files {
            assert_eq!(
                sidecars.rating(file),
                sidecar_rating(file),
                "{}",
                file.display()
            );
        }
        assert_eq!(sidecars.rating(&files[0]), Some(Some(4)));
        assert_eq!(sidecars.rating(&files[1]), None);
        // A JPEG with an EXIF segment: its size and rating come from one read.
        std::fs::write(&files[3], [0xFF, 0xD8, 0xFF, 0xD9]).unwrap();
        let scanned = scan_header(&files[3], Some(&sidecars)).unwrap();
        assert_eq!(scanned.len, 4);
        assert_eq!(scanned.rating, file_rating(&files[3]));
        assert_eq!(scanned.exposure, exposure_meta(&files[3]).unwrap());
        assert_eq!(scan_header(&files[3], None).unwrap().rating, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The stand-in must decode to exactly what the whole file gives, on every
    /// real CR2 and CR3 in `fixtures/raw_local.json` (see tests/real_files.rs).
    #[test]
    fn rawler_reads_the_same_from_the_stand_in_as_from_the_file() {
        let list = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/raw_local.json");
        let Ok(text) = std::fs::read_to_string(&list) else {
            eprintln!("no local RAW fixture; run tools/gen_golden.py --raw");
            return;
        };
        let fixture: Value = serde_json::from_str(&text).unwrap();
        for case in fixture["cases"].as_array().into_iter().flatten() {
            let path = Path::new(case["path"].as_str().unwrap_or_default());
            let Ok(kind) = Kind::of(path) else { continue };
            if kind == Kind::Jpeg || !path.exists() {
                continue;
            }
            let head = read_head(&mut File::open(path).unwrap(), kind).unwrap();
            let stand_in = head
                .rawler
                .as_deref()
                .expect("a stand-in, not the whole file");
            let source = RawSource::new_from_slice(stand_in).with_path(path);
            let bounded = rawler_decode(&source).expect("rawler reads the stand-in");
            let whole =
                rawler_decode(&RawSource::new(path).unwrap()).expect("rawler reads the file");
            assert_eq!(bounded, whole, "{}", path.display());
            let (mut a, mut b) = (Tags::new(), Tags::new());
            assert_eq!(
                rawler_metadata(path, Some(stand_in), Some(&mut a)),
                rawler_metadata(path, None, Some(&mut b)),
                "{}",
                path.display()
            );
            assert_eq!(a, b, "{}", path.display());
        }
    }
}
