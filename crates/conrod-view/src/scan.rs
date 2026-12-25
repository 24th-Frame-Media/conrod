//! How long the identify run still takes, from how fast it went so far.
//!
//! Port of `frontend/src/lib/scan.mjs`.

use crate::i18n::t;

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

/// No ETA before this long, and no ETA before this share of the work has
/// finished.
const ETA_MIN_SECONDS: f64 = 10.0;
const ETA_MIN_FRACTION: f64 = 0.15;
/// Rate samples older than this many entries are dropped: a stage's first
/// seconds are not its pace.
const RATE_KEEP: usize = 10;

/// One remembered progress sample.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct EtaPoint {
    pub now: f64,
    pub done: f64,
    pub total: f64,
    pub stage: String,
}

fn median(values: &[f64]) -> f64 {
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 1 {
        sorted[mid]
    } else {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    }
}

/// The honest time left for a scan: `None` until it has watched the first
/// max(10 s, 15 %) of the work, then the remaining weighted work divided by the
/// median of recent rates from the CURRENT stage. A stage change starts a fresh
/// rate window, so a slow stage's pace never leaks into a fast one, and a
/// zero-progress pause is skipped. The result is clamped to
/// `2 x elapsed x remaining/done`: no estimate may claim the rest will take
/// more than twice as long as the work already done, per item.
pub fn estimate_eta(
    history: Option<&[EtaPoint]>,
    now: f64,
    started_at: f64,
    done: f64,
    total: f64,
    stage: &str,
) -> Option<f64> {
    let now_ms = now;
    let started = started_at;
    let current = done;
    let whole = total;
    if !now_ms.is_finite()
        || !started.is_finite()
        || whole.is_nan()
        || whole <= 0.0
        || current.is_nan()
        || current <= 0.0
    {
        return None;
    }
    let elapsed = ((now_ms - started) / 1000.0).max(0.0);
    if elapsed < ETA_MIN_SECONDS || current / whole < ETA_MIN_FRACTION {
        return None;
    }
    let samples: Vec<&EtaPoint> = history
        .unwrap_or(&[])
        .iter()
        .filter(|s| s.now.is_finite() && s.done.is_finite() && s.now <= now_ms)
        .collect();
    let mut rates: Vec<f64> = Vec::new();
    for pair in samples.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        // Both ends of a rate must be the stage running now: the boundary
        // sample belongs to the old stage.
        if a.stage != stage || b.stage != stage {
            continue;
        }
        let dt = (b.now - a.now) / 1000.0;
        let step = b.done - a.done;
        if dt > 0.0 && step > 0.0 {
            rates.push(step / dt);
        }
    }
    if rates.len() < 2 {
        return None;
    }
    let recent_from = rates.len().saturating_sub(RATE_KEEP);
    let rate = median(&rates[recent_from..]);
    if rate.is_nan() || rate <= 0.0 {
        return None;
    }
    let remaining = (whole - current).max(0.0);
    let cap = 2.0 * elapsed * (remaining / current);
    Some((remaining / rate).min(cap).max(0.0))
}

/// What the header says under "Time left": `estimating…` until the ETA is
/// stable, then `about 2 min 05 s`.
pub fn eta_label(eta_s: Option<f64>, stable: bool) -> String {
    let Some(eta_s) = eta_s.filter(|eta| eta.is_finite()) else {
        return t("estimating…", None, None);
    };
    if !stable {
        return t("estimating…", None, None);
    }
    if eta_s < 2.0 {
        return t("almost done", None, None);
    }
    t(
        "about {duration}",
        Some(&[("duration", format_duration(Some(eta_s)))]),
        None,
    )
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

    #[test]
    fn the_eta_is_silent_early_follows_the_current_stage_rate_and_never_exceeds_2x_the_work_already_done(
    ) {
        let sample = |s: i64, done: f64, total: f64, stage: &str| EtaPoint {
            now: s as f64 * 1000.0,
            done,
            total,
            stage: stage.into(),
        };
        let run = |from: i64, to: i64, stage: &str, rate: f64, base_done: f64, total: f64| {
            (from..=to)
                .map(|s| sample(s, (base_done + s as f64 * rate).round(), total, stage))
                .collect::<Vec<_>>()
        };
        let at =
            |h: &[EtaPoint], now_s: f64, done: f64, total: f64, stage: &str, started_at: f64| {
                estimate_eta(
                    Some(h),
                    now_s * 1000.0,
                    started_at * 1000.0,
                    done,
                    total,
                    stage,
                )
            };

        // 77 s scan: 8.3 s in, the true answer is 69 s; the screen must say
        // nothing rather than "~6 min".
        let early = run(1, 8, "detect", 3.87, 0.0, 300.0);
        assert_eq!(
            at(&early, 8.3, 32.0, 300.0, "detect", 0.0),
            None,
            "not before 10 s and 15%"
        );

        // 300-frame C race at 22 s: 14 of 600 is still only 2%, so no estimate either.
        let race = run(1, 22, "read", 0.6, 0.0, 600.0);
        assert_eq!(
            at(&race, 22.0, 14.0, 600.0, "read", 0.0),
            None,
            "a slow early read is not the cull rate"
        );

        // 62 s of 77: 240 of 300 done, ~15.5 s left. A median rate gives it within 25%.
        let late = run(51, 62, "detect", 3.87, 0.0, 300.0);
        let eta = at(&late, 62.0, 240.0, 300.0, "detect", 0.0).expect("sane late ETA");
        assert!(
            (eta - 15.5).abs() / 15.5 <= 0.25,
            "sane late ETA, got {eta}"
        );

        // A stage change starts a fresh rate window: a slow cull must not leak
        // into a fast group.
        let mut changed = run(1, 20, "detect", 1.0, 0.0, 100.0);
        let mut next = run(21, 24, "group", 4.0, 20.0, 100.0);
        changed.append(&mut next);
        let from = changed.len().saturating_sub(12);
        changed = changed[from..].to_vec();
        let after = at(&changed, 24.0, 36.0, 100.0, "group", 0.0).expect("the fast stage wins");
        assert!(after < 30.0, "the fast stage wins, got {after}");
        assert_eq!(
            at(&changed, 24.0, 36.0, 100.0, "sharpness", 0.0),
            None,
            "a stage with no samples yet has no ETA"
        );

        // Restart: a new run starts its clock again and stays silent for 10 s.
        assert_eq!(
            at(
                &run(1, 4, "detect", 3.87, 0.0, 100.0),
                2.0,
                50.0,
                100.0,
                "detect",
                0.0
            ),
            None
        );

        // Pause: a held done count is skipped, so the median rate is not dragged
        // to zero.
        let paused: Vec<EtaPoint> = (0..=40)
            .map(|s| {
                let done = if s <= 10 { s } else { 10 + (s - 30).max(0) };
                sample(s, done as f64, 100.0, "detect")
            })
            .collect();
        let resumed =
            at(&paused, 40.0, 20.0, 100.0, "detect", 0.0).expect("pause does not poison the rate");
        assert!(
            resumed > 0.0 && resumed < 200.0,
            "pause does not poison the rate, got {resumed}"
        );

        // Clamp: a stalled tail may not claim the rest takes longer than 2x
        // elapsed per remaining/done item.
        let tail: Vec<EtaPoint> = (90..=100)
            .map(|s| sample(s, 49.0 + (s - 90) as f64 * 0.1, 100.0, "detect"))
            .collect();
        assert_eq!(
            at(&tail, 100.0, 50.0, 100.0, "detect", 0.0),
            Some(200.0),
            "clamped to 2 x 100 s x 50/50"
        );
    }
}
