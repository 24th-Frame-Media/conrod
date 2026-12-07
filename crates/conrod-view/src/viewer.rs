//! Viewer helpers: the camera's autofocus area as a fractional box and the
//! label the inspector shows.
//!
//! Port of `frontend/src/lib/viewer.mjs`. The payload stores fractions of the
//! upright photo, so the numbers are the same ones the overlay draws.

use crate::types::Frame;

/// The frame's AF box as 0..1 of the photo, or `None` when the payload carries none.
pub fn af_box(frame: Option<&Frame>) -> Option<[f64; 4]> {
    let frame = frame?;
    let x1 = frame.af_x1?;
    let y1 = frame.af_y1?;
    let x2 = frame.af_x2?;
    let y2 = frame.af_y2?;
    if ![x1, y1, x2, y2].iter().all(|value| value.is_finite()) {
        return None;
    }
    let clamp = |value: f64| value.clamp(0.0, 1.0);
    let box_ = [clamp(x1), clamp(y1), clamp(x2), clamp(y2)];
    // An inverted or empty box is not an area worth drawing.
    if box_[2] > box_[0] && box_[3] > box_[1] {
        Some(box_)
    } else {
        None
    }
}

/// Where the camera focused, as the AF box's centre in rounded percent:
/// "56% × 58%", or `None`.
pub fn af_label(frame: Option<&Frame>) -> Option<String> {
    let box_ = af_box(frame)?;
    let x = (((box_[0] + box_[2]) / 2.0) * 100.0).round() as i64;
    let y = (((box_[1] + box_[3]) / 2.0) * 100.0).round() as i64;
    Some(format!("{x}% × {y}%"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_af(x1: Option<f64>, y1: Option<f64>, x2: Option<f64>, y2: Option<f64>) -> Frame {
        Frame {
            af_x1: x1,
            af_y1: y1,
            af_x2: x2,
            af_y2: y2,
            ..Frame::default()
        }
    }

    #[test]
    fn no_af_box_means_no_box_and_no_label() {
        assert_eq!(af_box(None), None);
        assert_eq!(af_box(Some(&Frame::default())), None);
        assert_eq!(
            af_box(Some(&with_af(Some(0.5), Some(0.5), None, Some(0.6)))),
            None
        );
        assert_eq!(af_label(None), None);
        assert_eq!(
            af_label(Some(&Frame {
                id: 1,
                ..Frame::default()
            })),
            None
        );
        assert_eq!(
            af_label(Some(&with_af(Some(0.5), Some(0.5), None, Some(0.6)))),
            None
        );
    }

    #[test]
    fn an_af_box_reads_as_its_centre_in_rounded_percentages() {
        let frame = with_af(Some(0.52), Some(0.54), Some(0.6), Some(0.62));
        assert_eq!(af_box(Some(&frame)), Some([0.52, 0.54, 0.6, 0.62]));
        assert_eq!(af_label(Some(&frame)).as_deref(), Some("56% × 58%"));
        // A full-frame area focuses on the centre.
        assert_eq!(
            af_label(Some(&with_af(Some(0.0), Some(0.0), Some(1.0), Some(1.0)))).as_deref(),
            Some("50% × 50%")
        );
    }

    #[test]
    fn the_box_is_clamped_to_the_photo_and_an_inverted_one_is_dropped() {
        assert_eq!(
            af_box(Some(&with_af(Some(-0.1), Some(0.2), Some(1.2), Some(0.9)))),
            Some([0.0, 0.2, 1.0, 0.9])
        );
        assert_eq!(
            af_box(Some(&with_af(Some(0.6), Some(0.2), Some(0.4), Some(0.9)))),
            None
        );
        assert_eq!(
            af_box(Some(&with_af(Some(0.4), Some(0.6), Some(0.5), Some(0.4)))),
            None
        );
        assert_eq!(
            af_box(Some(&with_af(Some(0.4), Some(0.2), Some(0.4), Some(0.9)))),
            None
        );
    }
}
