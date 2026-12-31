//! How long the identify run still takes, from how fast it went so far.
//!
//! Port of `frontend/src/lib/scan.mjs`.

/// `8 s`, `2 min 05 s`, `1 h 12 min`: a duration for an ETA, never finer than
/// the estimate deserves.
pub fn format_duration(seconds: Option<f64>) -> String {
    let Some(seconds) = seconds.filter(|s| s.is_finite() && *s >= 0.0) else {
        return String::new();
    };
    let s = (seconds.round() as i64).max(1);
    if s < 60 {
        return format!("{s} s");
    }
    if s < 3600 {
        return format!("{} min {:02} s", s / 60, s % 60);
    }
    let m = ((s as f64) / 60.0).round() as i64;
    format!("{} h {:02} min", m / 60, m % 60)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_plainly() {
        assert_eq!(format_duration(Some(0.2)), "1 s");
        assert_eq!(format_duration(Some(42.4)), "42 s");
        assert_eq!(format_duration(Some(125.0)), "2 min 05 s");
        assert_eq!(format_duration(Some(4320.0)), "1 h 12 min");
        assert_eq!(format_duration(None), "");
        assert_eq!(format_duration(Some(-1.0)), "");
    }
}
