//! Shot data: EXIF metadata per frame, formatted once for every reader.
//!
//! Port of `frontend/src/lib/shot.mjs`. Every value is optional: a file with no
//! EXIF yields `None`, never the word "null". Times are read in UTC because
//! EXIF carries no zone, and the words are fixed English so a shoot reads the
//! same on every machine.

use crate::i18n::{fmt_number, tx, utc_parts, MONTHS};
use crate::types::Frame;

/// One label/value line in the full-frame viewer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShotRow {
    pub label: String,
    pub value: String,
}

/// 5.60 -> "5.6", 4.00 -> "4": one decimal at most, no padded zero.
pub(crate) fn trim1(value: f64) -> String {
    let rounded = (value * 10.0).round() / 10.0;
    if rounded.fract() == 0.0 {
        (rounded as i64).to_string()
    } else {
        format!("{rounded:.1}")
    }
}

fn text(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    if value.is_empty() {
        None
    } else {
        Some(value.to_string())
    }
}

/// The shutter as a fraction below half a second: "1/1000", else "0.5 s".
fn shutter_label(seconds: Option<f64>) -> Option<String> {
    let seconds = seconds?;
    if !seconds.is_finite() || seconds <= 0.0 {
        return None;
    }
    if seconds < 0.5 {
        Some(format!("1/{}", (1.0 / seconds).round() as i64))
    } else {
        Some(format!("{} s", trim1(seconds)))
    }
}

/// "1/1000 s", "0.5 s", "1.3 s"; `None` without a usable exposure time.
pub fn format_shutter(seconds: Option<f64>) -> Option<String> {
    let label = shutter_label(seconds)?;
    if label.starts_with("1/") {
        Some(format!("{label} s"))
    } else {
        Some(label)
    }
}

/// "ƒ/5.6", "ƒ/4"; `None` without a usable f-number.
pub fn format_aperture(f: Option<f64>) -> Option<String> {
    match f {
        Some(value) if value.is_finite() && value > 0.0 => Some(format!("ƒ/{}", trim1(value))),
        _ => None,
    }
}

/// "400 mm", "24 mm"; `None` without a focal length.
pub fn format_focal(mm: Option<f64>) -> Option<String> {
    match mm {
        Some(value) if value.is_finite() && value > 0.0 => Some(format!("{} mm", trim1(value))),
        _ => None,
    }
}

const BYTE_UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];

/// "24.3 MB", "12.4 GB"; whole units from 100 up, so a card line stays short.
pub fn format_bytes(bytes: Option<f64>) -> Option<String> {
    let value = bytes?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    let mut unit = 0usize;
    let mut n = value;
    while n >= 1024.0 && unit < BYTE_UNITS.len() - 1 {
        n /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        return Some(format!("{} B", fmt_number(n.round())));
    }
    let number = if n < 100.0 {
        trim1(n)
    } else {
        fmt_number(n.round())
    };
    Some(format!("{number} {}", BYTE_UNITS[unit]))
}

/// "+0.3 EV", "0.0 EV", "−0.7 EV"; the sign is explicit except at zero.
pub fn format_ev(ev: Option<f64>) -> Option<String> {
    let value = ev?;
    if !value.is_finite() {
        return None;
    }
    let sign = if value > 0.0 {
        "+"
    } else if value < 0.0 {
        "−"
    } else {
        ""
    };
    Some(format!("{sign}{:.1} EV", value.abs()))
}

/// "12.5 m", "3 m", "1.2 km" past a kilometre; `None` without a distance.
pub fn format_distance(m: Option<f64>) -> Option<String> {
    let value = m?;
    if !value.is_finite() || value < 0.0 {
        return None;
    }
    if value >= 1000.0 {
        Some(format!("{} km", trim1(value / 1000.0)))
    } else {
        Some(format!("{} m", trim1(value)))
    }
}

/// A short UTC date and time in fixed English words; `None` without an epoch.
pub fn format_taken(epoch: Option<f64>) -> Option<String> {
    let value = epoch?;
    if value <= 0.0 {
        return None;
    }
    let (year, month, day, hour, minute, _) = utc_parts(value)?;
    Some(format!(
        "{day} {} {year}, {hour:02}:{minute:02}",
        MONTHS[(month - 1) as usize]
    ))
}

/// "45 min", "2 h 14 min", "3 d 2 h"; `None` for no duration.
pub fn format_duration(seconds: Option<f64>) -> Option<String> {
    let value = seconds?;
    if !value.is_finite() || value <= 0.0 {
        return None;
    }
    let minutes = (value / 60.0).round() as i64;
    if minutes < 60 {
        return Some(format!("{minutes} min"));
    }
    let hours = minutes / 60;
    if hours < 24 {
        let rest = minutes % 60;
        return Some(if rest > 0 {
            format!("{hours} h {rest} min")
        } else {
            format!("{hours} h")
        });
    }
    Some(format!("{} d {} h", hours / 24, hours % 24))
}

/// The frame's shot details, present values only, in the viewer's order.
pub fn shot_rows(frame: Option<&Frame>) -> Vec<ShotRow> {
    let Some(frame) = frame else {
        return Vec::new();
    };
    fn push(rows: &mut Vec<ShotRow>, label: &str, value: Option<String>) {
        if let Some(value) = value {
            if !value.is_empty() {
                rows.push(ShotRow {
                    label: label.to_string(),
                    value,
                });
            }
        }
    }
    let mut rows = Vec::new();
    push(&mut rows, tx("Camera"), text(frame.camera.as_deref()));
    push(&mut rows, tx("Lens"), text(frame.lens.as_deref()));
    push(
        &mut rows,
        tx("Focal length"),
        format_focal(frame.focal_length),
    );
    push(&mut rows, tx("Aperture"), format_aperture(frame.f_number));
    push(
        &mut rows,
        tx("Shutter"),
        format_shutter(frame.exposure_time),
    );
    push(
        &mut rows,
        tx("ISO"),
        frame.iso.map(|iso| fmt_number(iso as f64)),
    );
    push(
        &mut rows,
        tx("Exposure bias"),
        format_ev(frame.exposure_bias),
    );
    push(
        &mut rows,
        tx("Focus distance"),
        format_distance(frame.focus_distance),
    );
    push(
        &mut rows,
        tx("File size"),
        format_bytes(frame.file_size.map(|size| size as f64)),
    );
    push(&mut rows, tx("Taken"), format_taken(frame.taken_at));
    rows
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;

    fn taken_2026() -> f64 {
        // 2026-10-08 07:40 UTC, as epoch seconds.
        1_791_445_200.0
    }

    #[test]
    fn a_shutter_reads_as_a_fraction_then_as_seconds() {
        __reset_for_tests();
        assert_eq!(format_shutter(Some(0.001)).as_deref(), Some("1/1000 s"));
        assert_eq!(format_shutter(Some(0.5)).as_deref(), Some("0.5 s"));
        assert_eq!(format_shutter(Some(1.3)).as_deref(), Some("1.3 s"));
        assert_eq!(format_shutter(Some(0.0)), None);
        assert_eq!(format_shutter(None), None);
    }

    #[test]
    fn an_aperture_a_focal_length_and_a_byte_count_read_in_camera_words() {
        __reset_for_tests();
        assert_eq!(format_aperture(Some(5.6)).as_deref(), Some("ƒ/5.6"));
        assert_eq!(format_aperture(Some(4.0)).as_deref(), Some("ƒ/4"));
        assert_eq!(format_aperture(None), None);
        assert_eq!(format_focal(Some(400.0)).as_deref(), Some("400 mm"));
        assert_eq!(format_focal(Some(24.0)).as_deref(), Some("24 mm"));
        assert_eq!(format_focal(Some(0.0)), None);
        assert_eq!(
            format_bytes(Some((24.3 * 1024.0f64.powi(2)).round())).as_deref(),
            Some("24.3 MB")
        );
        assert_eq!(
            format_bytes(Some((12.4 * 1024.0f64.powi(3)).round())).as_deref(),
            Some("12.4 GB")
        );
        assert_eq!(format_bytes(None), None);
    }

    #[test]
    fn exposure_bias_keeps_its_sign_distance_and_taken_time_stay_short() {
        __reset_for_tests();
        assert_eq!(format_ev(Some(0.3)).as_deref(), Some("+0.3 EV"));
        assert_eq!(format_ev(Some(0.0)).as_deref(), Some("0.0 EV"));
        assert_eq!(format_ev(Some(-0.7)).as_deref(), Some("−0.7 EV"));
        assert_eq!(format_ev(Some(-0.0)).as_deref(), Some("0.0 EV"));
        assert_eq!(format_ev(None), None);
        assert_eq!(format_distance(Some(12.5)).as_deref(), Some("12.5 m"));
        assert_eq!(format_distance(Some(3.0)).as_deref(), Some("3 m"));
        assert_eq!(format_distance(None), None);
        assert!(format_taken(Some(1_760_000_000.0))
            .unwrap()
            .contains("2025"));
        // EXIF time is a wall clock, not an instant: 07:40 UTC is the camera's 07:40.
        assert!(format_taken(Some(taken_2026())).unwrap().contains("07:40"));
        assert_eq!(format_taken(Some(0.0)), None);
        assert_eq!(format_taken(None), None);
    }

    #[test]
    fn a_frame_with_no_shot_data_contributes_no_rows() {
        __reset_for_tests();
        assert!(shot_rows(None).is_empty());
        assert!(shot_rows(Some(&Frame::default())).is_empty());
        assert!(shot_rows(Some(&Frame {
            camera: None,
            lens: Some("  ".to_string()),
            iso: None,
            exposure_time: Some(0.0),
            taken_at: Some(0.0),
            ..Frame::default()
        }))
        .is_empty());
    }

    #[test]
    fn shot_rows_follow_the_viewer_order_and_drop_only_absent_values() {
        __reset_for_tests();
        let frame = Frame {
            camera: Some("Canon EOS R7".to_string()),
            lens: Some("EF100-400mm f/4.5-5.6L IS II USM".to_string()),
            focal_length: Some(400.0),
            f_number: Some(5.6),
            exposure_time: Some(0.001),
            iso: Some(400),
            exposure_bias: Some(0.3),
            focus_distance: Some(12.5),
            file_size: Some((24.3 * 1024.0f64.powi(2)).round() as i64),
            taken_at: Some(1_760_000_000.0),
            ..Frame::default()
        };
        let rows = shot_rows(Some(&frame));
        assert_eq!(
            rows.iter()
                .map(|row| row.label.as_str())
                .collect::<Vec<_>>(),
            [
                "Camera",
                "Lens",
                "Focal length",
                "Aperture",
                "Shutter",
                "ISO",
                "Exposure bias",
                "Focus distance",
                "File size",
                "Taken",
            ]
        );
        assert_eq!(
            rows[..9]
                .iter()
                .map(|row| row.value.as_str())
                .collect::<Vec<_>>(),
            [
                "Canon EOS R7",
                "EF100-400mm f/4.5-5.6L IS II USM",
                "400 mm",
                "ƒ/5.6",
                "1/1000 s",
                "400",
                "+0.3 EV",
                "12.5 m",
                "24.3 MB",
            ]
        );
        assert!(rows[9].value.contains("2025"));
    }
}
