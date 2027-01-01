//! The learned taste order.
//!
//! Port of `frontend/src/lib/taste.mjs`. `taste` is 0..1 from the engine's head;
//! it is a ranking signal inside a burst, never a keeper pick.

use crate::types::Frame;

/// The frame's taste score, or `None` when this album has not been scored.
pub fn taste_of(frame: Option<&Frame>) -> Option<f64> {
    frame
        .and_then(|frame| frame.taste)
        .filter(|taste| taste.is_finite())
}

/// Highest taste first, unscored frames last, id as the stable tie-break.
pub fn taste_order(frames: &[Frame]) -> Vec<Frame> {
    let mut out = frames.to_vec();
    out.sort_by(|a, b| {
        let ta = taste_of(Some(a));
        let tb = taste_of(Some(b));
        match (ta, tb) {
            (Some(a), Some(b)) if a != b => b.total_cmp(&a),
            (Some(_), None) => std::cmp::Ordering::Less,
            (None, Some(_)) => std::cmp::Ordering::Greater,
            _ => a.id.cmp(&b.id),
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(id: i64, taste: Option<f64>) -> Frame {
        Frame {
            id,
            taste,
            ..Frame::default()
        }
    }

    #[test]
    fn taste_order_puts_the_highest_score_first_unscored_frames_last() {
        let out = taste_order(&[
            frame(1, Some(0.2)),
            frame(2, None),
            frame(3, Some(0.9)),
            frame(4, Some(0.5)),
        ]);
        assert_eq!(
            out.iter().map(|frame| frame.id).collect::<Vec<_>>(),
            [3, 4, 1, 2]
        );
        assert!(taste_order(&[]).is_empty());
    }

    #[test]
    fn taste_order_ties_break_by_id_so_the_order_is_stable_across_reloads() {
        assert_eq!(
            taste_order(&[frame(9, Some(0.4)), frame(5, Some(0.4))])
                .iter()
                .map(|frame| frame.id)
                .collect::<Vec<_>>(),
            [5, 9]
        );
    }

    #[test]
    fn taste_of_ignores_a_missing_null_or_non_finite_score() {
        assert_eq!(taste_of(None), None);
        assert_eq!(taste_of(Some(&frame(1, None))), None);
        assert_eq!(taste_of(Some(&frame(1, Some(f64::NAN)))), None);
        assert_eq!(taste_of(Some(&frame(1, Some(0.0)))), Some(0.0));
    }
}
