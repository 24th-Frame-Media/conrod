//! Panel layout for the one-shell frame: which of the sidebar, the inspector
//! and the filmstrip show, and how wide they are, per mode.
//!
//! Port of `frontend/src/lib/layout.mjs`. The defaults follow the window; a
//! person's own toggle or drag always wins and is remembered per mode. The
//! Slint window only draws what these numbers say.

/// The modes a page can be in, each with its own remembered layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum LayoutMode {
    Library,
    Grid,
    Loupe,
    Settings,
    Progress,
}

impl LayoutMode {
    pub const ALL: [LayoutMode; 5] = [
        LayoutMode::Library,
        LayoutMode::Grid,
        LayoutMode::Loupe,
        LayoutMode::Settings,
        LayoutMode::Progress,
    ];

    pub fn id(self) -> &'static str {
        match self {
            LayoutMode::Library => "library",
            LayoutMode::Grid => "grid",
            LayoutMode::Loupe => "loupe",
            LayoutMode::Settings => "settings",
            LayoutMode::Progress => "progress",
        }
    }

    /// A stored or sent mode; anything unrecognised reads as Library, the
    /// same fallback the React module used.
    pub fn parse(text: &str) -> LayoutMode {
        match text {
            "grid" => LayoutMode::Grid,
            "loupe" => LayoutMode::Loupe,
            "settings" => LayoutMode::Settings,
            "progress" => LayoutMode::Progress,
            _ => LayoutMode::Library,
        }
    }
}

/// The three panels the shell can show.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Panel {
    Side,
    Insp,
    Strip,
}

impl Panel {
    pub const ALL: [Panel; 3] = [Panel::Side, Panel::Insp, Panel::Strip];

    pub fn id(self) -> &'static str {
        match self {
            Panel::Side => "side",
            Panel::Insp => "insp",
            Panel::Strip => "strip",
        }
    }

    pub fn parse(text: &str) -> Option<Panel> {
        match text {
            "side" => Some(Panel::Side),
            "insp" => Some(Panel::Insp),
            "strip" => Some(Panel::Strip),
            _ => None,
        }
    }
}

/// Which panels a mode can have at all.
pub fn panels_of(mode: LayoutMode) -> &'static [Panel] {
    match mode {
        LayoutMode::Library => &[Panel::Side],
        LayoutMode::Grid => &[Panel::Side, Panel::Insp],
        LayoutMode::Loupe => &[Panel::Side, Panel::Insp, Panel::Strip],
        LayoutMode::Settings | LayoutMode::Progress => &[Panel::Side],
    }
}

pub const SIDE_MIN: f64 = 200.0;
/// The sidebar is the same width on every screen and every window size unless
/// the person drags it.
pub const SIDE_DEFAULT: f64 = 248.0;
pub const INSP_MIN: f64 = 280.0;
pub const STRIP_MIN: f64 = 88.0;
/// Below this window width the layout is compact; from `LARGE_WIDTH` up it
/// steps up once.
pub const COMPACT_WIDTH: f64 = 1600.0;
pub const LARGE_WIDTH: f64 = 2400.0;

pub fn side_max(vw: f64) -> f64 {
    (vw * 0.25).round().max(248.0)
}

pub fn insp_max(vw: f64) -> f64 {
    (vw * 0.3).round().max(320.0)
}

pub fn strip_max(vh: f64) -> f64 {
    (vh * 0.25).round().max(STRIP_MIN)
}

fn clamp(n: f64, lo: f64, hi: f64) -> f64 {
    n.round().clamp(lo, hi)
}

pub fn clamp_side(w: f64, vw: f64) -> f64 {
    clamp(w, SIDE_MIN, side_max(vw))
}

pub fn clamp_insp(w: f64, vw: f64) -> f64 {
    clamp(w, INSP_MIN, insp_max(vw))
}

pub fn clamp_strip(h: f64, vh: f64) -> f64 {
    clamp(h, STRIP_MIN, strip_max(vh))
}

/// What shows, and how big, when the person has not chosen yet.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Layout {
    pub side_hidden: bool,
    pub insp_hidden: bool,
    pub strip_hidden: bool,
    pub side_w: f64,
    pub insp_w: f64,
    pub strip_h: f64,
}

/// The stored choices: only what the person changed. A width that is missing
/// means "the default for this window".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Stored {
    pub side_hidden: Option<bool>,
    pub insp_hidden: Option<bool>,
    pub strip_hidden: Option<bool>,
    pub side_w: Option<f64>,
    pub insp_w: Option<f64>,
    pub strip_h: Option<f64>,
}

impl Stored {
    pub fn is_empty(&self) -> bool {
        *self == Stored::default()
    }
}

pub fn defaults_for(mode: LayoutMode, vw: f64, vh: f64) -> Layout {
    let compact = vw < COMPACT_WIDTH;
    let large = vw >= LARGE_WIDTH;
    let viewing = mode == LayoutMode::Loupe;
    let panels = panels_of(mode);
    Layout {
        side_hidden: viewing,
        insp_hidden: !panels.contains(&Panel::Insp) || (mode == LayoutMode::Grid && compact),
        strip_hidden: !panels.contains(&Panel::Strip),
        side_w: clamp_side(SIDE_DEFAULT, vw),
        insp_w: clamp_insp(
            if large {
                360.0
            } else if compact && viewing {
                288.0
            } else {
                320.0
            },
            vw,
        ),
        strip_h: clamp_strip(
            if large {
                140.0
            } else if compact {
                112.0
            } else {
                124.0
            },
            vh,
        ),
    }
}

/// The stored choices laid over the defaults, widths clamped to the window.
pub fn resolve_layout(mode: LayoutMode, vw: f64, vh: f64, stored: &Stored) -> Layout {
    let base = defaults_for(mode, vw, vh);
    let panels = panels_of(mode);
    Layout {
        side_hidden: if panels.contains(&Panel::Side) {
            stored.side_hidden.unwrap_or(base.side_hidden)
        } else {
            base.side_hidden
        },
        insp_hidden: if !panels.contains(&Panel::Insp) {
            true
        } else {
            stored.insp_hidden.unwrap_or(base.insp_hidden)
        },
        strip_hidden: if !panels.contains(&Panel::Strip) {
            true
        } else {
            stored.strip_hidden.unwrap_or(base.strip_hidden)
        },
        side_w: stored
            .side_w
            .map(|w| clamp_side(w, vw))
            .unwrap_or(base.side_w),
        insp_w: stored
            .insp_w
            .map(|w| clamp_insp(w, vw))
            .unwrap_or(base.insp_w),
        strip_h: stored
            .strip_h
            .map(|h| clamp_strip(h, vh))
            .unwrap_or(base.strip_h),
    }
}

/// The key one mode's choices live under.
pub fn layout_key(mode: LayoutMode) -> String {
    format!("conrod.layout.{}", mode.id())
}

/// Read stored choices back, dropping anything that is not the right shape.
pub fn parse_layout(raw: Option<&str>) -> Stored {
    let Some(raw) = raw.filter(|text| !text.is_empty()) else {
        return Stored::default();
    };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Stored::default();
    };
    let boolean = |key: &str| map.get(key).and_then(serde_json::Value::as_bool);
    let number = |key: &str| {
        map.get(key)
            .and_then(serde_json::Value::as_f64)
            .filter(|value| value.is_finite())
    };
    Stored {
        side_hidden: boolean("sideHidden"),
        insp_hidden: boolean("inspHidden"),
        strip_hidden: boolean("stripHidden"),
        side_w: number("sideW"),
        insp_w: number("inspW"),
        strip_h: number("stripH"),
    }
}

/// Write one mode's choices back in the shape `parse_layout` reads.
pub fn write_layout(stored: &Stored) -> String {
    let mut map = serde_json::Map::new();
    let mut put = |key: &str, value: serde_json::Value| {
        map.insert(key.to_string(), value);
    };
    if let Some(value) = stored.side_hidden {
        put("sideHidden", value.into());
    }
    if let Some(value) = stored.insp_hidden {
        put("inspHidden", value.into());
    }
    if let Some(value) = stored.strip_hidden {
        put("stripHidden", value.into());
    }
    if let Some(value) = stored.side_w.filter(|value| value.is_finite()) {
        put("sideW", value.into());
    }
    if let Some(value) = stored.insp_w.filter(|value| value.is_finite()) {
        put("inspW", value.into());
    }
    if let Some(value) = stored.strip_h.filter(|value| value.is_finite()) {
        put("stripH", value.into());
    }
    serde_json::Value::Object(map).to_string()
}

/// Flip one panel. A panel the mode does not have is left alone.
pub fn toggle_panel(mode: LayoutMode, resolved: &Layout, panel: Panel) -> Stored {
    if !panels_of(mode).contains(&panel) {
        return Stored::default();
    }
    match panel {
        Panel::Side => Stored {
            side_hidden: Some(!resolved.side_hidden),
            ..Stored::default()
        },
        Panel::Insp => Stored {
            insp_hidden: Some(!resolved.insp_hidden),
            ..Stored::default()
        },
        Panel::Strip => Stored {
            strip_hidden: Some(!resolved.strip_hidden),
            ..Stored::default()
        },
    }
}

/// What the backslash key leaves: the patch to store, and what to bring back.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ToggleAll {
    pub patch: Stored,
    /// The panels that were showing, to bring back; `None` after bringing
    /// them back.
    pub away: Option<Vec<Panel>>,
}

/// If any panel shows, hide them all and remember which; if none show, bring
/// back the same set (or every panel the mode has when nothing was
/// remembered).
pub fn toggle_all(mode: LayoutMode, resolved: &Layout, away: Option<&[Panel]>) -> ToggleAll {
    let panels = panels_of(mode);
    let hidden = |panel: Panel| match panel {
        Panel::Side => resolved.side_hidden,
        Panel::Insp => resolved.insp_hidden,
        Panel::Strip => resolved.strip_hidden,
    };
    let shown: Vec<Panel> = panels
        .iter()
        .copied()
        .filter(|panel| !hidden(*panel))
        .collect();
    if !shown.is_empty() {
        let mut patch = Stored::default();
        for panel in &shown {
            match panel {
                Panel::Side => patch.side_hidden = Some(true),
                Panel::Insp => patch.insp_hidden = Some(true),
                Panel::Strip => patch.strip_hidden = Some(true),
            }
        }
        return ToggleAll {
            patch,
            away: Some(shown),
        };
    }
    let mut back: Vec<Panel> = away
        .unwrap_or(&[])
        .iter()
        .copied()
        .filter(|panel| panels.contains(panel))
        .collect();
    if back.is_empty() {
        back = panels.to_vec();
    }
    let mut patch = Stored::default();
    for panel in &back {
        match panel {
            Panel::Side => patch.side_hidden = Some(false),
            Panel::Insp => patch.insp_hidden = Some(false),
            Panel::Strip => patch.strip_hidden = Some(false),
        }
    }
    ToggleAll { patch, away: None }
}

/// The layout mode for a page: the album pages follow the review view.
pub fn layout_mode(page: &str, view: &str) -> LayoutMode {
    match page {
        "Library" | "library" => LayoutMode::Library,
        "known" | "benchmark" | "Settings" | "settings" => LayoutMode::Settings,
        "Scan" | "scan" | "Identify" | "identify" => LayoutMode::Progress,
        _ => match view {
            "loupe" => LayoutMode::Loupe,
            _ => LayoutMode::Grid,
        },
    }
}

/// The inspector sits over the photos instead of beside them, in a compact
/// window's grid.
pub fn inspector_overlays(mode: LayoutMode, vw: f64) -> bool {
    mode == LayoutMode::Grid && vw < COMPACT_WIDTH
}

/// Sidebar sections remember open or closed per mode: Library and Loupe keep
/// their own.
pub fn section_key(mode: LayoutMode, id: &str) -> String {
    format!("conrod.side.{}.{id}", mode.id())
}

pub fn parse_section_open(raw: Option<&str>, fallback: bool) -> bool {
    match raw {
        Some("1") => true,
        Some("0") => false,
        _ => fallback,
    }
}

/// Thumbnail width steps for the album slider, in px. Albums open on 280.
pub const CELL_STEPS: [f64; 5] = [200.0, 240.0, 280.0, 340.0, 420.0];
/// The least card width steps for Review's slider, in px: a culling grid
/// wants many frames in view, so it opens on 150 (five cards across the
/// Review stage of a 1440 px window with both side panels open).
pub const BURST_CELL_STEPS: [f64; 5] = [120.0, 150.0, 200.0, 280.0, 400.0];
pub const DEFAULT_CELL_ALBUMS: f64 = 280.0;
pub const DEFAULT_CELL_BURSTS: f64 = 150.0;
/// The Import sheet's wall, on Review's steps: photos to know a shoot by.
pub const DEFAULT_CELL_IMPORT: f64 = 200.0;

/// The slider's steps for one grid ("albums", "bursts" or "import").
pub fn cell_steps(kind: &str) -> &'static [f64; 5] {
    if kind == "albums" {
        &CELL_STEPS
    } else {
        &BURST_CELL_STEPS
    }
}

/// The default width of one grid ("albums", "bursts" or "import").
pub fn default_cell(kind: &str) -> f64 {
    match kind {
        "albums" => DEFAULT_CELL_ALBUMS,
        "import" => DEFAULT_CELL_IMPORT,
        _ => DEFAULT_CELL_BURSTS,
    }
}

/// The step nearest a stored width, so an old or odd value still lands on the
/// slider.
pub fn cell_index(kind: &str, width: f64) -> usize {
    let steps = cell_steps(kind);
    let mut best = 0;
    for (i, step) in steps.iter().enumerate().skip(1) {
        if (step - width).abs() < (steps[best] - width).abs() {
            best = i;
        }
    }
    best
}

/// One + or - press: the next width up or down, held at the ends.
pub fn step_cell(kind: &str, width: f64, delta: f64) -> f64 {
    let sign = if delta == 0.0 {
        0
    } else if delta > 0.0 {
        1
    } else {
        -1
    };
    let steps = cell_steps(kind);
    let i = (cell_index(kind, width) as i64 + sign).clamp(0, steps.len() as i64 - 1) as usize;
    steps[i]
}

pub fn parse_cell(kind: &str, raw: Option<&str>, fallback: f64) -> f64 {
    raw.and_then(|text| text.trim().parse::<f64>().ok())
        .filter(|value| value.is_finite() && *value > 0.0)
        .map(|value| cell_steps(kind)[cell_index(kind, value)])
        .unwrap_or(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_follow_the_window_the_sidebar_is_away_in_the_loupe_the_inspector_is_an_overlay_at_1366(
    ) {
        let grid = defaults_for(LayoutMode::Grid, 1920.0, 1080.0);
        assert_eq!(
            (grid.side_hidden, grid.insp_hidden, grid.side_w, grid.insp_w),
            (false, false, 248.0, 320.0)
        );
        assert!(defaults_for(LayoutMode::Grid, 1366.0, 768.0).insp_hidden);
        let loupe = defaults_for(LayoutMode::Loupe, 1920.0, 1080.0);
        assert_eq!(
            (
                loupe.side_hidden,
                loupe.insp_hidden,
                loupe.strip_hidden,
                loupe.strip_h
            ),
            (true, false, false, 124.0)
        );
        let small = defaults_for(LayoutMode::Loupe, 1366.0, 768.0);
        assert_eq!((small.insp_w, small.strip_h), (288.0, 112.0));
        let big = defaults_for(LayoutMode::Grid, 2560.0, 1440.0);
        assert_eq!((big.side_w, big.insp_w), (248.0, 360.0));
        assert_eq!(
            defaults_for(LayoutMode::Loupe, 2560.0, 1440.0).strip_h,
            140.0
        );
    }

    #[test]
    fn modes_without_a_panel_never_show_it() {
        let stored = Stored {
            insp_hidden: Some(false),
            strip_hidden: Some(false),
            ..Stored::default()
        };
        let library = resolve_layout(LayoutMode::Library, 1920.0, 1080.0, &stored);
        assert_eq!(
            (
                library.insp_hidden,
                library.strip_hidden,
                library.side_hidden
            ),
            (true, true, false)
        );
        let stored = Stored {
            strip_hidden: Some(false),
            ..Stored::default()
        };
        assert!(resolve_layout(LayoutMode::Grid, 1920.0, 1080.0, &stored).strip_hidden);
    }

    #[test]
    fn a_stored_choice_wins_over_the_default_and_widths_are_clamped_to_the_window() {
        let stored = Stored {
            side_hidden: Some(true),
            insp_hidden: Some(true),
            side_w: Some(100.0),
            insp_w: Some(9999.0),
            ..Stored::default()
        };
        let r = resolve_layout(LayoutMode::Grid, 1920.0, 1080.0, &stored);
        assert!(r.side_hidden);
        assert_eq!(r.side_w, 200.0);
        assert_eq!(r.insp_w, 576.0);
        assert_eq!(clamp_side(9999.0, 1000.0), 250.0);
        assert_eq!(clamp_insp(1.0, 1000.0), 280.0);
        assert_eq!(clamp_strip(500.0, 1000.0), 250.0);
        assert_eq!(clamp_strip(10.0, 1000.0), 88.0);
    }

    #[test]
    fn stored_layout_is_repaired_only_booleans_and_finite_numbers_survive() {
        assert_eq!(parse_layout(None), Stored::default());
        assert_eq!(parse_layout(Some("not json")), Stored::default());
        let raw = serde_json::json!({
            "sideHidden": "yes",
            "inspHidden": true,
            "sideW": "9",
            "inspW": 300,
            "extra": 1,
        })
        .to_string();
        assert_eq!(
            parse_layout(Some(&raw)),
            Stored {
                insp_hidden: Some(true),
                insp_w: Some(300.0),
                ..Stored::default()
            }
        );
        // A width written by the shell reads back as the same choices.
        let stored = Stored {
            side_hidden: Some(true),
            insp_w: Some(321.0),
            ..Stored::default()
        };
        assert_eq!(parse_layout(Some(&write_layout(&stored))), stored);
    }

    #[test]
    fn toggling_one_panel_flips_what_shows_now_and_ignores_a_panel_the_mode_lacks() {
        let stored = Stored::default();
        let grid = resolve_layout(LayoutMode::Grid, 1920.0, 1080.0, &stored);
        assert_eq!(
            toggle_panel(LayoutMode::Grid, &grid, Panel::Side),
            Stored {
                side_hidden: Some(true),
                ..Stored::default()
            }
        );
        assert_eq!(
            toggle_panel(LayoutMode::Grid, &grid, Panel::Strip),
            Stored::default()
        );
        let loupe = resolve_layout(LayoutMode::Loupe, 1920.0, 1080.0, &stored);
        assert_eq!(
            toggle_panel(LayoutMode::Loupe, &loupe, Panel::Side),
            Stored {
                side_hidden: Some(false),
                ..Stored::default()
            }
        );
    }

    #[test]
    fn backslash_hides_every_panel_then_brings_back_the_same_set() {
        let stored = Stored::default();
        let loupe = resolve_layout(LayoutMode::Loupe, 1920.0, 1080.0, &stored);
        let hide = toggle_all(LayoutMode::Loupe, &loupe, None);
        assert_eq!(
            hide.patch,
            Stored {
                insp_hidden: Some(true),
                strip_hidden: Some(true),
                ..Stored::default()
            }
        );
        assert_eq!(hide.away, Some(vec![Panel::Insp, Panel::Strip]));
        let gone = resolve_layout(LayoutMode::Loupe, 1920.0, 1080.0, &hide.patch);
        let back = toggle_all(LayoutMode::Loupe, &gone, hide.away.as_deref());
        assert_eq!(
            back.patch,
            Stored {
                insp_hidden: Some(false),
                strip_hidden: Some(false),
                ..Stored::default()
            }
        );
        let stored = Stored {
            side_hidden: Some(true),
            insp_hidden: Some(true),
            ..Stored::default()
        };
        let grid = resolve_layout(LayoutMode::Grid, 1920.0, 1080.0, &stored);
        assert_eq!(
            toggle_all(LayoutMode::Grid, &grid, None).patch.side_hidden,
            Some(false)
        );
    }

    #[test]
    fn layout_mode_follows_the_page_and_the_review_view() {
        assert_eq!(layout_mode("Library", "grid"), LayoutMode::Library);
        assert_eq!(layout_mode("Settings", "grid"), LayoutMode::Settings);
        // The two table pages hang off Settings: the sidebar, and no
        // inspector or filmstrip (`Known.tsx` is hosted as a catalogue).
        assert_eq!(layout_mode("known", ""), LayoutMode::Settings);
        assert_eq!(layout_mode("benchmark", ""), LayoutMode::Settings);
        assert_eq!(layout_mode("Scan", "grid"), LayoutMode::Progress);
        assert_eq!(layout_mode("Identify", "grid"), LayoutMode::Progress);
        assert_eq!(layout_mode("Review", "loupe"), LayoutMode::Loupe);
        assert_eq!(layout_mode("Review", "grid"), LayoutMode::Grid);
        assert!(inspector_overlays(LayoutMode::Grid, 1366.0));
        assert!(!inspector_overlays(LayoutMode::Loupe, 1366.0));
    }

    #[test]
    fn sidebar_sections_remember_open_or_closed_per_mode() {
        assert_ne!(
            section_key(LayoutMode::Library, "status"),
            section_key(LayoutMode::Loupe, "status")
        );
        assert!(!parse_section_open(Some("0"), true));
        assert!(parse_section_open(Some("1"), false));
        assert!(parse_section_open(None, true));
        assert!(!parse_section_open(Some("junk"), false));
    }

    #[test]
    fn the_size_slider_has_five_steps_and_moves_one_and_holds_at_the_ends() {
        assert_eq!(CELL_STEPS, [200.0, 240.0, 280.0, 340.0, 420.0]);
        assert_eq!(BURST_CELL_STEPS, [120.0, 150.0, 200.0, 280.0, 400.0]);
        assert_eq!(default_cell("albums"), 280.0);
        assert_eq!(default_cell("bursts"), 150.0);
        assert_eq!(default_cell("import"), 200.0);
        assert_eq!(step_cell("albums", 340.0, 1.0), 420.0);
        assert_eq!(step_cell("albums", 420.0, 1.0), 420.0);
        assert_eq!(step_cell("albums", 200.0, -1.0), 200.0);
        assert_eq!(step_cell("albums", 280.0, -1.0), 240.0);
        assert_eq!(step_cell("bursts", 150.0, 1.0), 200.0);
        assert_eq!(step_cell("bursts", 120.0, -1.0), 120.0);
        assert_eq!(cell_index("albums", 300.0), 2);
        assert_eq!(cell_index("bursts", 150.0), 1);
        assert_eq!(parse_cell("albums", Some("999"), 280.0), 420.0);
        assert_eq!(parse_cell("bursts", Some("999"), 150.0), 400.0);
        assert_eq!(parse_cell("albums", None, 280.0), 280.0);
        assert_eq!(parse_cell("albums", Some("abc"), 340.0), 340.0);
    }

    #[test]
    fn the_sidebar_is_the_same_width_on_every_screen_and_window_size() {
        let mut widths = Vec::new();
        for mode in LayoutMode::ALL {
            for (w, h) in [(1366.0, 768.0), (1920.0, 1080.0), (2560.0, 1440.0)] {
                let width = defaults_for(mode, w, h).side_w;
                if !widths.contains(&width) {
                    widths.push(width);
                }
            }
        }
        assert_eq!(widths, vec![248.0]);
    }
}
