//! Just enough TIFF to read an IFD: the handful of tags a cull needs from a
//! CR2's header, a CR3's CMT boxes or a JPEG's EXIF segment.

use std::collections::HashMap;

pub const MAKE: u16 = 0x010F;
pub const MODEL: u16 = 0x0110;
pub const ORIENTATION: u16 = 0x0112;
pub const RATING: u16 = 0x4746;
pub const STRIP_OFFSETS: u16 = 0x0111;
pub const STRIP_BYTE_COUNTS: u16 = 0x0117;
pub const EXIF_IFD: u16 = 0x8769;
/// The EXIF IFD's makernote: a maker-specific blob, here Canon's own IFD.
pub const MAKER_NOTE: u16 = 0x927C;
pub const DATE_TIME: u16 = 0x0132;
pub const DATE_TIME_ORIGINAL: u16 = 0x9003;
pub const DATE_TIME_DIGITIZED: u16 = 0x9004;
pub const SUB_SEC_TIME: u16 = 0x9290;
pub const SUB_SEC_TIME_ORIGINAL: u16 = 0x9291;
pub const SUB_SEC_TIME_DIGITIZED: u16 = 0x9292;
pub const BODY_SERIAL_NUMBER: u16 = 0xA431;
pub const LENS_MODEL: u16 = 0xA434;
pub const EXPOSURE_TIME: u16 = 0x829A;
pub const FNUMBER: u16 = 0x829D;
pub const ISO: u16 = 0x8827;
pub const EXPOSURE_BIAS: u16 = 0x9204;
pub const FOCAL_LENGTH: u16 = 0x920A;
/// EXIF "SubjectDistance", in metres. Canon bodies leave it unset and put the
/// focus distance in their own makernote arrays instead.
pub const SUBJECT_DISTANCE: u16 = 0x9206;

/// One RATIONAL as numerator over denominator. TIFF rationals are unsigned;
/// the signed variant is folded in here because only its value is wanted.
pub type Ratio = (i32, i32);

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(String),
    Numbers(Vec<u64>),
    Ratios(Vec<Ratio>),
    UnsignedRatios(Vec<(u32, u32)>),
}

impl Value {
    pub fn text(&self) -> Option<&str> {
        match self {
            Value::Text(s) => Some(s),
            _ => None,
        }
    }

    pub fn first(&self) -> Option<u64> {
        match self {
            Value::Numbers(n) => n.first().copied(),
            _ => None,
        }
    }

    /// The first RATIONAL as a float, or `None` when it is absent or its
    /// denominator is zero (some bodies write 0/0 for "unknown").
    pub fn ratio(&self) -> Option<f64> {
        match self {
            Value::Ratios(r) => r.first().and_then(|&(n, d)| {
                if d == 0 {
                    None
                } else {
                    Some(f64::from(n) / f64::from(d))
                }
            }),
            Value::UnsignedRatios(r) => r.first().and_then(|&(n, d)| {
                if d == 0 {
                    None
                } else {
                    Some(f64::from(n) / f64::from(d))
                }
            }),
            _ => None,
        }
    }
}

/// A run of bytes longer than this is a blob, not a value to decode.
const BLOB: usize = 4096;

/// One entry of an IFD, as far as its table goes: its value may lie outside
/// the buffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub tag: u16,
    pub kind: u16,
    /// Where the entry's own four-byte value field sits.
    pub field: usize,
    /// Where its value's bytes sit: the field itself, or where it points.
    pub at: usize,
    /// How many bytes the value has.
    pub len: usize,
}

/// A TIFF structure held in memory: `buf` starts at the byte-order mark.
#[derive(Clone, Copy)]
pub struct Tiff<'a> {
    buf: &'a [u8],
    little: bool,
}

impl<'a> Tiff<'a> {
    pub fn new(buf: &'a [u8]) -> Option<Tiff<'a>> {
        let little = match buf.get(0..2)? {
            b"II" => true,
            b"MM" => false,
            _ => return None,
        };
        Some(Tiff { buf, little })
    }

    /// A little-endian structure without a header of its own, for a makernote
    /// whose offsets count from its start.
    pub fn little(buf: &'a [u8]) -> Tiff<'a> {
        Tiff { buf, little: true }
    }

    /// `len` bytes at `at`, or `None` if they are not all in the buffer.
    /// Offsets and counts come from the file, so the sum is checked.
    fn slice(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.buf.get(at..at.checked_add(len)?)
    }

    fn u16_at(&self, at: usize) -> Option<u16> {
        let b: [u8; 2] = self.slice(at, 2)?.try_into().ok()?;
        Some(if self.little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        })
    }

    fn u32_at(&self, at: usize) -> Option<u32> {
        let b: [u8; 4] = self.slice(at, 4)?.try_into().ok()?;
        Some(if self.little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        })
    }

    /// Offset of the first IFD, from the header.
    pub fn first_ifd(&self) -> Option<usize> {
        self.u32_at(4).map(|v| v as usize)
    }

    /// Whether multi-byte values are little-endian.
    pub fn is_little(&self) -> bool {
        self.little
    }

    /// Where `tag`'s value bytes sit in the buffer: (offset, length). Works for
    /// any entry type, so it reaches the blobs [`Tiff::ifd`] does not decode (a
    /// makernote, a Canon info array). `None` when the tag is missing or its
    /// bytes are not all inside the buffer.
    pub fn entry_span(&self, ifd: usize, tag: u16) -> Option<(usize, usize)> {
        let count = self.u16_at(ifd)?;
        for i in 0..usize::from(count) {
            let entry = ifd.checked_add(2usize.checked_add(i.checked_mul(12)?)?)?;
            if self.u16_at(entry)? != tag {
                continue;
            }
            let kind = self.u16_at(entry.checked_add(2)?)?;
            let n = self.u32_at(entry.checked_add(4)?)? as usize;
            let width = match kind {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 => 4,
                5 | 10 | 12 => 8,
                _ => return None,
            };
            let len = n.checked_mul(width)?;
            let at = if len <= 4 {
                entry.checked_add(8)?
            } else {
                self.u32_at(entry.checked_add(8)?)? as usize
            };
            self.slice(at, len)?;
            return Some((at, len));
        }
        None
    }

    /// Every entry of the IFD at `ifd`, of any type this reader knows the width
    /// of, wherever its value is.
    pub fn entries(&self, ifd: usize) -> Vec<Entry> {
        let count = self.u16_at(ifd).map_or(0, usize::from);
        (0..count)
            .map_while(|i| {
                let entry = ifd.checked_add(2 + i * 12)?;
                let field = entry.checked_add(8)?;
                Some((
                    self.u16_at(entry)?,
                    self.u16_at(entry + 2)?,
                    self.u32_at(entry + 4)? as usize,
                    self.u32_at(field)? as usize,
                    field,
                ))
            })
            .filter_map(|(tag, kind, n, value, field)| {
                let width = match kind {
                    1 | 2 | 6 | 7 => 1,
                    3 | 8 => 2,
                    4 | 9 | 11 | 13 => 4,
                    5 | 10 | 12 => 8,
                    _ => return None,
                };
                let len = n.checked_mul(width)?;
                Some(Entry {
                    tag,
                    kind,
                    field,
                    at: if len <= 4 { field } else { value },
                    len,
                })
            })
            .collect()
    }

    /// The offsets an entry of LONGs (or IFD pointers) holds, as far as they
    /// are in the buffer.
    pub fn longs(&self, entry: &Entry) -> Vec<usize> {
        if !matches!(entry.kind, 4 | 13) {
            return Vec::new();
        }
        (0..entry.len / 4)
            .map_while(|i| self.u32_at(entry.at.checked_add(i * 4)?))
            .map(|offset| offset as usize)
            .collect()
    }

    /// The numbers an entry holds, whatever their type, when they are all in the
    /// buffer. `base` is what its offset counts from, zero but in some
    /// makernotes. A rational over zero ("not recorded") is not a number.
    pub fn numbers(&self, entry: &Entry, base: usize) -> Option<Vec<f64>> {
        let at = if entry.len > 4 {
            entry.at.checked_add(base)?
        } else {
            entry.at
        };
        let bytes = self.slice(at, entry.len)?;
        // Every place below is inside the slice just taken.
        let places = |width: usize| (at..at + entry.len / width * width).step_by(width);
        let long = |at: usize| self.u32_at(at).unwrap_or_default();
        let short = |at: usize| self.u16_at(at).unwrap_or_default();
        let signed = |at: usize| long(at) as i32;
        Some(match entry.kind {
            1 | 7 => bytes.iter().map(|b| f64::from(*b)).collect(),
            3 => places(2).map(|at| short(at).into()).collect(),
            8 => places(2).map(|at| (short(at) as i16).into()).collect(),
            4 | 13 => places(4).map(|at| long(at).into()).collect(),
            9 => places(4).map(|at| signed(at).into()).collect(),
            5 => places(8)
                .map(|at| f64::from(long(at)) / f64::from(long(at + 4)))
                .collect(),
            10 => places(8)
                .map(|at| f64::from(signed(at)) / f64::from(signed(at + 4)))
                .collect(),
            _ => return None,
        })
    }

    /// `len` bytes at `at`, or `None` if they are not all in the buffer.
    pub fn bytes_at(&self, at: usize, len: usize) -> Option<&'a [u8]> {
        self.slice(at, len)
    }

    /// The u32 at `at`, in the buffer's byte order.
    pub fn long_at(&self, at: usize) -> Option<u32> {
        self.u32_at(at)
    }

    /// Where the IFD after the one at `offset` starts (0 when there is none),
    /// or `None` when the IFD's table runs past the end of the buffer.
    pub fn next_ifd(&self, offset: usize) -> Option<usize> {
        let count = usize::from(self.u16_at(offset)?);
        let at = offset.checked_add(2)?.checked_add(count.checked_mul(12)?)?;
        self.u32_at(at).map(|next| next as usize)
    }

    /// Whether the IFD at `ifd` has an entry for `tag`, wherever its value is.
    pub fn has_entry(&self, ifd: usize, tag: u16) -> bool {
        let Some(count) = self.u16_at(ifd) else {
            return false;
        };
        (0..usize::from(count)).any(|i| {
            ifd.checked_add(2 + i * 12)
                .and_then(|entry| self.u16_at(entry))
                == Some(tag)
        })
    }

    /// Every entry of the IFD at `offset` that is ASCII or an unsigned
    /// integer; other types are not needed and are skipped, and so is a blob
    /// (a makernote, a preview), which [`Tiff::entry_span`] finds.
    pub fn ifd(&self, offset: usize) -> HashMap<u16, Value> {
        let mut out = HashMap::new();
        let Some(count) = self.u16_at(offset) else {
            return out;
        };
        for i in 0..usize::from(count) {
            let Some(entry) = offset.checked_add(2 + i * 12) else {
                break;
            };
            let (Some(tag), Some(kind), Some(n)) = (
                self.u16_at(entry),
                self.u16_at(entry + 2),
                self.u32_at(entry + 4),
            ) else {
                break;
            };
            let n = n as usize;
            let width = match kind {
                1 | 7 if n > BLOB => continue,
                1 | 2 | 7 => 1,
                3 => 2,
                4 => 4,
                5 | 10 => 8,
                _ => continue,
            };
            let at = if n.saturating_mul(width) <= 4 {
                entry + 8
            } else {
                match self.u32_at(entry + 8) {
                    Some(v) => v as usize,
                    None => continue,
                }
            };
            // A count larger than the buffer can hold would only spin through
            // reads that all miss.
            let n = if matches!(kind, 3..=5 | 10) {
                n.min(self.buf.len().saturating_sub(at) / width)
            } else {
                n
            };
            let value = match kind {
                2 => {
                    let Some(bytes) = self.slice(at, n) else {
                        continue;
                    };
                    let text = String::from_utf8_lossy(bytes);
                    Value::Text(text.trim_end_matches('\0').trim().to_string())
                }
                3 => Value::Numbers(
                    (0..n)
                        .filter_map(|k| self.u16_at(at + k * 2))
                        .map(u64::from)
                        .collect(),
                ),
                4 => Value::Numbers(
                    (0..n)
                        .filter_map(|k| self.u32_at(at + k * 4))
                        .map(u64::from)
                        .collect(),
                ),
                // RATIONAL: two u32 per value, numerator first.
                5 => Value::UnsignedRatios(
                    (0..n)
                        .filter_map(|k| {
                            let (num, den) =
                                (self.u32_at(at + k * 8)?, self.u32_at(at + k * 8 + 4)?);
                            Some((num, den))
                        })
                        .collect(),
                ),
                // SRATIONAL: the same, signed, which is how exposure bias is
                // written (negative for underexposure).
                10 => Value::Ratios(
                    (0..n)
                        .filter_map(|k| {
                            let (num, den) =
                                (self.u32_at(at + k * 8)?, self.u32_at(at + k * 8 + 4)?);
                            Some((num as i32, den as i32))
                        })
                        .collect(),
                ),
                _ => Value::Numbers(
                    self.slice(at, n)
                        .map(|b| b.iter().map(|&x| u64::from(x)).collect())
                        .unwrap_or_default(),
                ),
            };
            out.insert(tag, value);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Little-endian TIFF whose IFD0 holds one entry of `kind` with `count`
    /// values at `value` (an offset when they do not fit inline).
    fn one_entry(kind: u16, count: u32, value: u32) -> Vec<u8> {
        let mut out = b"II".to_vec();
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&ORIENTATION.to_le_bytes());
        out.extend_from_slice(&kind.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&value.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out
    }

    #[test]
    fn a_count_far_past_the_buffer_does_not_spin_or_panic() {
        for kind in [1, 2, 3, 4, 5, 7, 10] {
            for value in [0, 26, u32::MAX] {
                let bytes = one_entry(kind, u32::MAX, value);
                let t = Tiff::new(&bytes).unwrap();
                // Returns at once, whatever it finds.
                let _ = t.ifd(8);
            }
        }
    }

    #[test]
    fn an_ifd_offset_at_the_end_of_the_address_space_is_empty() {
        let bytes = one_entry(3, 1, 1);
        let t = Tiff::new(&bytes).unwrap();
        assert!(t.ifd(usize::MAX).is_empty());
        assert!(t.ifd(usize::MAX - 3).is_empty());
    }

    #[test]
    fn entry_span_survives_hostile_counts_and_offsets() {
        for kind in [1, 3, 4, 5, 7, 10, 12, 99] {
            for count in [0, 1, 2, u32::MAX] {
                for value in [0, 26, u32::MAX] {
                    let bytes = one_entry(kind, count, value);
                    let t = Tiff::new(&bytes).unwrap();
                    let _ = t.entry_span(8, ORIENTATION);
                    let _ = t.entry_span(usize::MAX, ORIENTATION);
                    let _ = t.entry_span(usize::MAX - 5, ORIENTATION);
                }
            }
        }
    }

    #[test]
    fn entry_span_locates_inline_and_pointed_values() {
        let bytes = one_entry(3, 1, 6);
        let t = Tiff::new(&bytes).unwrap();
        // One SHORT sits inline in the entry's value field.
        assert_eq!(t.entry_span(8, ORIENTATION), Some((18, 2)));
        assert_eq!(t.entry_span(8, MODEL), None);
        // Eight bytes at offset 8 are in the buffer; eight at 30 are not.
        let t8 = one_entry(1, 8, 8);
        assert_eq!(
            Tiff::new(&t8).unwrap().entry_span(8, ORIENTATION),
            Some((8, 8))
        );
        let far = one_entry(1, 8, 30);
        assert_eq!(Tiff::new(&far).unwrap().entry_span(8, ORIENTATION), None);
    }

    #[test]
    fn a_short_value_is_still_read() {
        let bytes = one_entry(3, 1, 6);
        let t = Tiff::new(&bytes).unwrap();
        assert_eq!(t.ifd(8).get(&ORIENTATION).and_then(Value::first), Some(6));
    }

    #[test]
    fn unsigned_rational_above_i32_max_does_not_turn_negative() {
        let mut bytes = one_entry(5, 1, 26);
        bytes.extend_from_slice(&3_000_000_000u32.to_le_bytes());
        bytes.extend_from_slice(&1_000_000_000u32.to_le_bytes());
        let t = Tiff::new(&bytes).unwrap();
        assert_eq!(t.ifd(8).get(&ORIENTATION).and_then(Value::ratio), Some(3.0));
    }
}
