//! The computer's own clock for the times the window says, such as when a
//! service that asked Conrod to wait is tried again.

use chrono::{Local, Offset, TimeZone};

/// Seconds the computer's clock is ahead of UTC at `epoch`, with the summer
/// time of that day.
fn offset(epoch: f64) -> i64 {
    Local
        .timestamp_opt(epoch as i64, 0)
        .single()
        .map_or(0, |at| i64::from(at.offset().fix().local_minus_utc()))
}

/// Say times in the window on the computer's clock.
pub fn install() {
    conrod_view::waiting::use_local_clock(offset);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_is_a_real_zone_whatever_the_computer_is_set_to() {
        for epoch in [0.0, 1_760_000_000.0, 4_000_000_000.0] {
            let seconds = offset(epoch);
            assert!(seconds.abs() <= 14 * 3600, "{seconds}");
            assert_eq!(seconds % 900, 0, "zones come in quarter hours: {seconds}");
        }
    }
}
