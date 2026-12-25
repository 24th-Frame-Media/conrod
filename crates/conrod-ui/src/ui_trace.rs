//! Opt-in event-loop gap and slow-span tracing (`CONROD_UI_TRACE=1`).
//!
//! A freeze is proved by the loop not returning, not by CPU or by a single
//! slow call. The timer below owns one 25 ms beat for the window's lifetime;
//! it prints only gaps over 150 ms, with the page, and never any file path.
//! The span helper is called after a suspected block; it prints only spans
//! over 150 ms. A bounded posted-callback probe measures dispatch latency
//! (post → UI callback), which the timer interval alone cannot. Unset,
//! `install` starts nothing and `span` costs one env lookup at the call site.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Timer, TimerMode};

use crate::App;

/// The trace beat: fine enough to catch a multi-second gap, cheap enough to
/// leave alone.
const TICK: Duration = Duration::from_millis(25);
/// Only a gap a person would notice is logged.
const GAP: Duration = Duration::from_millis(150);
/// A read/apply/rebuild span must be substantial to be logged.
const SPAN: Duration = Duration::from_millis(150);

/// `CONROD_UI_TRACE_SPAN_MS` lowers the span threshold when hunting a cost
/// that stays under a person's notice on its own.
fn span_floor() -> Duration {
    std::env::var("CONROD_UI_TRACE_SPAN_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(SPAN)
}
/// `CONROD_UI_TRACE_GAP_MS` lowers the gap threshold (16 or 33 for a frame or
/// two) when hunting a stutter a person feels but would not call a freeze.
fn gap_floor() -> Duration {
    std::env::var("CONROD_UI_TRACE_GAP_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(Duration::from_millis)
        .unwrap_or(GAP)
}

/// The beat follows the threshold: a quarter of it, so a gap at the
/// threshold is seen as one, and never slower than the default.
fn beat(floor: Duration) -> Duration {
    (floor / 4).clamp(Duration::from_millis(4), TICK)
}

/// The gaps of one five-second window: every beat's interval, so the
/// percentiles read as the loop's cadence, and how many passed the floor.
#[derive(Default)]
struct GapWindow {
    gaps: Vec<u32>,
    over: u32,
}

impl GapWindow {
    fn line(&mut self, floor: Duration) -> String {
        self.gaps.sort_unstable();
        let at = |p: f64| {
            self.gaps
                .get(((self.gaps.len() as f64 * p) as usize).min(self.gaps.len().saturating_sub(1)))
                .copied()
                .unwrap_or(0)
        };
        let line = format!(
            "Conrod trace: gap-stats floor={} ms beats={} over={} p50={} p95={} p99={} max={} ms",
            floor.as_millis(),
            self.gaps.len(),
            self.over,
            at(0.5),
            at(0.95),
            at(0.99),
            self.gaps.last().copied().unwrap_or(0)
        );
        self.gaps.clear();
        self.over = 0;
        line
    }
}

/// How often the posted-callback probe asks (one in flight at a time).
const POST_EVERY: Duration = Duration::from_millis(50);

/// The wall and notch size of `CONROD_UI_TRACE_SCROLL`, if it names one.
fn scroll_plan() -> Option<(&'static str, f32)> {
    parse_plan(&std::env::var("CONROD_UI_TRACE_SCROLL").ok()?)
}

fn parse_plan(text: &str) -> Option<(&'static str, f32)> {
    let (surface, step) = text.split_once(':')?;
    let surface = match surface {
        "grid" => "grid",
        "stacks" => "stacks",
        _ => return None,
    };
    Some((surface, step.parse().ok()?))
}

fn enabled() -> bool {
    std::env::var_os("CONROD_UI_TRACE").is_some()
}

/// What the window owns while tracing: the gap timer and the posted probe
/// thread. Dropping it signals the probe to stop, joins it (the stop wakes
/// its timed wait at once), and prints one bounded summary line.
pub struct TraceGuard {
    _timer: Timer,
    _driver: Timer,
    stop: Option<crossbeam_channel::Sender<()>>,
    probe: Option<std::thread::JoinHandle<()>>,
    stats: Arc<Mutex<ProbeStats>>,
}

#[derive(Default)]
struct ProbeStats {
    dispatched: u64,
    max_ms: u128,
}

impl Drop for TraceGuard {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(probe) = self.probe.take() {
            let _ = probe.join();
        }
        let stats = self.stats.lock().unwrap_or_else(|e| e.into_inner());
        eprintln!(
            "Conrod trace: posted probe done dispatched={} max={} ms",
            stats.dispatched, stats.max_ms
        );
    }
}

/// Start the window's gap timer and posted probe; `None` (and no thread) when
/// tracing is off. The caller holds the guard for the window's lifetime.
/// One wheel line, or none when the surface logged within the last 100 ms.
fn wheel_line(
    last: &mut std::collections::HashMap<String, Instant>,
    now: Instant,
    surface: &str,
    dx: f32,
    dy: f32,
    action: &str,
) -> Option<String> {
    if let Some(before) = last.get(surface) {
        if now.duration_since(*before) < Duration::from_millis(100) {
            return None;
        }
    }
    last.insert(surface.to_string(), now);
    Some(format!(
        "Conrod trace: wheel surface={surface} dx={dx} dy={dy} -> {action}"
    ))
}

pub fn install(app: &App) -> Option<TraceGuard> {
    if !enabled() {
        return None;
    }
    {
        let mut last = std::collections::HashMap::new();
        app.global::<crate::Diag>()
            .on_wheel(move |surface, dx, dy, action| {
                if let Some(line) = wheel_line(&mut last, Instant::now(), &surface, dx, dy, &action)
                {
                    eprintln!("{line}");
                }
            });
    }
    let weak = app.as_weak();
    let timer = Timer::default();
    let mut last = Instant::now();
    let floor = gap_floor();
    let asked = std::env::var_os("CONROD_UI_TRACE_GAP_MS").is_some();
    let mut window = GapWindow::default();
    let mut window_from = Instant::now();
    timer.start(TimerMode::Repeated, beat(floor), move || {
        let now = Instant::now();
        let gap = now.duration_since(last);
        last = now;
        window.gaps.push(gap.as_millis() as u32);
        if gap >= floor {
            window.over += 1;
        }
        if now.duration_since(window_from) >= Duration::from_secs(5) {
            window_from = now;
            if asked || window.over > 0 {
                eprintln!("{}", window.line(floor));
            } else {
                window.line(floor);
            }
        }
        if gap < floor {
            return;
        }
        let page = weak
            .upgrade()
            .map(|app| app.global::<crate::AppState>().get_page().to_string())
            .unwrap_or_default();
        eprintln!("Conrod trace: loop gap {} ms page={page}", gap.as_millis());
    });

    // `CONROD_UI_TRACE_SCROLL=grid:60` (or `stacks:60`) feeds that wall one
    // wheel notch of 60 px every 16 ms, down 300 beats and up 300, through
    // the same callback the wheel's own handler calls, starting
    // `CONROD_UI_TRACE_SCROLL_AFTER_S` (default 20) seconds in. A continuous,
    // repeatable wheel for measuring a stutter, with no pointer to drive.
    let scroll = scroll_plan();
    let driver = Timer::default();
    if let Some((surface, step)) = scroll {
        let weak = app.as_weak();
        let after = std::env::var("CONROD_UI_TRACE_SCROLL_AFTER_S")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(20u64);
        let begun = Instant::now();
        let mut beat_no = 0u32;
        driver.start(TimerMode::Repeated, Duration::from_millis(16), move || {
            if begun.elapsed() < Duration::from_secs(after) {
                return;
            }
            let Some(app) = weak.upgrade() else { return };
            let dy = if (beat_no / 300).is_multiple_of(2) {
                step
            } else {
                -step
            };
            if beat_no == 0 {
                eprintln!("Conrod trace: scroll driver on {surface} step {step} px");
            }
            beat_no = beat_no.wrapping_add(1);
            if surface == "grid" {
                app.global::<crate::GridState>().invoke_wheel(dy, false);
            } else {
                app.global::<crate::StacksState>().invoke_wheel_scroll(dy);
            }
        });
    }

    let (stop_tx, stop_rx) = crossbeam_channel::bounded::<()>(1);
    let stats = Arc::new(Mutex::new(ProbeStats::default()));
    let probe = {
        let weak = app.as_weak();
        let stats = stats.clone();
        std::thread::Builder::new()
            .name("conrod-ui-trace".into())
            .spawn(move || {
                let inflight = Arc::new(AtomicBool::new(false));
                while stop_rx.recv_timeout(POST_EVERY).is_err() {
                    if inflight
                        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
                        .is_err()
                    {
                        continue;
                    }
                    let posted = Instant::now();
                    let weak = weak.clone();
                    let pending = inflight.clone();
                    let stats = stats.clone();
                    let result = slint::invoke_from_event_loop(move || {
                        let delay = posted.elapsed();
                        pending.store(false, Ordering::Release);
                        let mut stats = stats.lock().unwrap_or_else(|e| e.into_inner());
                        stats.dispatched += 1;
                        stats.max_ms = stats.max_ms.max(delay.as_millis());
                        // The isolated timing harness ends its owned process
                        // with SIGTERM, which does not run Rust destructors.
                        // Emit bounded liveness evidence during the run too.
                        if stats.dispatched % 20 == 0 {
                            eprintln!(
                                "Conrod trace: posted probe progress dispatched={} max={} ms",
                                stats.dispatched, stats.max_ms
                            );
                        }
                        if delay >= gap_floor() {
                            if let Some(app) = weak.upgrade() {
                                eprintln!(
                                    "Conrod trace: posted-delay {} ms page={}",
                                    delay.as_millis(),
                                    app.global::<crate::AppState>().get_page()
                                );
                            }
                        }
                    });
                    if result.is_err() {
                        inflight.store(false, Ordering::Release);
                    }
                }
            })
            .ok()
    };

    Some(TraceGuard {
        _timer: timer,
        _driver: driver,
        stop: Some(stop_tx),
        probe,
        stats,
    })
}

/// Log a read/apply/rebuild span over the threshold; no-op when tracing is
/// off.
pub fn span(label: &str, started: Instant, page: &str) {
    if !enabled() {
        return;
    }
    let elapsed = started.elapsed();
    if elapsed >= span_floor() {
        eprintln!(
            "Conrod trace: span {label} {} ms page={page}",
            elapsed.as_millis()
        );
    }
}

/// A span for code with early returns and no `App` at hand: logs on drop,
/// over the threshold, with the page named by the caller.
pub struct Scope {
    label: &'static str,
    started: Instant,
}

impl Scope {
    pub fn new(label: &'static str) -> Scope {
        Scope {
            label,
            started: Instant::now(),
        }
    }
}

impl Drop for Scope {
    fn drop(&mut self) {
        span(self.label, self.started, "review");
    }
}

/// A scoped span: created before the work, logged on drop over the
/// threshold, so early returns still emit. No-op when tracing is off.
pub struct TraceSpan {
    label: &'static str,
    page: String,
    started: Instant,
    on: bool,
}

impl TraceSpan {
    pub fn new(label: &'static str, app: &App) -> TraceSpan {
        if !enabled() {
            return TraceSpan {
                label,
                page: String::new(),
                started: Instant::now(),
                on: false,
            };
        }
        TraceSpan {
            label,
            page: app.global::<crate::AppState>().get_page().to_string(),
            started: Instant::now(),
            on: true,
        }
    }
}

impl Drop for TraceSpan {
    fn drop(&mut self) {
        if !self.on {
            return;
        }
        let elapsed = self.started.elapsed();
        if elapsed >= span_floor() {
            eprintln!(
                "Conrod trace: span {} {} ms page={}",
                self.label,
                elapsed.as_millis(),
                self.page
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_scroll_plan_names_a_wall_and_a_notch() {
        assert_eq!(parse_plan("grid:60"), Some(("grid", 60.0)));
        assert_eq!(parse_plan("stacks:-30"), Some(("stacks", -30.0)));
        assert_eq!(parse_plan("loupe:60"), None);
        assert_eq!(parse_plan("grid"), None);
        assert_eq!(parse_plan("grid:x"), None);
    }

    #[test]
    fn the_gap_window_reports_its_percentiles_and_how_many_passed_the_floor() {
        let mut window = GapWindow::default();
        for ms in 1..=100u32 {
            window.gaps.push(ms);
        }
        window.over = 3;
        let line = window.line(Duration::from_millis(33));
        assert_eq!(
            line,
            "Conrod trace: gap-stats floor=33 ms beats=100 over=3 p50=51 p95=96 p99=100 max=100 ms"
        );
        assert!(
            window.gaps.is_empty() && window.over == 0,
            "the window starts afresh"
        );
        assert_eq!(beat(Duration::from_millis(33)), Duration::from_micros(8250));
        assert_eq!(beat(Duration::from_millis(150)), TICK);
        assert_eq!(beat(Duration::from_millis(8)), Duration::from_millis(4));
    }

    #[test]
    fn a_surface_logs_at_most_one_wheel_line_in_a_hundred_milliseconds() {
        let mut last = std::collections::HashMap::new();
        let start = Instant::now();
        let first = wheel_line(&mut last, start, "loupe", 0.0, 120.0, "zoom in");
        assert_eq!(
            first.as_deref(),
            Some("Conrod trace: wheel surface=loupe dx=0 dy=120 -> zoom in")
        );
        assert!(wheel_line(
            &mut last,
            start + Duration::from_millis(40),
            "loupe",
            0.0,
            120.0,
            "zoom in"
        )
        .is_none());
        assert!(
            wheel_line(
                &mut last,
                start + Duration::from_millis(40),
                "grid",
                0.0,
                -120.0,
                "scroll down"
            )
            .is_some(),
            "another surface has its own clock"
        );
        assert!(wheel_line(
            &mut last,
            start + Duration::from_millis(120),
            "loupe",
            0.0,
            120.0,
            "zoom in"
        )
        .is_some());
    }
}
