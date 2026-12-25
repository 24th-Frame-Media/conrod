//! The Library wall: album state, the one status filter, the two labelled rows
//! and one card's whole anatomy.
//!
//! Port of `frontend/src/lib/library.mjs`. The formatters mirror
//! `frontend/src/lib/format.ts` (ported in `format.rs`), so the numbers and
//! dates read the same as the cover and filter row always did.

use crate::format;
use crate::i18n::t;
pub use crate::job_state::JobContext;
use crate::job_state::{base_status, derive, queued_text, JobState, JobStatus};
use crate::types::Job;

/// The status filter's options, in the sidebar's order.
pub fn status_options() -> Vec<(&'static str, String)> {
    vec![
        ("all", t("All statuses", None, None)),
        ("ready", t("Ready to review", None, None)),
        ("scanning", t("Scanning", None, None)),
        ("queued", t("Queued", None, None)),
        ("stopped", t("Stopped", None, None)),
        ("retry", t("Some photos failed", None, None)),
    ]
}

/// The sort select's options.
pub fn sort_options() -> Vec<(&'static str, String)> {
    vec![
        ("newest", t("Newest first", None, None)),
        ("oldest", t("Oldest first", None, None)),
        ("name", t("Name A–Z", None, None)),
        ("photos", t("Most photos", None, None)),
    ]
}

/// The count nouns, marked for the catalog tool: they reach `t()` through
/// `plural` as variables, so the extractor cannot see them at the call sites.
pub fn count_nouns() -> [(&'static str, &'static str); 10] {
    [
        ("album", "album"),
        ("albums", "albums"),
        ("copy", "copy"),
        ("copies", "copies"),
        ("frame", "frame"),
        ("frames", "frames"),
        ("photo", "photo"),
        ("photos", "photos"),
        ("setting", "setting"),
        ("settings", "settings"),
    ]
}

/// "{count} {noun}", with the noun picked by English one/many.
pub fn plural(n: i64, one: &str) -> String {
    plural_named(n, one, &format!("{one}s"))
}

/// "{count} {noun}" with both English forms given.
pub fn plural_named(n: i64, one: &str, many: &str) -> String {
    format::plural(n, one, many)
}

/// A whole percent, clamped to 0..100; zero for an empty whole.
pub fn pct(done: i64, total: i64) -> i64 {
    format::pct(done, total)
}

/// "8 Oct 2025" from epoch seconds.
pub fn short_date(unix: f64) -> String {
    format::short_date(unix)
}

/// ` · 3 copies hidden` for an album whose byte-identical copies are collapsed.
pub fn hidden_copies(copies: Option<i64>) -> String {
    format::hidden_copies(copies)
}

/// "Queued · 2nd in line" for an album at `position` in the waiting list.
pub fn queue_label(position: i64) -> String {
    format::queue_label(position)
}

/// An album count with its noun.
pub fn album_count(n: i64) -> String {
    plural(n, "album")
}

/// "Needs attention · 2".
pub fn group_title(name: &str, count: i64) -> String {
    t(
        "{group} · {count}",
        Some(&[
            ("group", name.to_string()),
            ("count", crate::i18n::fmt_number(count as f64)),
        ]),
        None,
    )
}

/// Cover cards never get narrower than this, whatever the thumbnail slider says.
pub const GRID_MIN: i64 = 200;
/// The thumbnail slider's five widths in px, as `CELL_STEPS` in
/// `frontend/src/lib/layout.mjs`. Albums open on 280.
pub const CELL_STEPS: [i64; 5] = [200, 240, 280, 340, 420];
/// The album wall's default cell.
pub const DEFAULT_CELL: i64 = 280;

/// The step nearest a stored width, so an old or odd value still lands on the
/// slider. `frontend/src/lib/layout.mjs::cellIndex`.
pub fn cell_index(width: i64) -> usize {
    let mut best = 0;
    for i in 1..CELL_STEPS.len() {
        if (CELL_STEPS[i] - width).abs() < (CELL_STEPS[best] - width).abs() {
            best = i;
        }
    }
    best
}

/// One + or - press: the next width up or down, held at the ends.
/// `frontend/src/lib/layout.mjs::stepCell`.
pub fn cell_step(width: i64, delta: i64) -> i64 {
    let last = CELL_STEPS.len() as i64 - 1;
    let at = (cell_index(width) as i64 + delta.signum()).clamp(0, last);
    CELL_STEPS[at as usize]
}

/// The shortest track: the slider's cell, but never under a readable card.
pub fn grid_min(cell: i64) -> i64 {
    GRID_MIN.max(cell)
}

/// The grid template the album wall uses: as many columns as fit, every one
/// the same width.
pub fn grid_template(cell: i64) -> String {
    format!("repeat(auto-fill, minmax(min(100%, max({GRID_MIN}px, {cell}px)), 1fr))")
}

/// How many whole columns fit a content width, for measuring the card size.
pub fn grid_columns(content_width: f64, cell: i64, gap: f64) -> usize {
    let min = grid_min(cell) as f64;
    (((content_width + gap) / (min + gap)).floor() as i64).max(1) as usize
}

/// The width one card gets in a full row: every column is a 1fr share of the content.
pub fn grid_card_width(content_width: f64, cell: i64, gap: f64) -> i64 {
    let columns = grid_columns(content_width, cell, gap);
    ((content_width - gap * (columns as f64 - 1.0)) / columns as f64).round() as i64
}

/// How many columns one group actually uses: as many whole tracks as fit the
/// content width, but no more than the group holds, so a short group fills
/// its row instead of stopping one or more tracks short of the right edge
/// (audit R5: at 1440 px a two-album group in a three-track row left the
/// last ~400 px of the stage empty). An empty group reports the fit count;
/// nothing draws for it either way.
pub fn grid_group_columns(content_width: f64, cell: i64, gap: f64, group_len: usize) -> usize {
    let fit = grid_columns(content_width, cell, gap);
    if group_len == 0 {
        fit
    } else {
        fit.min(group_len)
    }
}

/// The width one card gets in a group of `group_len` albums: the width a
/// full row gives, whatever the group holds. A short group leaves the end of
/// its row empty rather than stretching: every card on the page is one size,
/// the size the slider chose, and three albums on a wide screen stay cards
/// instead of billboards.
pub fn grid_group_card_width(content_width: f64, cell: i64, gap: f64, _group_len: usize) -> i64 {
    grid_card_width(content_width, cell, gap).max(1)
}

/// Where one arrow step lands on the album cards, as album ids per group
/// (attention first, then ready, as drawn) with each group's column count.
/// Left and right step through the flattened wall and stop at its ends.
/// Down and up move by rows within the group and cross into the next or
/// previous group at the same column (clamped to a short row's last card);
/// `column` is the one a run of them keeps to, past the short rows on its way.
/// With no current card (or a stale id) any arrow enters at the first card.
/// `None` when the wall holds no album.
pub fn card_nav_target(
    groups: &[&[i64]],
    columns: &[usize],
    current: i64,
    column: Option<usize>,
    dx: i32,
    dy: i32,
) -> Option<i64> {
    let flat: Vec<i64> = groups
        .iter()
        .flat_map(|group| group.iter().copied())
        .collect();
    let first = *flat.first()?;
    let at = flat.iter().position(|id| *id == current);
    let Some(at) = at else {
        return Some(first);
    };
    if dx != 0 {
        let next = (at as i32 + dx.signum()).clamp(0, flat.len() as i32 - 1);
        return Some(flat[next as usize]);
    }
    if dy == 0 {
        return Some(flat[at]);
    }
    let (group_at, row, own) = card_place(groups, columns, current)?;
    let cols_here = columns.get(group_at).copied().unwrap_or(1).max(1);
    let col = column.unwrap_or(own);
    let here = groups[group_at];
    let in_row = |row: usize| here[(row * cols_here + col.min(cols_here - 1)).min(here.len() - 1)];
    if dy > 0 {
        if row < (here.len() - 1) / cols_here {
            return Some(in_row(row + 1));
        }
        // Cross into the next non-empty group at the same column.
        for next in (group_at + 1)..groups.len() {
            if groups[next].is_empty() {
                continue;
            }
            return Some(groups[next][col.min(groups[next].len() - 1)]);
        }
        Some(flat[at])
    } else {
        if row > 0 {
            return Some(in_row(row - 1));
        }
        // Cross into the previous non-empty group's last row, same column.
        for prev in (0..group_at).rev() {
            let group = groups[prev];
            if group.is_empty() {
                continue;
            }
            let cols_prev = columns.get(prev).copied().unwrap_or(1).max(1);
            let last_row = (group.len() - 1) / cols_prev;
            let target = (last_row * cols_prev + col.min(cols_prev - 1)).min(group.len() - 1);
            return Some(group[target]);
        }
        Some(flat[at])
    }
}

/// One album card's group, row and column on the wall.
pub fn card_place(groups: &[&[i64]], columns: &[usize], id: i64) -> Option<(usize, usize, usize)> {
    groups.iter().enumerate().find_map(|(group_at, group)| {
        let at = group.iter().position(|card| *card == id)?;
        let cols = columns.get(group_at).copied().unwrap_or(1).max(1);
        Some((group_at, at / cols, at % cols))
    })
}

/// How far the scrolled column must move to reveal a card, scrolling just
/// enough and no further. `current` is the scrolled amount (0 at the top,
/// growing downward); the card sits at `card_y` with height `card_h` in the
/// content, the viewport shows `viewport_h`, and the content is
/// `content_h` tall. A card already in view keeps `current`; a card below
/// the fold scrolls up by the missing amount, a card above scrolls back
/// down to its top. A card at least as tall as the viewport aligns its top.
/// The result never scrolls past either end of the content.
pub fn reveal_scroll(
    current: f64,
    card_y: f64,
    card_h: f64,
    viewport_h: f64,
    content_h: f64,
) -> f64 {
    let max = (content_h - viewport_h).max(0.0);
    let clamped = current.clamp(0.0, max);
    if viewport_h <= 0.0 || content_h <= 0.0 {
        return 0.0;
    }
    let card_h = card_h.max(0.0);
    let target = if card_h >= viewport_h {
        card_y
    } else if card_y < clamped {
        card_y
    } else if card_y + card_h > clamped + viewport_h {
        card_y + card_h - viewport_h
    } else {
        clamped
    };
    target.clamp(0.0, max)
}

/// What the Library screen knows about the running scan, the queue and the
/// background operations: the one context every album state is derived from.
pub type LibraryContext = JobContext;

/// One bucket per album state, from the album's one job state: a rescan is as
/// "scanning" as a scan, a finished snapshot never counts and the engine's
/// queue wins over the stored status.
pub fn status_bucket(job: &Job, ctx: &LibraryContext) -> &'static str {
    bucket_of(job, &derive(job, ctx))
}

fn bucket_of(job: &Job, state: &JobState) -> &'static str {
    if job.total == 0 {
        return "empty";
    }
    let status = if state.exporting() {
        base_status(job, None)
    } else {
        state.status
    };
    match status {
        JobStatus::Running | JobStatus::Paused => "scanning",
        JobStatus::Queued => "queued",
        JobStatus::Error => "error",
        JobStatus::DoneErrors => "retry",
        JobStatus::Stopped => "stopped",
        JobStatus::Indexed => "indexed",
        JobStatus::Done | JobStatus::Idle => "done",
    }
}

/// Needs attention is everything that is not a finished / indexed album.
pub fn is_attention(job: &Job, ctx: &LibraryContext) -> bool {
    !matches!(status_bucket(job, ctx), "done" | "indexed")
}

/// Search matches the album label case-insensitively.
pub fn matches_search(job: &Job, search: &str) -> bool {
    let needle = search.trim().to_lowercase();
    needle.is_empty() || job.label.to_lowercase().contains(&needle)
}

/// The status select filters both groups by bucket.
pub fn matches_status(job: &Job, status: &str, ctx: &LibraryContext) -> bool {
    if status.is_empty() || status == "all" {
        return true;
    }
    let bucket = status_bucket(job, ctx);
    match status {
        "ready" => bucket == "done" || bucket == "indexed",
        "scanning" => bucket == "scanning" || bucket == "empty",
        "queued" => bucket == "queued",
        "stopped" => bucket == "stopped",
        "retry" => bucket == "retry" || bucket == "error",
        _ => true,
    }
}

/// Search and status combined, in the albums' own order.
pub fn visible_jobs(jobs: &[Job], search: &str, status: &str, ctx: &LibraryContext) -> Vec<Job> {
    jobs.iter()
        .filter(|job| matches_search(job, search) && matches_status(job, status, ctx))
        .cloned()
        .collect()
}

/// One status row with its count.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusCount {
    pub value: &'static str,
    pub label: String,
    pub count: usize,
}

/// The one status filter's counts, in option order.
pub fn status_counts(jobs: &[Job], ctx: &LibraryContext) -> Vec<StatusCount> {
    status_options()
        .into_iter()
        .map(|(value, label)| StatusCount {
            value,
            label,
            count: jobs
                .iter()
                .filter(|job| matches_status(job, value, ctx))
                .count(),
        })
        .collect()
}

/// The counts worth a row in the sidebar: the statuses some album has, and the
/// one in use, `active`. None at all while every album has the same one, as
/// there is nothing to choose between then.
pub fn status_rows(jobs: &[Job], active: &str, ctx: &LibraryContext) -> Vec<StatusCount> {
    let rows: Vec<StatusCount> = status_counts(jobs, ctx)
        .into_iter()
        .filter(|row| row.count > 0 || row.value == active || row.value == "all")
        .collect();
    let narrows = rows.iter().any(|row| row.count < jobs.len());
    if narrows || (active != "all" && !jobs.is_empty()) {
        rows
    } else {
        Vec::new()
    }
}

fn sort_compare(a: &Job, b: &Job, sort: &str) -> std::cmp::Ordering {
    match sort {
        "oldest" => a.created_at.total_cmp(&b.created_at),
        "name" => crate::review::cmp_locale(&a.label, &b.label),
        "photos" => b.total.cmp(&a.total),
        _ => b.created_at.total_cmp(&a.created_at),
    }
}

/// The two labelled rows of albums.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct GroupedAlbums {
    pub attention: Vec<Job>,
    pub ready: Vec<Job>,
}

/// Split into the two labelled rows. Needs attention keeps a fixed precedence
/// (active → empty → queue order → stopped → errors); the chosen sort breaks
/// ties inside each band and orders the Ready to review row.
pub fn group_albums(jobs: &[Job], ctx: &LibraryContext, sort: &str) -> GroupedAlbums {
    let mut attention = Vec::new();
    let mut ready = Vec::new();
    for job in jobs {
        if is_attention(job, ctx) {
            attention.push(job.clone());
        } else {
            ready.push(job.clone());
        }
    }
    let rank = |job: &Job| -> i64 {
        match status_bucket(job, ctx) {
            "scanning" => {
                if Some(job.id) == ctx.active_job {
                    0
                } else {
                    1
                }
            }
            "empty" => 2,
            "queued" => match ctx.queue.iter().position(|id| *id == job.id) {
                Some(position) => 10 + position as i64,
                None => 10 + 999,
            },
            "stopped" => 1000,
            _ => 2000,
        }
    };
    attention.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| sort_compare(a, b, sort)));
    ready.sort_by(|a, b| sort_compare(a, b, sort));
    GroupedAlbums { attention, ready }
}

/// A card chip.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Chip {
    pub text: String,
    pub tone: String,
}

/// The card's one primary action.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Primary {
    pub label: String,
    pub action: String,
    pub hint: String,
}

/// What one card is drawn from besides its row: the engine's context, and
/// whether a scan elsewhere makes "resume" an "add to queue".
#[derive(Debug, Clone, Default, PartialEq)]
pub struct CardOptions {
    pub ctx: JobContext,
    pub scanning_elsewhere: bool,
}

/// One album card's whole anatomy: every card has the same keys.
#[derive(Debug, Clone, PartialEq)]
pub struct CardView {
    pub bucket: &'static str,
    pub chip: Chip,
    pub primary: Primary,
    pub meta: String,
    pub badge: Option<String>,
    pub placeholder: bool,
    pub bar: bool,
    pub percent: i64,
    pub why: String,
}

/// Plain description of an album card: chip, primary action, meta line, badge,
/// placeholder and cover bar.
pub fn card_view(job: &Job, opts: &CardOptions) -> CardView {
    let state = derive(job, &opts.ctx);
    let bucket = bucket_of(job, &state);
    let percent = state.percent.unwrap_or(0);
    let left = (job.total - job.done).max(0);
    // A killed identify leaves a finished scan with unread subjects. That is a
    // reading stop, not a stopped scan: offer the Identify screen, never a rescan.
    let scan_complete = job.total > 0 && job.done >= job.total;
    let identify_stopped =
        bucket == "stopped" && scan_complete && job.identify_resume_stage.is_some();
    let mut meta = short_date(job.created_at) + &hidden_copies(job.copies);
    let badge = if job.total == 0 {
        None
    } else {
        Some(plural(job.total, "photo"))
    };
    let mut placeholder = false;
    let mut bar = false;
    let mut why = String::new();

    let (chip, primary) = match bucket {
        "empty" => {
            meta = t("Importing · no photos yet", None, None);
            placeholder = true;
            (
                Chip {
                    text: t("No photos yet", None, None),
                    tone: "warn".to_string(),
                },
                Primary {
                    label: t("View progress", None, None),
                    action: "open".to_string(),
                    hint: String::new(),
                },
            )
        }
        "scanning" => {
            bar = true;
            let run = [state.stage.as_str(), state.eta.as_str()]
                .iter()
                .filter(|part| !part.is_empty())
                .copied()
                .collect::<Vec<_>>()
                .join(" · ");
            if !run.is_empty() {
                meta = run;
            }
            (
                Chip {
                    text: state.chip_text(),
                    tone: "busy".to_string(),
                },
                Primary {
                    label: if state.locked {
                        t("View progress", None, None)
                    } else {
                        t("Open review", None, None)
                    },
                    action: "open".to_string(),
                    hint: state.lock_reason(),
                },
            )
        }
        "queued" => {
            meta = t("Starts when the current scan finishes", None, None);
            (
                Chip {
                    text: queued_text(state.queue_position),
                    tone: "warn".to_string(),
                },
                Primary {
                    label: t("Remove from queue", None, None),
                    action: "unqueue".to_string(),
                    hint: String::new(),
                },
            )
        }
        "stopped" => {
            let chip = Chip {
                text: if identify_stopped {
                    t("Identify stopped", None, None)
                } else {
                    t(
                        "Stopped at {percent}% · {frames} left",
                        Some(&[
                            ("percent", percent.to_string()),
                            ("frames", plural(left, "photo")),
                        ]),
                        None,
                    )
                },
                tone: "warn".to_string(),
            };
            let primary = if identify_stopped {
                Primary {
                    label: t("Resume identify", None, None),
                    action: "identify".to_string(),
                    hint: String::new(),
                }
            } else if opts.scanning_elsewhere {
                Primary {
                    label: t("Add to queue", None, None),
                    action: "resume".to_string(),
                    hint: t("Starts when the current scan finishes.", None, None),
                }
            } else {
                Primary {
                    label: t("Resume scan", None, None),
                    action: "resume".to_string(),
                    hint: String::new(),
                }
            };
            (chip, primary)
        }
        "retry" => {
            why = job
                .error_samples
                .first()
                .map(|sample| sample.trim().to_string())
                .unwrap_or_default();
            (
                Chip {
                    text: t(
                        "{photos} could not be read",
                        Some(&[("photos", plural(job.errors.unwrap_or(0), "photo"))]),
                        None,
                    ),
                    tone: "bad".to_string(),
                },
                Primary {
                    label: t("Try the failed photos again", None, None),
                    action: "resume".to_string(),
                    hint: String::new(),
                },
            )
        }
        "error" => {
            meta = t("Nothing already measured is lost.", None, None);
            (
                Chip {
                    text: t("Folder not reachable", None, None),
                    tone: "bad".to_string(),
                },
                Primary {
                    label: t("Resume scan", None, None),
                    action: "resume".to_string(),
                    hint: String::new(),
                },
            )
        }
        "indexed" => (
            Chip {
                text: t("Ready to cull", None, None),
                tone: "ready".to_string(),
            },
            Primary {
                label: t("Suggest keepers", None, None),
                action: "resume".to_string(),
                hint: String::new(),
            },
        ),
        _ => (
            Chip {
                text: t("Ready to review", None, None),
                tone: "ready".to_string(),
            },
            Primary {
                label: t("Open review", None, None),
                action: "open".to_string(),
                hint: String::new(),
            },
        ),
    };

    CardView {
        bucket,
        chip,
        primary,
        meta,
        badge,
        placeholder,
        bar,
        percent,
        why,
    }
}

/// One row of the card's `...` menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlbumMenuItem {
    pub id: &'static str,
    pub label: String,
    pub danger: bool,
    pub disabled: bool,
}

/// The card's `...` menu: the album actions the engine already exposes. A
/// locked album has no Review: its first entry opens its progress instead.
pub fn album_menu(job: &Job, ctx: &LibraryContext) -> Vec<AlbumMenuItem> {
    let state = derive(job, ctx);
    let bucket = bucket_of(job, &state);
    let locked = state.locked || matches!(bucket, "empty" | "scanning" | "queued");
    vec![
        AlbumMenuItem {
            id: "open",
            label: if locked {
                t("View progress", None, None)
            } else {
                t("Open review", None, None)
            },
            danger: false,
            disabled: false,
        },
        AlbumMenuItem {
            id: "rename",
            label: t("Rename album…", None, None),
            danger: false,
            disabled: false,
        },
        AlbumMenuItem {
            id: "rescan",
            label: t("Scan again", None, None),
            danger: false,
            disabled: locked,
        },
        AlbumMenuItem {
            id: "forget",
            label: t("Forget album…", None, None),
            danger: true,
            disabled: false,
        },
    ]
}

/// The sticky status strip's error copy.
pub fn error_banner(label: &str, kind: &str) -> String {
    match kind {
        "disk_full" => t(
            "The drive with Conrod's saved previews is full. Clear them in Settings → Advanced, then press Resume. Nothing already measured is lost.",
            None,
            None,
        ),
        "exiftool_missing" => t(
            "ExifTool was not found, so focus points cannot be read. Conrod goes by the sharpest subject instead.",
            None,
            None,
        ),
        "no_gpu" => t(
            "No graphics card found. Conrod finds subjects on the processor instead, more slowly.",
            None,
            None,
        ),
        _ => t(
            "{album} is not reachable. Is its drive connected? Then press Resume scan. Nothing already measured is lost.",
            Some(&[("album", label.to_string())]),
            None,
        ),
    }
}

/// The setup state behind the strip's right-hand line.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Setup {
    pub needed: bool,
    pub ready: i64,
    pub total: i64,
}

/// Right-hand setup wording; `None` when every model is ready.
pub fn setup_line(setup: Option<Setup>) -> Option<String> {
    let setup = setup?;
    if !setup.needed {
        return None;
    }
    Some(t(
        "Setup needed: {ready} of {total} downloads ready",
        Some(&[
            ("ready", setup.ready.to_string()),
            ("total", setup.total.to_string()),
        ]),
        None,
    ))
}

/// The running album's live numbers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ScanLine {
    pub label: String,
    /// `None` until the run knows its share.
    pub percent: Option<i64>,
    pub stage: Option<String>,
    pub eta: Option<String>,
}

/// An error the strip must show above any scan.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StripError {
    pub label: String,
    pub kind: String,
}

/// What the strip's left side shows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StripWork {
    pub error: Option<StripError>,
    pub scan: Option<ScanLine>,
    pub queue_labels: Vec<String>,
    pub elsewhere: bool,
}

/// The strip's left-hand work line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkLine {
    pub text: String,
    pub tone: &'static str,
    pub watch: bool,
}

/// The strip's left-hand work line.
pub fn strip_work(opts: &StripWork) -> WorkLine {
    if let Some(error) = &opts.error {
        return WorkLine {
            text: error_banner(&error.label, &error.kind),
            tone: "bad",
            watch: false,
        };
    }
    if let Some(scan) = &opts.scan {
        if opts.elsewhere {
            return WorkLine {
                text: t(
                    "A scan is running on {album}. Other albums can be added to the queue.",
                    Some(&[("album", scan.label.clone())]),
                    None,
                ),
                tone: "busy",
                watch: true,
            };
        }
        let mut bits = vec![t(
            "Scanning {album}",
            Some(&[("album", scan.label.clone())]),
            None,
        )];
        bits.extend(scan.percent.map(|percent| format!("{percent}%")));
        if let Some(stage) = &scan.stage {
            bits.push(stage.clone());
        }
        if let Some(eta) = &scan.eta {
            bits.push(eta.clone());
        }
        return WorkLine {
            text: bits.join(" · "),
            tone: "busy",
            watch: true,
        };
    }
    if !opts.queue_labels.is_empty() {
        return WorkLine {
            text: t(
                "{albums} waiting to scan · {album} starts next",
                Some(&[
                    ("albums", plural(opts.queue_labels.len() as i64, "album")),
                    ("album", opts.queue_labels[0].clone()),
                ]),
                None,
            ),
            tone: "warn",
            watch: false,
        };
    }
    WorkLine {
        text: t("No scan running", None, None),
        tone: "idle",
        watch: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::job_state::{LiveJob, OperationLive};

    fn job(id: i64, label: &str, status: &str, total: i64, done: i64, created_at: f64) -> Job {
        Job {
            id,
            label: label.to_string(),
            status: status.to_string(),
            total,
            done,
            created_at,
            ..Job::default()
        }
    }

    fn done() -> Job {
        Job {
            root: "D:\\Photos\\Bathurst".into(),
            copies: Some(3),
            ..job(1, "Bathurst 1000", "done", 1284, 1284, 1789000000.0)
        }
    }

    fn indexed() -> Job {
        job(2, "Indexed shoot", "indexed", 612, 612, 1786000000.0)
    }

    fn scanning() -> Job {
        job(3, "Sunday hillclimb", "scanning", 120, 62, 1789900000.0)
    }

    fn stopped() -> Job {
        job(4, "Wakefield twilight", "stopped", 340, 118, 1783000000.0)
    }

    fn queued() -> Job {
        job(5, "Phillip Island", "queued", 612, 0, 1786000000.0)
    }

    fn retry() -> Job {
        Job {
            errors: Some(3),
            ..job(6, "Needs a retry", "done_errors", 100, 100, 1785000000.0)
        }
    }

    fn empty() -> Job {
        job(7, "Fresh import", "scanning", 0, 0, 1789950000.0)
    }

    fn ctx() -> LibraryContext {
        LibraryContext::default()
    }

    #[test]
    fn the_small_formatters_keep_the_wording_the_cover_and_filter_row_use() {
        assert_eq!(plural(1, "photo"), "1 photo");
        assert_eq!(plural(1284, "photo"), "1,284 photos");
        assert_eq!(pct(62, 120), 52);
        assert_eq!(pct(0, 0), 0);
        assert_eq!(queue_label(0), "Queued · 1st in line");
        assert_eq!(queue_label(1), "Queued · 2nd in line");
        assert_eq!(queue_label(10), "Queued · 11th in line");
        assert_eq!(album_count(4), "4 albums");
        assert_eq!(album_count(1), "1 album");
        assert_eq!(group_title("Needs attention", 2), "Needs attention · 2");
        assert_eq!(hidden_copies(Some(3)), " · 3 copies hidden");
        assert_eq!(hidden_copies(Some(0)), "");
        // English dates read day first (en-GB) on every machine.
        assert_eq!(short_date(0.0), "1 Jan 1970");
    }

    #[test]
    fn the_status_and_sort_selects_carry_their_exact_labels() {
        assert_eq!(
            status_options()
                .into_iter()
                .map(|(_, label)| label)
                .collect::<Vec<_>>(),
            vec![
                "All statuses",
                "Ready to review",
                "Scanning",
                "Queued",
                "Stopped",
                "Some photos failed"
            ]
        );
        assert_eq!(
            sort_options()
                .into_iter()
                .map(|(_, label)| label)
                .collect::<Vec<_>>(),
            vec!["Newest first", "Oldest first", "Name A–Z", "Most photos"]
        );
    }

    #[test]
    fn status_bucket_names_every_state_and_the_engine_queue_wins() {
        assert_eq!(status_bucket(&done(), &ctx()), "done");
        assert_eq!(status_bucket(&indexed(), &ctx()), "indexed");
        assert_eq!(status_bucket(&scanning(), &ctx()), "scanning");
        assert_eq!(status_bucket(&stopped(), &ctx()), "stopped");
        assert_eq!(status_bucket(&queued(), &ctx()), "queued");
        assert_eq!(status_bucket(&retry(), &ctx()), "retry");
        assert_eq!(status_bucket(&empty(), &ctx()), "empty");
        assert_eq!(
            status_bucket(
                &Job {
                    status: "error".into(),
                    ..done()
                },
                &ctx()
            ),
            "error"
        );
        assert_eq!(
            status_bucket(
                &Job { id: 5, ..done() },
                &LibraryContext {
                    queue: vec![5],
                    ..LibraryContext::default()
                }
            ),
            "queued"
        );
    }

    #[test]
    fn only_done_and_indexed_albums_are_ready_to_review() {
        assert!(!is_attention(&done(), &ctx()));
        assert!(!is_attention(&indexed(), &ctx()));
        for job in [scanning(), stopped(), queued(), retry(), empty()] {
            assert!(is_attention(&job, &ctx()));
        }
    }

    #[test]
    fn search_matches_the_album_label_case_insensitively() {
        assert!(matches_search(&done(), "bath"));
        assert!(matches_search(&done(), "BATHURST"));
        assert!(matches_search(&done(), "  Bath  "));
        assert!(!matches_search(&done(), "zulu"));
        assert!(matches_search(&done(), ""));
    }

    #[test]
    fn the_status_select_filters_both_groups_by_bucket() {
        let jobs = [
            done(),
            indexed(),
            scanning(),
            queued(),
            stopped(),
            retry(),
            empty(),
        ];
        let ids = |status: &str| {
            jobs.iter()
                .filter(|job| matches_status(job, status, &ctx()))
                .map(|job| job.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("all"), vec![1, 2, 3, 5, 4, 6, 7]);
        assert_eq!(ids("ready"), vec![1, 2]);
        assert_eq!(ids("scanning"), vec![3, 7]);
        assert_eq!(ids("queued"), vec![5]);
        assert_eq!(ids("stopped"), vec![4]);
        assert_eq!(ids("retry"), vec![6]);
    }

    #[test]
    fn search_and_status_combine_into_the_visible_set() {
        let jobs = [done(), indexed(), scanning(), queued(), stopped()];
        let ids = |search: &str, status: &str| {
            visible_jobs(&jobs, search, status, &ctx())
                .iter()
                .map(|job| job.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("island", "all"), vec![5]);
        assert_eq!(ids("", "ready"), vec![1, 2]);
        assert_eq!(ids("bath", "ready"), vec![1]);
        assert!(ids("zulu", "all").is_empty());
    }

    #[test]
    fn the_ready_to_review_row_obeys_every_sort_value() {
        let jobs = [
            job(1, "Zulu", "done", 10, 10, 1000.0),
            job(2, "alpha", "done", 50, 50, 3000.0),
            job(3, "Mike", "done", 30, 30, 2000.0),
        ];
        let ids = |sort: &str| {
            group_albums(&jobs, &ctx(), sort)
                .ready
                .iter()
                .map(|job| job.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(ids("newest"), vec![2, 3, 1]);
        assert_eq!(ids("oldest"), vec![1, 3, 2]);
        assert_eq!(ids("name"), vec![2, 3, 1]);
        assert_eq!(ids("photos"), vec![2, 3, 1]);
    }

    #[test]
    fn needs_attention_keeps_active_empty_queue_order_stopped_errors() {
        let jobs = [
            retry(),
            stopped(),
            Job { id: 9, ..queued() },
            queued(),
            empty(),
            scanning(),
            done(),
        ];
        let grouped = group_albums(
            &jobs,
            &LibraryContext {
                active_job: Some(3),
                queue: vec![5, 9],
                ..LibraryContext::default()
            },
            "newest",
        );
        assert_eq!(
            grouped
                .attention
                .iter()
                .map(|job| job.id)
                .collect::<Vec<_>>(),
            vec![3, 7, 5, 9, 4, 6]
        );
        assert_eq!(
            grouped.ready.iter().map(|job| job.id).collect::<Vec<_>>(),
            vec![1]
        );
    }

    #[test]
    fn card_view_gives_every_state_the_same_six_parts_with_one_primary_action() {
        let ready = card_view(&done(), &CardOptions::default());
        assert_eq!(
            ready.chip,
            Chip {
                text: "Ready to review".into(),
                tone: "ready".into()
            }
        );
        assert_eq!(
            ready.primary,
            Primary {
                label: "Open review".into(),
                action: "open".into(),
                hint: String::new()
            }
        );
        assert_eq!(ready.badge.as_deref(), Some("1,284 photos"));
        assert_eq!(ready.meta, short_date(1789000000.0) + " · 3 copies hidden");
        assert!(!ready.placeholder);
        assert!(!ready.bar);

        let idx = card_view(&indexed(), &CardOptions::default());
        assert_eq!(
            idx.chip,
            Chip {
                text: "Ready to cull".into(),
                tone: "ready".into()
            }
        );
        assert_eq!(idx.primary.label, "Suggest keepers");
        assert_eq!(idx.primary.action, "resume");

        let live = card_view(
            &scanning(),
            &CardOptions {
                ctx: JobContext {
                    active_job: Some(3),
                    live: Some(LiveJob {
                        job_id: 3,
                        state: "running".into(),
                        stage: "detect".into(),
                        done: 158,
                        total: 2141,
                        share: 0.07,
                        eta_s: Some(120.0),
                        eta_confident: true,
                        ..LiveJob::default()
                    }),
                    ..JobContext::default()
                },
                ..CardOptions::default()
            },
        );
        assert_eq!(
            live.chip,
            Chip {
                text: "Scanning · 7%".into(),
                tone: "busy".into()
            }
        );
        assert_eq!(live.primary.label, "View progress");
        assert_eq!(live.primary.action, "open");
        assert_eq!(live.primary.hint, "Scanning — review opens when done");
        assert_eq!(live.percent, 7);
        assert!(live.bar);
        assert_eq!(live.meta, "Finding subjects · about 2 min left");
        // Without a snapshot the card still says it is scanning, from the row.
        assert_eq!(
            card_view(&scanning(), &CardOptions::default()).chip.text,
            "Scanning"
        );

        // A finished album that is being rescanned is not "Ready to review".
        let rescan = card_view(
            &done(),
            &CardOptions {
                ctx: JobContext {
                    operations: vec![OperationLive {
                        key: "Rescanning:1".into(),
                        kind: "Rescanning".into(),
                        job: 1,
                        done: 158,
                        total: 1284,
                        ..OperationLive::default()
                    }],
                    ..JobContext::default()
                },
                ..CardOptions::default()
            },
        );
        // An export is over in a moment: the card stays where and what it was.
        let export = card_view(
            &done(),
            &CardOptions {
                ctx: JobContext {
                    operations: vec![OperationLive {
                        key: "Writing metadata:1".into(),
                        kind: "Writing metadata".into(),
                        job: 1,
                        ..OperationLive::default()
                    }],
                    ..JobContext::default()
                },
                ..CardOptions::default()
            },
        );
        assert!(!export.bar);
        let resting = card_view(&done(), &CardOptions::default());
        let percent = export.percent;
        assert_eq!(export, CardView { percent, ..resting });
        assert_eq!(rescan.bucket, "scanning");
        assert_eq!(rescan.chip.text, "Rescanning · 12%");
        assert_eq!(rescan.primary.label, "View progress");
        assert!(rescan.bar);

        let q = card_view(
            &queued(),
            &CardOptions {
                ctx: JobContext {
                    queue: vec![4, 5],
                    ..JobContext::default()
                },
                ..CardOptions::default()
            },
        );
        assert_eq!(
            q.chip,
            Chip {
                text: "Queued · #2".into(),
                tone: "warn".into()
            }
        );
        assert_eq!(q.primary.label, "Remove from queue");
        assert_eq!(q.primary.action, "unqueue");
        assert_eq!(q.meta, "Starts when the current scan finishes");

        let s = card_view(&stopped(), &CardOptions::default());
        assert_eq!(
            s.chip,
            Chip {
                text: "Stopped at 35% · 222 photos left".into(),
                tone: "warn".into()
            }
        );
        assert_eq!(s.primary.label, "Resume scan");
        let s2 = card_view(
            &stopped(),
            &CardOptions {
                scanning_elsewhere: true,
                ..CardOptions::default()
            },
        );
        assert_eq!(s2.primary.label, "Add to queue");
        assert_eq!(s2.primary.action, "resume");
        assert_eq!(s2.primary.hint, "Starts when the current scan finishes.");

        let r = card_view(&retry(), &CardOptions::default());
        assert_eq!(
            r.chip,
            Chip {
                text: "3 photos could not be read".into(),
                tone: "bad".into()
            }
        );
        assert_eq!(r.primary.label, "Try the failed photos again");
        assert_eq!(r.why, "");
        assert_eq!(
            card_view(
                &Job {
                    error_samples: vec!["broken.CR3: bad header".into()],
                    ..retry()
                },
                &CardOptions::default()
            )
            .why,
            "broken.CR3: bad header"
        );

        let e = card_view(
            &Job {
                status: "error".into(),
                ..done()
            },
            &CardOptions::default(),
        );
        assert_eq!(
            e.chip,
            Chip {
                text: "Folder not reachable".into(),
                tone: "bad".into()
            }
        );
        assert_eq!(e.primary.label, "Resume scan");
        assert_eq!(e.meta, "Nothing already measured is lost.");

        let n = card_view(&empty(), &CardOptions::default());
        assert_eq!(
            n.chip,
            Chip {
                text: "No photos yet".into(),
                tone: "warn".into()
            }
        );
        assert_eq!(n.badge, None);
        assert!(n.placeholder);
        assert_eq!(n.primary.label, "View progress");
        assert_eq!(n.meta, "Importing · no photos yet");
    }

    #[test]
    fn a_finished_scan_whose_identify_stopped_offers_resume_identify_never_a_rescan() {
        let read_stopped = Job {
            total: 20,
            done: 20,
            identify_resume_stage: Some("identify:ocr".into()),
            ..stopped()
        };
        let v = card_view(&read_stopped, &CardOptions::default());
        assert_eq!(v.chip.text, "Identify stopped");
        assert_eq!(v.primary.label, "Resume identify");
        assert_eq!(v.primary.action, "identify");

        assert_eq!(
            card_view(
                &Job {
                    identify_resume_stage: Some("identify:ocr".into()),
                    ..stopped()
                },
                &CardOptions::default()
            )
            .primary
            .label,
            "Resume scan"
        );
        assert_eq!(
            card_view(
                &Job {
                    identify_resume_stage: None,
                    ..read_stopped.clone()
                },
                &CardOptions::default()
            )
            .primary
            .label,
            "Resume scan"
        );
        assert_eq!(
            card_view(
                &Job {
                    identify_resume_stage: Some("identify:vision".into()),
                    ..done()
                },
                &CardOptions::default()
            )
            .primary
            .label,
            "Open review"
        );
    }

    #[test]
    fn the_strip_work_line_covers_idle_queue_scanning_elsewhere_and_error() {
        assert_eq!(
            strip_work(&StripWork::default()),
            WorkLine {
                text: "No scan running".into(),
                tone: "idle",
                watch: false
            }
        );
        assert_eq!(
            strip_work(&StripWork {
                queue_labels: vec!["Phillip Island".into(), "Wakefield".into()],
                ..StripWork::default()
            })
            .text,
            "2 albums waiting to scan · Phillip Island starts next"
        );
        let scan = ScanLine {
            label: "Sunday hillclimb".into(),
            percent: Some(52),
            stage: Some("Finding subjects".into()),
            eta: Some("about 2 min left".into()),
        };
        assert_eq!(
            strip_work(&StripWork {
                scan: Some(scan.clone()),
                ..StripWork::default()
            }),
            WorkLine {
                text: "Scanning Sunday hillclimb · 52% · Finding subjects · about 2 min left"
                    .into(),
                tone: "busy",
                watch: true
            }
        );
        assert_eq!(
            strip_work(&StripWork {
                scan: Some(scan.clone()),
                elsewhere: true,
                ..StripWork::default()
            })
            .text,
            "A scan is running on Sunday hillclimb. Other albums can be added to the queue."
        );
        let err = strip_work(&StripWork {
            error: Some(StripError {
                label: "Wakefield twilight".into(),
                kind: "folder_unreachable".into(),
            }),
            scan: Some(scan),
            ..StripWork::default()
        });
        assert_eq!(err.tone, "bad");
        assert!(err.text.contains("Is its drive connected"));
    }

    #[test]
    fn setup_and_error_banners_use_plain_language() {
        assert_eq!(
            setup_line(Some(Setup {
                needed: true,
                ready: 1,
                total: 2
            }))
            .as_deref(),
            Some("Setup needed: 1 of 2 downloads ready")
        );
        assert_eq!(
            setup_line(Some(Setup {
                needed: false,
                ready: 2,
                total: 2
            })),
            None
        );
        assert_eq!(setup_line(None), None);
        assert!(error_banner("Wakefield twilight", "folder_unreachable")
            .contains("Nothing already measured is lost"));
        assert!(error_banner("X", "disk_full").contains("Clear them in Settings → Advanced"));
        assert!(error_banner("X", "exiftool_missing").contains("focus points"));
        assert!(error_banner("X", "no_gpu").contains("processor"));
    }

    #[test]
    fn the_album_grid_fits_3_4_and_6_equal_cards_on_1366_1920_and_2560() {
        // The floor is the slider's least step, so every step draws.
        assert_eq!(GRID_MIN, 200);
        assert_eq!(grid_min(200), 200);
        assert_eq!(grid_min(240), 240);
        assert_eq!(grid_min(340), 340);
        assert_eq!(grid_min(420), 420);
        assert_eq!(
            grid_template(340),
            "repeat(auto-fill, minmax(min(100%, max(200px, 340px)), 1fr))"
        );
        assert_eq!(grid_columns(1086.0, 340, 16.0), 3);
        assert_eq!(grid_columns(1640.0, 340, 16.0), 4);
        assert_eq!(grid_columns(2280.0, 340, 16.0), 6);
        assert_eq!(grid_card_width(1086.0, 340, 16.0), 351);
        assert_eq!(grid_card_width(1640.0, 340, 16.0), 398);
        assert_eq!(grid_card_width(2280.0, 340, 16.0), 367);
    }

    #[test]
    fn a_short_group_keeps_the_full_row_card_width() {
        // Content widths are the stage's (window minus the sidebar and the
        // zone's pipes): 1440 -> 1152, 900 -> 610.
        let wide = 1152.0;
        let narrow = 610.0;
        // 1440: three tracks fit. A two-album group uses two columns at
        // the full row's card width, leaving the third track empty.
        assert_eq!(grid_columns(wide, 340, 16.0), 3);
        assert_eq!(grid_group_columns(wide, 340, 16.0, 2), 2);
        assert_eq!(grid_group_card_width(wide, 340, 16.0, 2), 373);
        assert_eq!(grid_group_columns(wide, 340, 16.0, 5), 3);
        assert_eq!(grid_group_card_width(wide, 340, 16.0, 5), 373);
        assert_eq!(grid_group_card_width(wide, 340, 16.0, 1), 373);
        // 900: one track fits, so a card is the row's width.
        assert_eq!(grid_columns(narrow, 340, 16.0), 1);
        assert_eq!(grid_group_columns(narrow, 340, 16.0, 2), 1);
        assert_eq!(grid_group_card_width(narrow, 340, 16.0, 2), 610);
        assert_eq!(grid_group_card_width(narrow, 340, 16.0, 1), 610);
        // No group ever overflows the content.
        for (content, group) in [
            (wide, 1usize),
            (wide, 2),
            (wide, 5),
            (narrow, 2),
            (narrow, 4),
        ] {
            let cols = grid_group_columns(content, 340, 16.0, group);
            let card = grid_group_card_width(content, 340, 16.0, group);
            let rebuilt = cols as i64 * card + (cols as i64 - 1) * 16;
            assert!(
                rebuilt as f64 <= content + cols as f64,
                "content {content} group {group}: {cols} x {card} rebuilds to {rebuilt}"
            );
        }
    }

    #[test]
    fn arrow_steps_cross_groups_by_column_and_stop_at_the_ends() {
        let attention: &[i64] = &[3, 4];
        let ready: &[i64] = &[1, 2];
        let groups: &[&[i64]] = &[attention, ready];
        let cols = &[2usize, 2];
        // Any arrow enters at the first card.
        assert_eq!(card_nav_target(&groups, cols, -1, None, 0, 1), Some(3));
        assert_eq!(card_nav_target(&groups, cols, 99, None, 1, 0), Some(3));
        // Down crosses into the next group at the same column.
        assert_eq!(card_nav_target(&groups, cols, 3, None, 0, 1), Some(1));
        assert_eq!(card_nav_target(&groups, cols, 4, None, 0, 1), Some(2));
        // Up crosses back at the same column, into the last row there.
        assert_eq!(card_nav_target(&groups, cols, 1, None, 0, -1), Some(3));
        assert_eq!(card_nav_target(&groups, cols, 2, None, 0, -1), Some(4));
        // Left and right walk the flattened wall and stop at the ends.
        assert_eq!(card_nav_target(&groups, cols, 4, None, 1, 0), Some(1));
        assert_eq!(card_nav_target(&groups, cols, 1, None, -1, 0), Some(4));
        assert_eq!(card_nav_target(&groups, cols, 3, None, -1, 0), Some(3));
        assert_eq!(card_nav_target(&groups, cols, 2, None, 1, 0), Some(2));
        // Down and up within a taller group move by its rows.
        let tall: &[i64] = &[10, 11, 12, 13, 14];
        let tall_groups: &[&[i64]] = &[tall, ready];
        assert_eq!(
            card_nav_target(tall_groups, &[2, 2], 11, None, 0, 1),
            Some(13)
        );
        assert_eq!(
            card_nav_target(tall_groups, &[2, 2], 13, None, 0, -1),
            Some(11)
        );
        // From the short last row, down crosses at the same column.
        assert_eq!(
            card_nav_target(tall_groups, &[2, 2], 14, None, 0, 1),
            Some(1)
        );
        // A card over the gap of a short last row goes down to its last card,
        // not past it, and a run of steps comes out in the column it began in.
        assert_eq!(
            card_nav_target(tall_groups, &[2, 2], 13, None, 0, 1),
            Some(14)
        );
        assert_eq!(
            card_nav_target(tall_groups, &[2, 2], 14, Some(1), 0, 1),
            Some(2)
        );
        assert_eq!(
            card_nav_target(tall_groups, &[2, 2], 14, Some(1), 0, -1),
            Some(13)
        );
        assert_eq!(card_place(tall_groups, &[2, 2], 13), Some((0, 1, 1)));
        assert_eq!(card_place(tall_groups, &[2, 2], 99), None);
        // An empty wall has nowhere to land.
        let empty: &[&[i64]] = &[&[], &[]];
        assert_eq!(card_nav_target(empty, &[2, 2], -1, None, 0, 1), None);
    }

    #[test]
    fn reveal_scrolls_just_enough_for_an_offscreen_card_and_never_past_the_ends() {
        // A 532 px viewport (900x620's body) over 916 px of wall, cards of
        // 390 px: the second group's card at y 494 is below the fold.
        assert_eq!(reveal_scroll(0.0, 494.0, 390.0, 532.0, 916.0), 352.0);
        // Already visible: no movement, in either direction.
        assert_eq!(reveal_scroll(352.0, 494.0, 390.0, 532.0, 916.0), 352.0);
        assert_eq!(reveal_scroll(352.0, 400.0, 390.0, 532.0, 916.0), 352.0);
        // Above the fold: back up to its top, no further.
        assert_eq!(reveal_scroll(352.0, 48.0, 390.0, 532.0, 916.0), 48.0);
        // The last card clamps at the content's end, not past it.
        assert_eq!(reveal_scroll(0.0, 526.0, 390.0, 532.0, 916.0), 384.0);
        // A card taller than the viewport aligns its top.
        assert_eq!(reveal_scroll(0.0, 300.0, 700.0, 532.0, 916.0), 300.0);
        // Degenerate geometry scrolls nowhere.
        assert_eq!(reveal_scroll(10.0, 494.0, 390.0, 0.0, 916.0), 0.0);
        assert_eq!(reveal_scroll(10.0, 494.0, 390.0, 532.0, 400.0), 0.0);
    }

    #[test]
    fn a_lone_album_is_a_full_row_card_left_anchored_in_its_row() {
        // Content widths are the stage's: 900 -> ~610, 1440 -> ~1152, and
        // a large desktop -> 2280. A lone album is one track at the card
        // width a full row would give; the leftover space stays right.
        for content in [610.0, 1152.0, 2280.0] {
            assert_eq!(grid_group_columns(content, 340, 16.0, 1), 1);
            let card = grid_group_card_width(content, 340, 16.0, 1);
            assert_eq!(
                card,
                grid_card_width(content, 340, 16.0),
                "content {content}"
            );
            assert!(card <= content as i64, "fits content {content}: {card}");
        }
    }

    #[test]
    fn the_size_slider_walks_the_five_cell_steps_and_stops_at_the_ends() {
        assert_eq!(CELL_STEPS, [200, 240, 280, 340, 420]);
        assert_eq!(DEFAULT_CELL, 280);
        assert_eq!(cell_index(340), 3);
        assert_eq!(cell_index(341), 3);
        assert_eq!(cell_index(201), 0);
        assert_eq!(cell_index(410), 4);
        assert_eq!(cell_step(340, 1), 420);
        assert_eq!(cell_step(340, -1), 280);
        assert_eq!(cell_step(420, 1), 420);
        assert_eq!(cell_step(200, -1), 200);
    }

    #[test]
    fn the_album_menu_offers_only_wired_engine_actions_by_album_state() {
        let labels = |job: &Job, ctx: &LibraryContext| {
            album_menu(job, ctx)
                .into_iter()
                .map(|item| item.label)
                .collect::<Vec<_>>()
        };
        let expected = vec![
            "Open review".to_string(),
            "Rename album…".to_string(),
            "Scan again".to_string(),
            "Forget album…".to_string(),
        ];
        assert_eq!(labels(&done(), &ctx()), expected);
        assert_eq!(labels(&indexed(), &ctx()), expected);
        assert_eq!(labels(&stopped(), &ctx()), expected);
        assert_eq!(labels(&retry(), &ctx()), expected);
        assert!(album_menu(&done(), &ctx())
            .iter()
            .all(|item| !item.disabled));
        assert!(album_menu(&done(), &ctx())
            .iter()
            .find(|item| item.id == "forget")
            .is_some_and(|item| item.danger));
        assert!(!album_menu(&done(), &ctx())
            .iter()
            .find(|item| item.id == "open")
            .is_some_and(|item| item.danger));

        for busy in [scanning(), empty(), queued()] {
            let menu = album_menu(
                &busy,
                &LibraryContext {
                    queue: vec![5],
                    ..LibraryContext::default()
                },
            );
            assert_eq!(
                menu.iter()
                    .filter(|item| item.disabled)
                    .map(|item| item.id)
                    .collect::<Vec<_>>(),
                vec!["rescan"]
            );
            // A locked album has no Review: its first entry opens progress.
            assert_eq!(menu[0].label, "View progress");
            assert!(!menu[0].disabled);
        }
        let ids = album_menu(&done(), &ctx())
            .into_iter()
            .map(|item| item.id)
            .collect::<Vec<_>>();
        let unique: std::collections::HashSet<_> = ids.iter().collect();
        assert_eq!(unique.len(), ids.len());
    }

    #[test]
    fn one_status_filter_feeds_both_the_sidebar_counts_and_the_cards_shown() {
        let jobs = [
            done(),
            indexed(),
            scanning(),
            queued(),
            stopped(),
            retry(),
            empty(),
        ];
        let counts = status_counts(&jobs, &ctx());
        assert_eq!(
            counts
                .iter()
                .map(|count| (count.value, count.count))
                .collect::<Vec<_>>(),
            vec![
                ("all", 7),
                ("ready", 2),
                ("scanning", 2),
                ("queued", 1),
                ("stopped", 1),
                ("retry", 1)
            ]
        );
        assert_eq!(counts[0].label, "All statuses");
        assert_eq!(status_rows(&jobs, "all", &ctx()), counts);
        for count in &counts {
            assert_eq!(
                count.count,
                visible_jobs(&jobs, "", count.value, &ctx()).len(),
                "{}",
                count.value
            );
        }
    }

    #[test]
    fn the_sidebar_lists_only_the_statuses_there_is_a_choice_between() {
        let rows = |jobs: &[Job], active: &str| -> Vec<(&'static str, usize)> {
            status_rows(jobs, active, &ctx())
                .iter()
                .map(|row| (row.value, row.count))
                .collect()
        };
        assert_eq!(
            rows(&[done(), done()], "all"),
            vec![],
            "all of them are ready"
        );
        assert_eq!(
            rows(&[done(), queued()], "all"),
            vec![("all", 2), ("ready", 1), ("queued", 1)],
            "no row for a status without albums"
        );
        assert_eq!(
            rows(&[done(), done()], "queued"),
            vec![("all", 2), ("ready", 2), ("queued", 0)],
            "the one in use stays, so it can be left"
        );
    }
}
