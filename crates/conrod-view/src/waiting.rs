//! What a run says while a reading service holds it back: which service, why,
//! and the clock time of the next try. One function words it for the Scan
//! page and the Activity panel, in place of a time left that would be false.

use std::sync::OnceLock;

use crate::i18n::{t, utc_parts};
use crate::types::ScanWaiting;

/// Seconds the local clock is ahead of UTC at an instant (seconds since the
/// epoch).
pub type LocalOffset = fn(f64) -> i64;

static LOCAL_OFFSET: OnceLock<LocalOffset> = OnceLock::new();

/// Let the window say times on the computer's own clock. Without it they read
/// in UTC, which is what the tests see.
pub fn use_local_clock(offset: LocalOffset) {
    let _ = LOCAL_OFFSET.set(offset);
}

/// "14:32": the clock time of `epoch`, rounded up to the minute so the try is
/// never earlier than said.
fn clock_time(epoch: f64) -> String {
    let at = (epoch / 60.0).ceil() * 60.0;
    let offset = LOCAL_OFFSET.get().map_or(0, |offset| offset(at));
    match utc_parts(at + offset as f64) {
        Some((_, _, _, hour, minute, _)) => format!("{hour:02}:{minute:02}"),
        None => String::new(),
    }
}

/// "Waiting for OpenCode: it asked Conrod to slow down. Trying again at 14:32."
pub fn waiting_words(waiting: &ScanWaiting) -> String {
    let vars = [
        ("service", waiting.service.clone()),
        ("time", clock_time(waiting.until)),
    ];
    let text = match waiting.reason.as_str() {
        "trouble" => {
            "Waiting for {service}: it is having trouble answering. Trying again at {time}."
        }
        "no_answer" => "Waiting for {service}: it did not answer. Trying again at {time}.",
        _ => "Waiting for {service}: it asked Conrod to slow down. Trying again at {time}.",
    };
    t(text, Some(&vars), None)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waiting(reason: &str, until: f64) -> ScanWaiting {
        ScanWaiting {
            service: "OpenCode".into(),
            reason: reason.into(),
            until,
        }
    }

    #[test]
    fn a_wait_is_worded_with_the_service_the_reason_and_the_clock_time() {
        // 1_760_000_000 is 08:53:20 UTC: the try is no earlier than 08:54.
        let until = 1_760_000_000.0;
        assert_eq!(
            waiting_words(&waiting("slow_down", until)),
            "Waiting for OpenCode: it asked Conrod to slow down. Trying again at 08:54."
        );
        assert_eq!(
            waiting_words(&waiting("trouble", until)),
            "Waiting for OpenCode: it is having trouble answering. Trying again at 08:54."
        );
        assert_eq!(
            waiting_words(&waiting("no_answer", until)),
            "Waiting for OpenCode: it did not answer. Trying again at 08:54."
        );
    }

    #[test]
    fn a_time_on_the_minute_stays_and_midnight_wraps() {
        let on_the_minute = 1_760_000_040.0;
        assert!(waiting_words(&waiting("slow_down", on_the_minute)).ends_with("at 08:54."));
        // 23:59:30 UTC reads 00:00 the next day.
        let late = 1_760_054_370.0;
        assert!(waiting_words(&waiting("slow_down", late)).ends_with("at 00:00."));
    }

    #[test]
    fn the_words_hold_no_dash_and_nothing_but_the_name_the_reason_and_the_time() {
        for reason in ["slow_down", "trouble", "no_answer", "something new"] {
            let text = waiting_words(&waiting(reason, 1_760_000_000.0));
            assert!(
                !text.contains('\u{2014}') && !text.contains('\u{2013}'),
                "{text}"
            );
            assert!(text.starts_with("Waiting for OpenCode: "), "{text}");
        }
    }
}
