//! RAW files of the makers other than Canon: where each keeps the JPEG a cull
//! looks at, and the metadata beside it.
//!
//! Three layouts cover them all. Nikon (NEF), Sony (ARW), Olympus and OM System
//! (ORF), Pentax (PEF) and Samsung (SRW) are TIFFs whose IFDs name their JPEGs;
//! Olympus hides its own in the makernote. Panasonic (RW2) and Leica's Panasonic
//! bodies (RWL) are TIFFs with a whole JPEG, EXIF and all, in one tag. Fujifilm
//! (RAF) puts such a JPEG behind a header of its own.
//!
//! As with Canon, only the metadata and the JPEG are read, never the sensor
//! data. The JPEG is what the maker chose to embed: full size on Nikon, Pentax,
//! Samsung and recent Sony bodies, 1616 to 3200 pixels wide on the others (see
//! docs/raw-support.md).

use crate::raw::{jpeg_segments, read_at, Result};
use crate::tiff::{self, Tiff};
use serde_json::Value;
use std::fs::File;
use std::io::{BufRead, BufReader, Cursor, Seek, SeekFrom};

/// The shortest long edge an embedded JPEG may have to be judged by. Below it
/// is a thumbnail: old Olympus and Sony bodies embed nothing larger, and rating
/// a photo on 640 pixels would be a guess.
pub(crate) const MIN_EDGE: u32 = 1000;

/// How much of a file is read first; the metadata of most bodies ends inside.
const FIRST: u64 = 256 * 1024;

/// The furthest into a file metadata is looked for. An Olympus makernote, the
/// largest, ends 3 MB in because the preview is part of it.
const META_MAX: usize = 16 * 1024 * 1024;

const JPEG_OFFSET: u16 = 0x0201;
const JPEG_LENGTH: u16 = 0x0202;
const SUB_IFDS: u16 = 0x014A;
const GPS_IFD: u16 = 0x8825;
/// The XMP packet a body (or a program) keeps in IFD0.
const XMP_PACKET: u16 = 0x02BC;
/// Panasonic's `JpgFromRaw`: the whole JPEG as one tag's value.
const PANASONIC_JPEG: u16 = 0x002E;

/// How a maker lays its file out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Layout {
    Tiff,
    Panasonic,
    Fujifilm,
}

impl Layout {
    /// The layout of a lower-case extension; `None` when it is not one of these.
    pub(crate) fn of(ext: &str) -> Option<Layout> {
        match ext {
            "nef" | "arw" | "orf" | "pef" | "srw" => Some(Layout::Tiff),
            "rw2" | "rwl" => Some(Layout::Panasonic),
            "raf" => Some(Layout::Fujifilm),
            _ => None,
        }
    }
}

/// A JPEG inside a RAW file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Embedded {
    pub offset: u64,
    pub len: u64,
    pub width: u32,
    pub height: u32,
}

impl Embedded {
    fn edge(&self) -> u32 {
        self.width.max(self.height)
    }
}

/// What the header of one of these files says.
pub(crate) struct Found {
    /// The TIFF that holds the EXIF: the file's own start, or its JPEG's EXIF.
    pub tiff: Vec<u8>,
    /// The file's start up to the end of its metadata, for rawler; `None` when
    /// it is `tiff` itself or when rawler would add nothing.
    pub region: Option<Vec<u8>>,
    /// The JPEGs in it, the largest first.
    pub jpegs: Vec<Embedded>,
    /// The star of its XMP packet.
    pub xmp_rating: Option<i64>,
}

pub(crate) fn header(file: &mut File, layout: Layout, len: u64) -> Result<Found> {
    let mut found = match layout {
        Layout::Tiff => tiff_header(file, len)?,
        Layout::Panasonic => panasonic_header(file, len)?,
        Layout::Fujifilm => fujifilm_header(file, len)?,
    };
    found
        .jpegs
        .sort_by_key(|jpeg| std::cmp::Reverse(u64::from(jpeg.width) * u64::from(jpeg.height)));
    Ok(found)
}

/// The JPEG to judge a photo by: the largest there is.
pub(crate) fn full(jpegs: &[Embedded]) -> Result<Embedded> {
    match jpegs.first() {
        Some(jpeg) if jpeg.edge() >= MIN_EDGE => Ok(*jpeg),
        Some(jpeg) => Err(format!(
            "its largest preview is {} by {} pixels, too small to judge",
            jpeg.width, jpeg.height
        )),
        None => Err("no JPEG preview found".into()),
    }
}

/// The JPEG to show before a scan: the smallest that still fills a tile, else
/// whatever there is, since a look judges nothing.
pub(crate) fn small(jpegs: &[Embedded]) -> Option<Embedded> {
    jpegs
        .iter()
        .rev()
        .find(|jpeg| jpeg.edge() >= MIN_EDGE)
        .or(jpegs.first())
        .copied()
}

// --- the TIFF family -------------------------------------------------------------

fn tiff_header(file: &mut File, len: u64) -> Result<Found> {
    let tiff = metadata(file, len)?;
    let (jpegs, xmp_rating) = {
        let t = Tiff::new(&tiff).ok_or("not a TIFF")?;
        let ifds = ifds(&t).0;
        let mut spans: Vec<(u64, u64)> = ifds
            .iter()
            .filter_map(|&ifd| {
                let tags = t.ifd(ifd);
                let first = |tag| tags.get(&tag).and_then(tiff::Value::first);
                Some((first(JPEG_OFFSET)?, first(JPEG_LENGTH)?))
            })
            .collect();
        spans.extend(olympus_preview(&t));
        let mut jpegs = Vec::new();
        for (offset, size) in spans {
            jpegs.extend(embedded(file, offset, size, len));
        }
        (jpegs, packet_rating(file, &t))
    };
    Ok(Found {
        tiff,
        region: None,
        jpegs,
        xmp_rating,
    })
}

/// The star of the XMP packet in a TIFF's IFD0, from the file when a program
/// has put the packet at its end.
fn packet_rating(file: &mut File, t: &Tiff) -> Option<i64> {
    /// Packets are a few KB; one with a whole edit history may be more.
    const LONGEST: usize = 1024 * 1024;
    let packet = t
        .entries(t.first_ifd()?)
        .into_iter()
        .find(|entry| entry.tag == XMP_PACKET && entry.len <= LONGEST)?;
    match t.bytes_at(packet.at, packet.len) {
        Some(bytes) => crate::raw::xmp_packet_rating(bytes),
        None => {
            let bytes = read_at(file, packet.at as u64, packet.len).ok()?;
            crate::raw::xmp_packet_rating(&bytes)
        }
    }
}

/// The start of a TIFF file up to the end of its last IFD, value and makernote,
/// read in as few steps as those take to be found.
fn metadata(file: &mut File, len: u64) -> Result<Vec<u8>> {
    let mut buf = read_at(file, 0, len.min(FIRST) as usize)?;
    // Each step reaches at least one table further, and there are few.
    for _ in 0..16 {
        let Some(t) = Tiff::new(&buf) else {
            return Err("not a TIFF".into());
        };
        let end = (ifds(&t).1 as u64).min(len) as usize;
        if end <= buf.len() {
            break;
        }
        let more = read_at(file, buf.len() as u64, end - buf.len())?;
        buf.extend_from_slice(&more);
    }
    Ok(buf)
}

/// Every IFD that says something about the photo (the chain from IFD0, each
/// one's SubIFDs, EXIF and GPS), and where the furthest table or value of them
/// ends. An IFD past the end of the buffer is not in the list, only in the end.
fn ifds(t: &Tiff) -> (Vec<usize>, usize) {
    /// An IFD past the buffer: room for its table, so that the next look has it.
    const TABLE: usize = 4096;
    let (mut found, mut end) = (Vec::new(), 0usize);
    let mut todo: Vec<(usize, bool)> = t.first_ifd().map(|at| (at, true)).into_iter().collect();
    let mut seen = std::collections::HashSet::new();
    while let Some((at, chained)) = todo.pop() {
        if at == 0 || at >= META_MAX || seen.len() >= 64 || !seen.insert(at) {
            continue;
        }
        let Some(next) = t.next_ifd(at) else {
            end = end.max(at + TABLE);
            continue;
        };
        found.push(at);
        for entry in t.entries(at) {
            // An offset past the limit is damage or a tag this reader has no
            // use for; it must not make the reader fetch the whole file.
            if let Some(last) = entry.at.checked_add(entry.len) {
                if last <= META_MAX {
                    end = end.max(last);
                }
            }
            if matches!(entry.tag, SUB_IFDS | tiff::EXIF_IFD | GPS_IFD) {
                todo.extend(t.longs(&entry).into_iter().take(8).map(|ifd| (ifd, false)));
            }
        }
        if chained {
            todo.push((next, true));
        }
    }
    (found, end)
}

/// The JPEG at `offset`, when it is one a viewer can show: a RAW's sensor data
/// may be a (lossless) JPEG too, and a tag may point past the end of the file.
fn embedded(file: &mut File, offset: u64, len: u64, file_len: u64) -> Option<Embedded> {
    if len < 4 || offset.checked_add(len)? > file_len {
        return None;
    }
    let mut src = BufReader::new(file);
    src.seek(SeekFrom::Start(offset)).ok()?;
    let (width, height) = jpeg_size(&mut src)?;
    Some(Embedded {
        offset,
        len,
        width,
        height,
    })
}

/// The size a JPEG's frame header names; `None` for anything but a baseline,
/// extended or progressive one.
fn jpeg_size<R: BufRead + Seek>(src: &mut R) -> Option<(u32, u32)> {
    let mut soi = [0u8; 2];
    src.read_exact(&mut soi).ok()?;
    if soi != [0xFF, 0xD8] {
        return None;
    }
    // Real files have a dozen segments before the frame header.
    for _ in 0..256 {
        let mut marker = [0u8; 2];
        src.read_exact(&mut marker).ok()?;
        if marker[0] != 0xFF {
            return None;
        }
        while marker[1] == 0xFF {
            src.read_exact(&mut marker[1..]).ok()?;
        }
        if matches!(marker[1], 0x01 | 0xD0..=0xD8) {
            continue;
        }
        let mut len = [0u8; 2];
        src.read_exact(&mut len).ok()?;
        let body = i64::from(u16::from_be_bytes(len)) - 2;
        match marker[1] {
            0xC0..=0xC2 => {
                let mut frame = [0u8; 5];
                src.read_exact(&mut frame).ok()?;
                let height = u32::from(u16::from_be_bytes([frame[1], frame[2]]));
                let width = u32::from(u16::from_be_bytes([frame[3], frame[4]]));
                return (width > 0 && height > 0).then_some((width, height));
            }
            0x00 | 0xD9 | 0xDA => return None,
            0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return None,
            _ if body < 0 => return None,
            _ => src.seek_relative(body).ok()?,
        }
    }
    None
}

// --- the makernotes ----------------------------------------------------------------

/// The makers whose makernotes this reader finds its way in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Maker {
    Nikon,
    Sony,
    Fujifilm,
    /// Leica's Panasonic bodies write the same tags.
    Panasonic,
    /// OM System's bodies write the same tags.
    Olympus,
}

/// A makernote: an IFD of the maker's own.
struct Note<'a> {
    maker: Maker,
    t: Tiff<'a>,
    /// Where its IFD is in `t`.
    table: usize,
    /// What its values' offsets count from.
    base: usize,
}

impl<'a> Note<'a> {
    fn of(t: Tiff<'a>) -> Option<Note<'a>> {
        let ifd0 = t.ifd(t.first_ifd()?);
        let exif = usize::try_from(ifd0.get(&tiff::EXIF_IFD)?.first()?).ok()?;
        let (at, len) = t.entry_span(exif, tiff::MAKER_NOTE)?;
        let bytes = t.bytes_at(at, len)?;
        let within = |maker, table, base| Note {
            maker,
            t,
            table,
            base,
        };
        if bytes.starts_with(b"Nikon\0\x02") {
            // A TIFF of its own, ten bytes in.
            let own = Tiff::new(bytes.get(10..)?)?;
            return Some(Note {
                maker: Maker::Nikon,
                t: own,
                table: own.first_ifd()?,
                base: 0,
            });
        }
        if bytes.starts_with(b"FUJIFILM") {
            // Little-endian whatever the file is, and counted from its start.
            let table = u32::from_le_bytes(bytes.get(8..12)?.try_into().ok()?);
            return Some(Note {
                maker: Maker::Fujifilm,
                t: Tiff::little(bytes),
                table: table as usize,
                base: 0,
            });
        }
        if bytes.starts_with(b"Panasonic\0\0\0") {
            return Some(within(Maker::Panasonic, at + 12, 0));
        }
        if bytes.starts_with(b"LEICA\0\0\0") {
            return Some(within(Maker::Panasonic, at + 8, 0));
        }
        // The first Olympus digital cameras ("OLYMP") had neither a preview nor
        // a focus point to say.
        let order = if t.is_little() { b"II" } else { b"MM" };
        for (name, table) in [(b"OLYMPUS\0".as_slice(), 12), (b"OM SYSTEM\0\0\0", 16)] {
            if bytes
                .strip_prefix(name)
                .is_some_and(|rest| rest.starts_with(order))
            {
                return Some(within(Maker::Olympus, at + table, at));
            }
        }
        let make = ifd0.get(&tiff::MAKE).and_then(tiff::Value::text)?;
        make.eq_ignore_ascii_case("SONY").then(|| {
            let named = bytes.starts_with(b"SONY ");
            within(Maker::Sony, if named { at + 12 } else { at }, 0)
        })
    }

    fn entry(&self, table: usize, tag: u16) -> Option<tiff::Entry> {
        self.t
            .entries(table)
            .into_iter()
            .find(|entry| entry.tag == tag)
    }

    fn numbers(&self, table: usize, tag: u16) -> Option<Vec<f64>> {
        self.t.numbers(&self.entry(table, tag)?, self.base)
    }

    fn text(&self, table: usize, tag: u16) -> Option<String> {
        let entry = self.entry(table, tag)?;
        let at = if entry.len > 4 {
            entry.at.checked_add(self.base)?
        } else {
            entry.at
        };
        let bytes = self.t.bytes_at(at, entry.len)?;
        let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
        Some(String::from_utf8_lossy(&bytes[..end]).trim().to_string())
    }

    /// One of an Olympus makernote's own IFDs: its entry holds the offset,
    /// whatever type and count the body gave it.
    fn olympus_ifd(&self, tag: u16) -> Option<usize> {
        if self.maker != Maker::Olympus {
            return None;
        }
        let entry = self.entry(self.table, tag)?;
        self.base.checked_add(self.t.long_at(entry.field)? as usize)
    }
}

const OLYMPUS_EQUIPMENT: u16 = 0x2010;
const OLYMPUS_CAMERA_SETTINGS: u16 = 0x2020;

/// Olympus's preview: (offset, length) in the file.
fn olympus_preview(t: &Tiff) -> Option<(u64, u64)> {
    let note = Note::of(*t)?;
    let settings = t.ifd(note.olympus_ifd(OLYMPUS_CAMERA_SETTINGS)?);
    let first = |tag| settings.get(&tag).and_then(tiff::Value::first);
    Some((note.base as u64 + first(0x0101)?, first(0x0102)?))
}

/// The body's serial number, what keeps the bursts of two identical bodies
/// apart: from the EXIF, else from the makernote. Sony's, Pentax's and
/// Samsung's makernotes are left alone: theirs is encrypted, or is not text.
pub(crate) fn serial(t: &Tiff) -> Option<String> {
    let exif = t.ifd(t.first_ifd()?).get(&tiff::EXIF_IFD)?.first()?;
    let exif = t.ifd(usize::try_from(exif).ok()?);
    let named = exif
        .get(&tiff::BODY_SERIAL_NUMBER)
        .and_then(tiff::Value::text)
        .map(|serial| serial.trim().to_string());
    if let Some(serial) = named.filter(|serial| !serial.is_empty()) {
        return Some(serial);
    }
    let note = Note::of(*t)?;
    let serial = match note.maker {
        // The first digital bodies have it under another tag, as "NO= 1234".
        Maker::Nikon => note
            .text(note.table, 0x001D)
            .or_else(|| note.text(note.table, 0x00A0))?
            .trim_start_matches("NO=")
            .trim()
            .to_string(),
        // The body's number, then the date and place it was made.
        Maker::Fujifilm => {
            let all = note.text(note.table, 0x0010)?;
            all.split("  ").next()?.replace(' ', "")
        }
        Maker::Panasonic => note.text(note.table, 0x0025)?,
        Maker::Olympus => note.text(note.olympus_ifd(OLYMPUS_EQUIPMENT)?, 0x0101)?,
        Maker::Sony => return None,
    };
    let plain = serial.bytes().all(|b| b.is_ascii_graphic() || b == b' ');
    (plain && !serial.is_empty()).then_some(serial)
}

/// The makernote's focus point tags, under exiftool's names and as its `-n`
/// writes them, for [`crate::af::parse`] to make an area of: one set of
/// arithmetic, whichever read the tags. `None` when it has none. Nikon's are
/// laid out anew with every generation, and are left to exiftool.
pub(crate) fn af_tags(t: &Tiff) -> Option<Value> {
    let note = Note::of(*t)?;
    let (make, table, tags): (_, _, &[(u16, &str)]) = match note.maker {
        Maker::Nikon => return None,
        Maker::Sony => (
            "SONY",
            note.table,
            &[
                (0x2027, "FocusLocation"),
                (0x2037, "FocusFrameSize"),
                (0x201B, "FocusMode"),
            ],
        ),
        Maker::Fujifilm => (
            "FUJIFILM",
            note.table,
            &[(0x1023, "FocusPixel"), (0x1021, "FocusMode")],
        ),
        Maker::Panasonic => (
            "Panasonic",
            note.table,
            &[
                (0x004D, "AFPointPosition"),
                (0x000F, "AFAreaMode"),
                (0x0007, "FocusMode"),
            ],
        ),
        Maker::Olympus => (
            "OLYMPUS",
            note.olympus_ifd(OLYMPUS_CAMERA_SETTINGS)?,
            &[(0x0305, "AFPointSelected"), (0x0301, "FocusMode")],
        ),
    };
    let mut record = serde_json::Map::new();
    for (tag, name) in tags {
        let Some(mut values) = note.numbers(table, *tag) else {
            continue;
        };
        // Sony writes three SHORTs as six bytes.
        if *name == "FocusFrameSize" && values.len() == 6 {
            let (low, high) = if note.t.is_little() { (0, 1) } else { (1, 0) };
            values = (0..3)
                .map(|i| values[2 * i + low] + 256.0 * values[2 * i + high])
                .collect();
        }
        // Olympus's first value is always "not recorded".
        if *name == "AFPointSelected" && values.len() == 5 {
            values.remove(0);
        }
        if values.iter().all(|value| value.is_finite()) {
            record.insert((*name).into(), values.into());
        }
    }
    // The first of these is the point; the others only say how to read it.
    record.contains_key(tags[0].1).then(|| {
        record.insert("Make".into(), make.into());
        Value::Object(record)
    })
}

// --- a JPEG with everything in it ----------------------------------------------------

/// The EXIF and the star of the JPEG a RAW file carries whole.
fn from_jpeg(jpeg: &[u8]) -> (Vec<u8>, Option<i64>) {
    jpeg_segments(&mut Cursor::new(jpeg), true)
        .map(|(tiff, rating, _)| (tiff, rating))
        .unwrap_or_default()
}

fn panasonic_header(file: &mut File, len: u64) -> Result<Found> {
    let mut region = read_at(file, 0, len.min(FIRST) as usize)?;
    let entry = Tiff::new(&region)
        .and_then(|t| {
            t.entries(t.first_ifd()?)
                .into_iter()
                .find(|entry| entry.tag == PANASONIC_JPEG)
        })
        .ok_or("no JPEG preview found")?;
    let end = entry
        .at
        .checked_add(entry.len)
        .filter(|end| *end <= META_MAX && *end as u64 <= len)
        .ok_or("its preview runs past the end of the file")?;
    if end > region.len() {
        let more = read_at(file, region.len() as u64, end - region.len())?;
        region.extend_from_slice(&more);
    }
    let (tiff, inside) = from_jpeg(&region[entry.at..end]);
    // A program that rates the file leaves the JPEG alone and writes a packet
    // of its own into the RAW's IFD0.
    let xmp_rating = Tiff::new(&region)
        .and_then(|t| packet_rating(file, &t))
        .or(inside);
    Ok(Found {
        tiff,
        jpegs: embedded(file, entry.at as u64, entry.len as u64, len)
            .into_iter()
            .collect(),
        region: Some(region),
        xmp_rating,
    })
}

fn fujifilm_header(file: &mut File, len: u64) -> Result<Found> {
    let head = read_at(file, 0, len.min(FIRST) as usize)?;
    if !head.starts_with(b"FUJIFILMCCD-RAW ") {
        return Err("not a RAF file".into());
    }
    let long = |at: usize| {
        head.get(at..at + 4)
            .map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    };
    let (Some(offset), Some(size)) = (long(84), long(88)) else {
        return Err("RAF: truncated header".into());
    };
    let jpeg = embedded(file, offset.into(), size.into(), len);
    // Its EXIF and XMP sit at the JPEG's start, in the first read.
    let (tiff, xmp_rating) = head
        .get(offset as usize..)
        .map(from_jpeg)
        .unwrap_or_default();
    Ok(Found {
        tiff,
        region: None,
        jpegs: jpeg.into_iter().collect(),
        xmp_rating,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    /// A little-endian TIFF put together piece by piece: every IFD, value and
    /// JPEG goes to the end, and what points at it is written after it.
    struct Build(Vec<u8>);

    impl Build {
        fn new(magic: &[u8; 4]) -> Build {
            let mut out = magic.to_vec();
            out.extend_from_slice(&[0; 4]);
            Build(out)
        }

        fn put(&mut self, bytes: &[u8]) -> u32 {
            let at = self.0.len() as u32;
            self.0.extend_from_slice(bytes);
            at
        }

        /// An IFD of (tag, type, count, value field) entries.
        fn ifd(&mut self, entries: &[(u16, u16, u32, u32)], next: u32) -> u32 {
            let mut out = (entries.len() as u16).to_le_bytes().to_vec();
            for (tag, kind, count, value) in entries {
                out.extend_from_slice(&tag.to_le_bytes());
                out.extend_from_slice(&kind.to_le_bytes());
                out.extend_from_slice(&count.to_le_bytes());
                out.extend_from_slice(&value.to_le_bytes());
            }
            out.extend_from_slice(&next.to_le_bytes());
            self.put(&out)
        }

        fn done(mut self, ifd0: u32) -> Vec<u8> {
            self.0[4..8].copy_from_slice(&ifd0.to_le_bytes());
            self.0
        }
    }

    /// The start of a JPEG of this size, with a comment before the frame
    /// header as real ones have; `sof` is its kind of coding.
    fn jpeg(width: u16, height: u16, sof: u8) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xFE, 0, 6, b'n', b'o', b't', b'e'];
        out.extend_from_slice(&[0xFF, sof, 0, 17, 8]);
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&[3, 1, 0x22, 0, 2, 0x11, 1, 3, 0x11, 1, 0xFF, 0xD9]);
        out
    }

    /// `bytes` as a file, gone with the test.
    struct Temp(PathBuf);

    impl Temp {
        fn new(name: &str, bytes: &[u8]) -> Temp {
            let path = std::env::temp_dir().join(format!("conrod-{}-{name}", std::process::id()));
            std::fs::write(&path, bytes).unwrap();
            Temp(path)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }

    fn found(name: &str, layout: Layout, bytes: &[u8]) -> Result<Found> {
        let temp = Temp::new(name, bytes);
        header(
            &mut File::open(&temp.0).unwrap(),
            layout,
            bytes.len() as u64,
        )
    }

    /// A NEF as Nikon lays it out: a thumbnail in IFD0, two JPEGs and the
    /// sensor data in SubIFDs. The sensor data here is a lossless JPEG.
    fn nef() -> Vec<u8> {
        let mut b = Build::new(b"II*\0");
        let mut spans = Vec::new();
        for (w, h, sof) in [(1620, 1080, 0xC0), (7360, 4912, 0xC0), (7380, 4928, 0xC3)] {
            let bytes = jpeg(w, h, sof);
            let at = b.put(&bytes);
            spans.push(b.ifd(
                &[
                    (JPEG_OFFSET, 4, 1, at),
                    (JPEG_LENGTH, 4, 1, bytes.len() as u32),
                ],
                0,
            ));
        }
        let subs: Vec<u8> = spans.iter().flat_map(|at| at.to_le_bytes()).collect();
        let subs = b.put(&subs);
        let ifd0 = b.ifd(&[(tiff::ORIENTATION, 3, 1, 8), (SUB_IFDS, 4, 3, subs)], 0);
        b.done(ifd0)
    }

    #[test]
    fn the_largest_jpeg_is_judged_and_a_small_one_shown() {
        let found = found("a.nef", Layout::Tiff, &nef()).unwrap();
        let sizes: Vec<_> = found.jpegs.iter().map(|j| (j.width, j.height)).collect();
        assert_eq!(
            sizes,
            [(7360, 4912), (1620, 1080)],
            "sensor data is no picture"
        );
        assert_eq!(full(&found.jpegs).unwrap().width, 7360);
        assert_eq!(small(&found.jpegs).unwrap().width, 1620);
    }

    #[test]
    fn a_thumbnail_is_not_judged_and_the_reason_is_said() {
        let of = |width| Embedded {
            offset: 0,
            len: 9,
            width,
            height: 480,
        };
        let refused = full(&[of(640)]).unwrap_err();
        assert!(refused.contains("640 by 480"), "{refused}");
        assert_eq!(full(&[of(1000)]), Ok(of(1000)));
        assert!(full(&[]).is_err());
        assert_eq!(
            small(&[of(640)]),
            Some(of(640)),
            "a look may be at anything"
        );
        assert_eq!(small(&[]), None);
    }

    #[test]
    fn metadata_past_the_first_read_is_fetched() {
        let mut b = Build::new(b"II*\0");
        b.put(&vec![0; FIRST as usize + 100_000]);
        let serial = b.put(b"6003812\0");
        let exif = b.ifd(&[(tiff::BODY_SERIAL_NUMBER, 2, 8, serial)], 0);
        let ifd0 = b.ifd(&[(tiff::EXIF_IFD, 4, 1, exif)], 0);
        let found = found("far.nef", Layout::Tiff, &b.done(ifd0)).unwrap();
        let t = Tiff::new(&found.tiff).unwrap();
        assert_eq!(super::serial(&t).as_deref(), Some("6003812"));
    }

    /// An Olympus file: its makernote counts from its own start and holds the
    /// settings, the equipment and the preview.
    fn orf(focus_mode: u32) -> Vec<u8> {
        let mut note = b"OLYMPUS\0II\x03\0".to_vec();
        let at = |note: &Vec<u8>| note.len() as u32;
        let ifd = |note: &mut Vec<u8>, entries: &[(u16, u16, u32, u32)]| {
            let mut b = Build(std::mem::take(note));
            let at = b.ifd(entries, 0);
            *note = b.0;
            at
        };
        // The main table comes first, straight after the header.
        let main = [(0x2010u16, 13u16, 1u32, 0u32), (0x2020, 13, 1, 0)];
        ifd(&mut note, &main);
        let serial = at(&note);
        note.extend_from_slice(b"BHP123456   \0");
        let equipment = ifd(&mut note, &[(0x0101, 2, 13, serial)]);
        let point = at(&note);
        for (n, d) in [(0i32, 0i32), (1, 4), (3, 4), (1, 4), (3, 4)] {
            note.extend_from_slice(&n.to_le_bytes());
            note.extend_from_slice(&d.to_le_bytes());
        }
        let picture = jpeg(3200, 2400, 0xC0);
        let preview = at(&note);
        note.extend_from_slice(&picture);
        let settings = ifd(
            &mut note,
            &[
                (0x0101, 4, 1, preview),
                (0x0102, 4, 1, picture.len() as u32),
                (0x0301, 3, 1, focus_mode),
                (0x0305, 10, 5, point),
            ],
        );
        note[12 + 2 + 8..12 + 2 + 12].copy_from_slice(&equipment.to_le_bytes());
        note[12 + 14 + 8..12 + 14 + 12].copy_from_slice(&settings.to_le_bytes());

        let mut b = Build::new(b"IIRO");
        let place = b.put(&note);
        let exif = b.ifd(&[(tiff::MAKER_NOTE, 7, note.len() as u32, place)], 0);
        let ifd0 = b.ifd(&[(tiff::EXIF_IFD, 4, 1, exif)], 0);
        b.done(ifd0)
    }

    #[test]
    fn an_olympus_makernote_gives_the_preview_the_serial_and_the_point() {
        let found = found("a.orf", Layout::Tiff, &orf(0)).unwrap();
        assert_eq!(full(&found.jpegs).unwrap().width, 3200);
        let t = Tiff::new(&found.tiff).unwrap();
        assert_eq!(serial(&t).as_deref(), Some("BHP123456"));
        let area = |bytes: &[u8]| {
            let t = Tiff::new(bytes).unwrap();
            crate::af::parse(&af_tags(&t).unwrap(), (3200, 2400), 1)
        };
        let point = area(&found.tiff).unwrap();
        assert!(((point.x1 + point.x2) / 2.0 - 0.25).abs() < 1e-9);
        assert!(((point.y1 + point.y2) / 2.0 - 0.75).abs() < 1e-9);
        assert_eq!(
            area(&orf(10)),
            None,
            "focused by hand: the point says nothing"
        );
    }

    /// A JPEG as Panasonic and Fujifilm embed it: EXIF, then the picture.
    fn jpeg_with_exif() -> Vec<u8> {
        let mut b = Build::new(b"II*\0");
        let ifd0 = b.ifd(&[(tiff::ORIENTATION, 3, 1, 6)], 0);
        let exif = b.done(ifd0);
        let mut out = vec![0xFF, 0xD8, 0xFF, 0xE1];
        out.extend_from_slice(&(exif.len() as u16 + 8).to_be_bytes());
        out.extend_from_slice(b"Exif\0\0");
        out.extend_from_slice(&exif);
        out.extend_from_slice(&jpeg(1920, 1440, 0xC0)[2..]);
        out
    }

    #[test]
    fn a_whole_jpeg_inside_brings_its_own_exif() {
        let picture = jpeg_with_exif();
        let mut b = Build::new(b"IIU\0");
        let at = b.put(&picture);
        let ifd0 = b.ifd(&[(PANASONIC_JPEG, 7, picture.len() as u32, at)], 0);
        let rw2 = b.done(ifd0);

        let mut raf = b"FUJIFILMCCD-RAW 0201FF383501".to_vec();
        raf.resize(84, 0);
        raf.extend_from_slice(&100u32.to_be_bytes());
        raf.extend_from_slice(&(picture.len() as u32).to_be_bytes());
        raf.resize(100, 0);
        raf.extend_from_slice(&picture);

        for (name, layout, bytes) in [
            ("a.rw2", Layout::Panasonic, rw2),
            ("a.raf", Layout::Fujifilm, raf),
        ] {
            let found = found(name, layout, &bytes).unwrap();
            assert_eq!(full(&found.jpegs).unwrap().width, 1920, "{name}");
            let t = Tiff::new(&found.tiff).unwrap();
            let ifd0 = t.ifd(t.first_ifd().unwrap());
            let turned = ifd0.get(&tiff::ORIENTATION).and_then(tiff::Value::first);
            assert_eq!(turned, Some(6), "{name}");
        }
    }

    #[test]
    fn a_damaged_file_is_an_error_or_a_smaller_answer_never_a_panic() {
        let mut whole = Vec::new();
        whole.push((Layout::Tiff, nef()));
        whole.push((Layout::Tiff, orf(0)));
        let picture = jpeg_with_exif();
        let mut b = Build::new(b"IIU\0");
        let at = b.put(&picture);
        let ifd0 = b.ifd(&[(PANASONIC_JPEG, 7, picture.len() as u32, at)], 0);
        whole.push((Layout::Panasonic, b.done(ifd0)));
        for (layout, bytes) in whole {
            // Every byte in turn, at the values that make the largest and the
            // most negative offsets, then every length the file can be cut to.
            let read = |bytes: &[u8]| {
                if let Ok(found) = found("hurt", layout, bytes) {
                    if let Some(t) = Tiff::new(&found.tiff) {
                        let _ = (serial(&t), af_tags(&t));
                    }
                }
            };
            for at in 0..bytes.len() {
                for value in [0x00, 0x7F, 0x80, 0xFF] {
                    let mut hurt = bytes.clone();
                    hurt[at] = value;
                    read(&hurt);
                }
                read(&bytes[..at]);
            }
        }
    }
}
