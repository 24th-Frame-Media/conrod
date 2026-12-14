//! Opt-in event-loop gap and slow-span tracing (`CONROD_UI_TRACE=1`).
//!
//! A freeze is proved by the loop not returning, not by CPU or by a single
//! slow call. The timer below owns one 25 ms beat for the window's lifetime;
//! it prints only gaps over 150 ms, with the page, and never any file path.
//! The span helper is called after a suspected block; it prints only spans
//! over 150 ms. Unset, `install` starts nothing and `span` costs one env
//! lookup at the call site.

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

fn enabled() -> bool {
    std::env::var_os("CONROD_UI_TRACE").is_some()
}

/// Start the window's gap timer; `None` when tracing is off. The caller holds
/// the timer for the window's lifetime so the beat stops with the loop.
pub fn install(app: &App) -> Option<Timer> {
    if !enabled() {
        return None;
    }
    let weak = app.as_weak();
    let timer = Timer::default();
    let mut last = Instant::now();
    timer.start(TimerMode::Repeated, TICK, move || {
        let now = Instant::now();
        let gap = now.duration_since(last);
        last = now;
        if gap < GAP {
            return;
        }
        let page = weak
            .upgrade()
            .map(|app| app.global::<crate::AppState>().get_page().to_string())
            .unwrap_or_default();
        eprintln!(
            "Conrod trace: loop gap {} ms page={page}",
            gap.as_millis()
        );
    });
    Some(timer)
}

/// Log a read/apply/rebuild span over the threshold; no-op when tracing is
/// off.
pub fn span(label: &str, started: Instant, page: &str) {
    if !enabled() {
        return;
    }
    let elapsed = started.elapsed();
    if elapsed >= SPAN {
        eprintln!(
            "Conrod trace: span {label} {} ms page={page}",
            elapsed.as_millis()
        );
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
        if elapsed >= SPAN {
            eprintln!(
                "Conrod trace: span {} {} ms page={}",
                self.label,
                elapsed.as_millis(),
                self.page
            );
        }
    }
}
