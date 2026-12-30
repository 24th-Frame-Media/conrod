// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/cells.rs, grid.rs and
// crates/greycard-slint/ui/panel/grid.slint @0f3e037
//! The Conrod Slint spike: frameless chrome, a Cells-virtualized grid of
//! thumbnails, a loupe with detection overlays, colour management, and
//! the metrics the Phase 0 gate reads.
//!
//! Throwaway: it proves the parts the port has to get right, on the real
//! engine where there is an album and on a folder otherwise.

slint::include_modules!();

mod cells;
mod color;
mod frames;
mod grid;
mod loupe;
mod thumbs;

use std::cell::RefCell;
use std::collections::HashSet;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use slint::{ComponentHandle, Image, Model, SharedPixelBuffer};

use thumbs::Decoded;

thread_local! {
    /// The controller, put there before the window runs: Slint's callbacks
    /// and the decoders' event-loop closures all find the one state here.
    static CTL: RefCell<Option<Rc<RefCell<Ctl>>>> = const { RefCell::new(None) };
}

/// Frames drawn: every winit redraw the backend asked for.
static RENDERED: AtomicUsize = AtomicUsize::new(0);

/// Frames a `--fling` scrolls over.
const FLING_SECS: f64 = 5.0;
/// How long after a fling the cells are checked for a picture.
const FLING_SETTLE: Duration = Duration::from_millis(300);
/// The LRU's budget: 256 MB of decoded RGB.
const LRU_BYTES: usize = 256 * 1024 * 1024;

fn main() -> std::process::ExitCode {
    match run() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("conrod-ui-spike: {message}");
            std::process::ExitCode::FAILURE
        }
    }
}

/// What the command line asks for.
#[derive(Debug, Default)]
struct Cli {
    job: Option<i64>,
    dir: Option<PathBuf>,
    fling: bool,
    /// Write a PNG of the window once the pictures have landed, then exit.
    snapshot: Option<PathBuf>,
    /// Open the loupe on the first frame, for a snapshot of it.
    loupe: bool,
    /// Open the loupe at one pixel to one, with `--loupe`.
    one_to_one: bool,
}

impl Cli {
    fn parse() -> Result<Self, String> {
        let mut cli = Self::default();
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            match arg.as_str() {
                "--job" => {
                    let value = args.next().ok_or("--job needs an album id")?;
                    cli.job = Some(value.parse().map_err(|e| format!("--job {value}: {e}"))?);
                }
                "--dir" => {
                    let value = args.next().ok_or("--dir needs a folder")?;
                    cli.dir = Some(PathBuf::from(value));
                }
                "--fling" => cli.fling = true,
                "--snapshot" => {
                    let value = args.next().ok_or("--snapshot needs a path")?;
                    cli.snapshot = Some(PathBuf::from(value));
                }
                "--loupe" => cli.loupe = true,
                "--one-to-one" => cli.one_to_one = true,
                "--help" | "-h" => {
                    println!("{}", usage());
                    std::process::exit(0);
                }
                other => return Err(format!("unknown argument {other}\n{}", usage())),
            }
        }
        if cli.job.is_none() && cli.dir.is_none() {
            return Err(usage().into());
        }
        Ok(cli)
    }
}

fn usage() -> &'static str {
    "usage: conrod-ui-spike (--job <id> | --dir <folder>) [--fling]

  --job <id>       open the album and measure its review payload
  --dir <folder>   list the folder's *.jpg/*.JPG as frames
  --fling          scroll the grid end to end over 5 s, print frames/s, exit
  --snapshot FILE  write a PNG of the window once its pictures have landed
  --loupe          open the loupe on the first frame (with --snapshot)
  --one-to-one     open that loupe at one pixel to one"
}

fn run() -> Result<(), String> {
    let cli = Cli::parse()?;

    // The frames first: the list is what the window is for, and a bad
    // album or folder says so before a window opens.
    let started = Instant::now();
    let (frames, source, review) = match (&cli.job, &cli.dir) {
        (Some(job), _) => {
            let desktop = conrod_engine::desktop::Desktop::open(conrod_core::settings::data_root())
                .map_err(|e| format!("opening the engine: {e:#}"))?;
            let asked = Instant::now();
            let payload = desktop
                .dispatch("review", serde_json::json!({ "jobId": job }))
                .map_err(|e| format!("dispatching review: {e:#}"))?;
            let took = asked.elapsed();
            let frames = frames::from_review(&payload);
            println!(
                "review: {} frames in {:.1} ms (job {job})",
                frames.len(),
                took.as_secs_f64() * 1000.0
            );
            if frames.is_empty() {
                return Err(format!("album {job} has no frames to review"));
            }
            (frames, format!("job {job}"), Some(took))
        }
        (None, Some(dir)) => {
            let frames =
                frames::from_folder(dir).map_err(|e| format!("listing {}: {e}", dir.display()))?;
            if frames.is_empty() {
                return Err(format!("{} has no .jpg/.JPG files", dir.display()));
            }
            (frames, format!("{}", dir.display()), None)
        }
        (None, None) => unreachable!("the parser requires one"),
    };
    println!(
        "{} frames from {source} (startup {:.1} ms)",
        frames.len(),
        started.elapsed().as_secs_f64() * 1000.0
    );

    let app = Spike::new().map_err(|e| format!("building the window: {e}"))?;
    let weak = app.as_weak();

    let thumb_threads = std::env::var("CONROD_THUMB_THREADS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or_else(|| {
            (std::thread::available_parallelism().map_or(8, |n| n.get()) / 2).clamp(2, 8)
        });
    let stats = Arc::new(thumbs::Stats::default());
    let pool = thumbs::ThumbPool::new(thumb_threads, weak.clone(), stats.clone());

    let count = frames.len();
    let status = format!(
        "{count} frames · {source} · {} thumb threads",
        thumb_threads
    );
    app.set_status(status.into());

    let ctl = Ctl {
        app: weak.clone(),
        frames,
        pool,
        stats,
        lru: thumbs::Lru::new(LRU_BYTES),
        pending: HashSet::new(),
        failed: HashSet::new(),
        pictured: HashSet::new(),
        layout: Rc::new(grid::Layout::square(grid::CELL, 1, 0)),
        layout_key: (0, 0, 0),
        cell: grid::CELL,
        columns: 1,
        scroll: 0.0,
        view_w: 1440.0,
        view_h: 1440.0,
        selected: 0,
        loupe: loupe::Loupe::default(),
        loupe_row: None,
        loupe_boxes: Vec::new(),
        loupe_af: [0.0; 4],
        loupe_one_to_one: cli.one_to_one,
        preview_gen: 0,
        review,
        thumb_threads,
        fling: None,
        source,
        monitor: color::MonitorProfile::default(),
    };

    // The rows go in before any callback can ask for one.
    {
        let titles: Vec<Thumb> = ctl
            .frames
            .iter()
            .map(|frame| Thumb {
                name: frame.name.as_str().into(),
                ..Default::default()
            })
            .collect();
        cells::set_rows(&app, titles);
    }
    app.set_grid_count(count as i32);
    app.set_grid_cell(ctl.cell);

    install_callbacks(&app, &weak);
    install_chrome(&app);

    CTL.with(|cell| *cell.borrow_mut() = Some(Rc::new(RefCell::new(ctl))));

    // The fling's clock: 16 ms a tick for 5 s, then 300 ms to settle.
    let fling = cli.fling;
    if fling {
        with_ctl(|ctl| {
            ctl.fling = Some(Fling {
                started: Instant::now(),
                end: None,
            })
        });
    }
    let timer = slint::Timer::default();
    {
        let weak = weak.clone();
        timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(16),
            move || {
                act(&weak, |app, ctl| ctl.fling_tick(app));
            },
        );
    }

    {
        use slint::winit_030::WinitWindowAccessor;
        let dropped = weak.clone();
        app.window().on_winit_window_event(move |_window, event| {
            use slint::winit_030::winit::event::WindowEvent;
            if matches!(event, WindowEvent::RedrawRequested) {
                RENDERED.fetch_add(1, Ordering::Relaxed);
            }
            if let WindowEvent::DroppedFile(path) = event {
                println!("dropped: {}", path.display());
                let path = path.clone();
                act(&dropped, |app, ctl| ctl.drop_path(app, path));
            }
            slint::winit_030::EventResult::Propagate
        });
    }

    app.show().map_err(|e| format!("showing the window: {e}"))?;

    // The monitor's profile, for the metrics line; the window has a
    // native handle only now.
    with_ctl(|ctl| {
        let profile = color::monitor_profile(native_handle(&app));
        println!("monitor: {}", profile.describe());
        ctl.monitor = profile;
    });

    if cli.loupe {
        with_ctl(|ctl| {
            ctl.selected = 0;
            app.set_selected(0);
            ctl.loupe_one_to_one = cli.one_to_one;
            ctl.open_loupe(&app, 0);
            if cli.one_to_one {
                ctl.set_one_to_one(&app);
            }
        });
    }

    let snapshot_timer = slint::Timer::default();
    if let Some(path) = cli.snapshot.clone() {
        let weak = weak.clone();
        let mut waited = 0u64;
        snapshot_timer.start(
            slint::TimerMode::Repeated,
            Duration::from_millis(100),
            move || {
                let Some(app) = weak.upgrade() else {
                    let _ = slint::quit_event_loop();
                    return;
                };
                waited += 100;
                let ready = with_ctl(|ctl| {
                    // The grid's window is pictured, and a loupe that was
                    // asked for shows a frame rather than an empty view.
                    let loupe_ready = ctl.loupe_row.is_none() || ctl.loupe.scale > 0.0;
                    ctl.pending.is_empty() && loupe_ready && ctl.blank_cells(&app) == 0
                })
                .unwrap_or(false);
                if !ready && waited < 5000 {
                    return;
                }
                match app.window().take_snapshot() {
                    Ok(buffer) => {
                        let written = image::save_buffer(
                            &path,
                            buffer.as_bytes(),
                            buffer.width(),
                            buffer.height(),
                            image::ColorType::Rgba8,
                        );
                        match written {
                            Ok(()) => println!("snapshot: {}", path.display()),
                            Err(error) => {
                                eprintln!("conrod-ui-spike: writing {}: {error}", path.display())
                            }
                        }
                    }
                    Err(error) => {
                        eprintln!("conrod-ui-spike: taking the snapshot: {error}")
                    }
                }
                let _ = slint::quit_event_loop();
            },
        );
    }

    slint::run_event_loop().map_err(|e| format!("the event loop: {e}"))?;
    drop(timer);
    drop(snapshot_timer);

    print_metrics();
    Ok(())
}

/// Run `f` with the window and the controller, if both are there.
fn act(weak: &slint::Weak<Spike>, f: impl FnOnce(&Spike, &mut Ctl)) {
    let Some(app) = weak.upgrade() else {
        return;
    };
    with_ctl(|ctl| f(&app, ctl));
}

/// A thumbnail landed on the event loop: keep it, and put it on its row
/// when the grid still has a cell for that row.
pub(crate) fn thumb_landed(app: &Spike, row: usize, decoded: Arc<Decoded>) {
    with_ctl(|ctl| ctl.thumb_landed(app, row, decoded));
}

pub(crate) fn thumb_failed(app: &Spike, row: usize) {
    with_ctl(|ctl| ctl.thumb_failed(app, row));
}

/// A loupe's full picture landed; stale generations are dropped here.
pub(crate) fn preview_landed(app: &Spike, row: usize, decoded: Arc<Decoded>, generation: u64) {
    with_ctl(|ctl| ctl.preview_landed(app, row, decoded, generation));
}

pub(crate) fn preview_failed(app: &Spike, row: usize, generation: u64) {
    with_ctl(|ctl| ctl.preview_failed(app, row, generation));
}

fn with_ctl<T>(f: impl FnOnce(&mut Ctl) -> T) -> Option<T> {
    CTL.with(|cell| {
        let ctl = cell.borrow().clone()?;
        let mut ctl = ctl.try_borrow_mut().ok()?;
        Some(f(&mut ctl))
    })
}

fn image_of(decoded: &Decoded) -> Image {
    let mut buffer = SharedPixelBuffer::<slint::Rgb8Pixel>::new(decoded.w.max(1), decoded.h.max(1));
    let bytes = buffer.make_mut_bytes();
    let len = bytes.len().min(decoded.rgb.len());
    bytes[..len].copy_from_slice(&decoded.rgb[..len]);
    Image::from_rgb8(buffer)
}

/// The window's native handle, for the Windows monitor profile.
#[cfg(windows)]
fn native_handle(app: &Spike) -> Option<isize> {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use slint::winit_030::WinitWindowAccessor;
    app.window()
        .with_winit_window(|window| match window.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get()),
            _ => None,
        })
        .flatten()
}

#[cfg(not(windows))]
fn native_handle(_app: &Spike) -> Option<isize> {
    None
}

/// The state the callbacks share.
struct Ctl {
    app: slint::Weak<Spike>,
    frames: Vec<frames::Frame>,
    pool: thumbs::ThumbPool,
    stats: Arc<thumbs::Stats>,
    lru: thumbs::Lru,
    /// Rows asked for and not yet landed.
    pending: HashSet<usize>,
    /// Rows whose decode failed; not asked for again while on screen.
    failed: HashSet<usize>,
    /// Rows whose `Thumb.image` holds a picture.
    pictured: HashSet<usize>,
    layout: Rc<grid::Layout>,
    layout_key: (u32, i32, i32),
    cell: f32,
    columns: i32,
    scroll: f32,
    view_w: f32,
    view_h: f32,
    selected: i32,
    loupe: loupe::Loupe,
    loupe_row: Option<usize>,
    loupe_boxes: Vec<[f32; 4]>,
    loupe_af: [f32; 4],
    /// The zoom asked for before the picture landed (1:1), kept until it does.
    loupe_one_to_one: bool,
    preview_gen: u64,
    review: Option<Duration>,
    thumb_threads: usize,
    fling: Option<Fling>,
    source: String,
    monitor: color::MonitorProfile,
}

/// The `--fling` run: the scroll's clock and the numbers read at its end.
struct Fling {
    started: Instant,
    /// When the scroll reached the end, and the frames drawn by then.
    end: Option<(Instant, usize)>,
}

impl Ctl {
    /// The grid's layout for a cell size, columns and count, made when
    /// those change and kept: the grid asks for a place per cell per
    /// frame, and the layout must not be walked each time.
    fn layout_for(&mut self, cell: f32, columns: i32, count: i32) -> Rc<grid::Layout> {
        let key = (cell.to_bits(), columns, count);
        if key != self.layout_key {
            self.layout = Rc::new(grid::Layout::square(cell, columns, count));
            self.layout_key = key;
        }
        self.layout.clone()
    }

    fn count(&self) -> i32 {
        self.frames.len() as i32
    }

    fn max_scroll(&self) -> f32 {
        self.layout.max_scroll(self.view_h, 0.0)
    }

    // ---- the grid -------------------------------------------------------

    fn grid_view(&mut self, app: &Spike, width: f32, height: f32) {
        self.view_w = width.max(1.0);
        self.view_h = height.max(1.0);
        self.columns = grid::columns(self.view_w, self.cell);
        self.relayout(app);
    }

    fn relayout(&mut self, app: &Spike) {
        let layout = self.layout_for(self.cell, self.columns, self.count());
        self.layout = layout;
        let max = self.max_scroll();
        if self.scroll > max {
            self.scroll = max;
        }
        app.set_grid_cols(self.columns);
        app.set_grid_left(grid::slack(self.view_w, self.cell, self.columns));
        app.set_grid_count(self.count());
        app.set_grid_scroll(self.scroll);
        self.show_window(app);
    }

    fn set_scroll(&mut self, app: &Spike, at: f32) {
        let max = self.max_scroll();
        self.scroll = at.clamp(0.0, max);
        app.set_grid_scroll(self.scroll);
        self.show_window(app);
    }

    fn show_window(&mut self, app: &Spike) {
        let (first, wanted) = self.layout.window(self.scroll, self.view_h, 0.0);
        cells::show(app, first, wanted);
        self.settle(app);
    }

    /// Put pictures on the rows the view has cells for, take them off the
    /// rows it no longer has, and ask the pool for the ones missing. This
    /// is greycard's `settle_pictures`: only the window's rows carry an
    /// `Image`, so a folder of thousands costs its window, not its size.
    fn settle(&mut self, app: &Spike) {
        let (first, count) = cells::window(app);
        let in_window = |row: usize| (first..first + count).contains(&row);
        let gone: Vec<usize> = self
            .pictured
            .iter()
            .copied()
            .filter(|&row| !in_window(row))
            .collect();
        for row in gone {
            self.clear_image(app, row);
        }
        for row in first..first + count {
            if self.pictured.contains(&row) || self.pending.contains(&row) {
                continue;
            }
            if self.failed.contains(&row) {
                continue;
            }
            if let Some(decoded) = self.lru.get(row) {
                self.set_image(app, row, &decoded);
            } else {
                self.request(row);
            }
        }
    }

    fn request(&mut self, row: usize) {
        let Some(frame) = self.frames.get(row) else {
            return;
        };
        let path = frame.thumb.clone().unwrap_or_else(|| frame.path.clone());
        self.pending.insert(row);
        self.pool.request(row, path, self.cell as u32);
    }

    fn set_image(&mut self, app: &Spike, row: usize, decoded: &Decoded) {
        let model = app.get_thumbs();
        if let Some(mut thumb) = model.row_data(row) {
            thumb.image = image_of(decoded);
            model.set_row_data(row, thumb);
            self.pictured.insert(row);
        }
    }

    fn clear_image(&mut self, app: &Spike, row: usize) {
        if !self.pictured.remove(&row) {
            return;
        }
        let model = app.get_thumbs();
        if let Some(mut thumb) = model.row_data(row) {
            if thumb.image.size().width > 0 {
                thumb.image = Image::default();
                model.set_row_data(row, thumb);
            }
        }
    }

    fn thumb_landed(&mut self, app: &Spike, row: usize, decoded: Arc<Decoded>) {
        self.pending.remove(&row);
        self.failed.remove(&row);
        self.lru.put(row, decoded.clone());
        if cells::has_cell(app, row) && !self.pictured.contains(&row) {
            self.set_image(app, row, &decoded);
        }
    }

    fn thumb_failed(&mut self, _app: &Spike, row: usize) {
        self.pending.remove(&row);
        self.failed.insert(row);
    }

    fn frame_picked(&mut self, app: &Spike, row: i32, double: bool) {
        if row < 0 {
            return;
        }
        self.selected = row;
        app.set_selected(row);
        self.reveal(app);
        if double {
            self.open_loupe(app, row as usize);
        }
    }

    fn step(&mut self, app: &Spike, dx: i32, dy: i32) {
        let to = grid::step(self.selected, dx, dy, self.columns, self.count());
        if to >= 0 {
            self.selected = to;
            app.set_selected(to);
            self.reveal(app);
        }
    }

    fn home_end(&mut self, app: &Spike, end: bool) {
        let to = grid::end(end, self.count());
        if to >= 0 {
            self.selected = to;
            app.set_selected(to);
            self.reveal(app);
        }
    }

    fn reveal(&mut self, app: &Spike) {
        let at = self
            .layout
            .reveal(self.scroll, self.view_h, self.selected, 0.0);
        self.set_scroll(app, at);
    }

    fn wheel(&mut self, app: &Spike, delta: f32) {
        // A wheel up (positive in Slint) scrolls the list up.
        self.set_scroll(app, self.scroll - delta);
    }

    // ---- the loupe ------------------------------------------------------

    fn open_loupe(&mut self, app: &Spike, row: usize) {
        let Some((boxes, af, preview, width, height)) = self.frames.get(row).map(|frame| {
            (
                frames::boxes_of(frame),
                frames::af_of(frame),
                frame.preview.clone(),
                frame.width,
                frame.height,
            )
        }) else {
            return;
        };
        self.selected = row as i32;
        app.set_selected(row as i32);
        self.loupe_row = Some(row);
        self.loupe_boxes = boxes;
        self.loupe_af = af;
        // The engine knows the frame's size before its picture is decoded:
        // Fit and the boxes are ready the moment the loupe opens.
        if width > 0 && height > 0 {
            self.loupe.open(f64::from(width), f64::from(height));
        }
        self.preview_gen += 1;
        let generation = self.preview_gen;
        app.set_loupe_open(true);
        app.set_loupe_image(Image::default());
        self.apply_loupe(app);
        thumbs::open_preview(
            self.app.clone(),
            row,
            preview,
            self.stats.clone(),
            generation,
        );
    }

    fn close_loupe(&mut self, app: &Spike) {
        app.set_loupe_open(false);
        self.loupe_one_to_one = false;
        // A decode still running is stale now.
        self.preview_gen += 1;
        self.loupe_row = None;
        self.loupe.close();
    }

    fn preview_landed(&mut self, app: &Spike, row: usize, decoded: Arc<Decoded>, generation: u64) {
        if generation != self.preview_gen || self.loupe_row != Some(row) {
            return;
        }
        app.set_loupe_image(image_of(&decoded));
        self.loupe.open(f64::from(decoded.w), f64::from(decoded.h));
        // A 1:1 asked for while the picture was decoding lands here.
        if self.loupe_one_to_one {
            self.loupe.one_to_one();
        }
        self.apply_loupe(app);
    }

    fn preview_failed(&mut self, app: &Spike, row: usize, generation: u64) {
        if generation != self.preview_gen || self.loupe_row != Some(row) {
            return;
        }
        let name = self
            .frames
            .get(row)
            .map(|f| f.name.clone())
            .unwrap_or_default();
        app.set_status(format!("{name}: could not be decoded").into());
    }

    fn loupe_view(&mut self, app: &Spike, width: f32, height: f32) {
        self.loupe.set_view(f64::from(width), f64::from(height));
        self.apply_loupe(app);
    }

    fn zoom_at(&mut self, app: &Spike, x: f32, y: f32, delta: f32) {
        self.loupe
            .zoom_at(f64::from(x), f64::from(y), f64::from(delta));
        self.apply_loupe(app);
    }

    fn pan_start(&mut self, app: &Spike, x: f32, y: f32) {
        self.loupe.pan_start(f64::from(x), f64::from(y));
        self.apply_loupe(app);
    }

    fn pan_to(&mut self, app: &Spike, x: f32, y: f32) {
        self.loupe.pan_to(f64::from(x), f64::from(y));
        self.apply_loupe(app);
    }

    fn pan_end(&mut self) {
        self.loupe.pan_end();
    }

    fn set_fit(&mut self, app: &Spike) {
        self.loupe.fit();
        self.apply_loupe(app);
    }

    fn set_one_to_one(&mut self, app: &Spike) {
        self.loupe_one_to_one = true;
        self.loupe.one_to_one();
        self.apply_loupe(app);
    }

    /// Write the picture's place, the boxes and the zoom into the window.
    /// Every box is the frame's fraction at the current transform, so the
    /// overlays follow zoom and pan without the window knowing the math.
    fn apply_loupe(&mut self, app: &Spike) {
        let rect = self.loupe.rect();
        app.set_loupe_x(rect.x as f32);
        app.set_loupe_y(rect.y as f32);
        app.set_loupe_w(rect.w as f32);
        app.set_loupe_h(rect.h as f32);
        let boxes = self.loupe_boxes.clone();
        let first = boxes.first().map(|b| self.loupe.box_rect(*b));
        let second = boxes.get(1).map(|b| self.loupe.box_rect(*b));
        match first {
            Some(r) => {
                app.set_box_a_visible(r.w > 0.0 && r.h > 0.0);
                app.set_box_a_x(r.x as f32);
                app.set_box_a_y(r.y as f32);
                app.set_box_a_w(r.w as f32);
                app.set_box_a_h(r.h as f32);
            }
            None => app.set_box_a_visible(false),
        }
        match second {
            Some(r) => {
                app.set_box_b_visible(r.w > 0.0 && r.h > 0.0);
                app.set_box_b_x(r.x as f32);
                app.set_box_b_y(r.y as f32);
                app.set_box_b_w(r.w as f32);
                app.set_box_b_h(r.h as f32);
            }
            None => app.set_box_b_visible(false),
        }
        let af = self.loupe.box_rect(self.loupe_af);
        app.set_af_path(loupe::dashed_rect(af, 6.0, 4.0).into());
        app.set_zoom_label(self.loupe.label().into());
    }

    // ---- the drop and the fling ----------------------------------------

    /// A path dropped on the window: a folder's JPEGs replace the list, as
    /// the port's Import sheet will take them.
    fn drop_path(&mut self, app: &Spike, path: PathBuf) {
        if !path.is_dir() {
            app.set_status(format!("dropped file: {}", path.display()).into());
            return;
        }
        match frames::from_folder(&path) {
            Ok(list) if !list.is_empty() => {
                let count = list.len();
                self.frames = list;
                self.lru = thumbs::Lru::new(LRU_BYTES);
                self.pending.clear();
                self.failed.clear();
                self.pictured.clear();
                self.selected = 0;
                self.scroll = 0.0;
                self.source = path.display().to_string();
                let titles: Vec<Thumb> = self
                    .frames
                    .iter()
                    .map(|frame| Thumb {
                        name: frame.name.as_str().into(),
                        ..Default::default()
                    })
                    .collect();
                cells::set_rows(app, titles);
                app.set_selected(0);
                app.set_grid_count(count as i32);
                self.layout_key = (0, 0, 0);
                self.columns = grid::columns(self.view_w, self.cell);
                self.relayout(app);
                app.set_status(format!("dropped {} frames from {}", count, path.display()).into());
            }
            Ok(_) => {
                app.set_status(format!("dropped {}: no .jpg/.JPG files", path.display()).into())
            }
            Err(error) => app.set_status(format!("dropped {}: {error}", path.display()).into()),
        }
    }

    fn fling_tick(&mut self, app: &Spike) {
        let Some(mut fling) = self.fling.take() else {
            return;
        };
        match fling.end {
            None => {
                // The window's first layout can land after the fling's first
                // tick; without this the stale empty layout reads as "fits".
                if self.layout_key != (self.cell.to_bits(), self.columns, self.count()) {
                    self.columns = grid::columns(self.view_w, self.cell);
                    self.relayout(app);
                }
                if self.max_scroll() <= 0.0 {
                    println!(
                        "fling: nothing to scroll ({} frames fit the window)",
                        self.frames.len()
                    );
                    self.fling = None;
                    let _ = slint::quit_event_loop();
                    return;
                }
                let elapsed = fling.started.elapsed().as_secs_f64();
                if elapsed < FLING_SECS {
                    let at = self.max_scroll() * (elapsed / FLING_SECS) as f32;
                    self.set_scroll(app, at);
                } else {
                    self.set_scroll(app, self.max_scroll());
                    fling.end = Some((Instant::now(), RENDERED.load(Ordering::Relaxed)));
                }
            }
            Some((ended, frames)) => {
                if ended.elapsed() >= FLING_SETTLE {
                    let blank = self.blank_cells(app);
                    let fps = frames as f64 / FLING_SECS;
                    println!(
                        "fling: {:.2} s, {frames} rendered frames, {fps:.1} frames/s, \
                         blank cells after {} ms: {blank}",
                        FLING_SECS,
                        FLING_SETTLE.as_millis()
                    );
                    self.fling = Some(fling);
                    let _ = slint::quit_event_loop();
                    return;
                }
            }
        }
        self.fling = Some(fling);
    }

    /// The window's rows without a picture: what a fling must leave none
    /// of once it stops.
    fn blank_cells(&self, app: &Spike) -> usize {
        let (first, count) = cells::window(app);
        (first..first + count)
            .filter(|row| !self.pictured.contains(row))
            .count()
    }

    fn print_metrics(&self) {
        println!("--- metrics ---");
        if let Some(took) = self.review {
            println!(
                "review: {:.1} ms ({} frames)",
                took.as_secs_f64() * 1000.0,
                self.frames.len()
            );
        }
        match (
            self.stats.p50(&self.stats.decode_us),
            self.stats.p95(&self.stats.decode_us),
        ) {
            (Some(p50), Some(p95)) => println!(
                "thumb decode: p50 {p50:.2} ms, p95 {p95:.2} ms (n={})",
                self.stats.thumbs.load(Ordering::Relaxed)
            ),
            _ => println!("thumb decode: no samples"),
        }
        match self.stats.p50(&self.stats.lcms_us) {
            Some(p50) => println!(
                "lcms: p50 {p50:.2} ms (n={})",
                self.stats.thumbs.load(Ordering::Relaxed)
                    + self.stats.previews.load(Ordering::Relaxed)
            ),
            None => println!("lcms: no samples"),
        }
        println!(
            "grid: {} frames, {} px cells, {} columns, scroll {:.0} of {:.0}",
            self.frames.len(),
            self.cell as u32,
            self.columns,
            self.scroll,
            self.max_scroll()
        );
        println!(
            "lru: {:.1} MB of {} MB",
            self.lru.bytes() as f64 / (1024.0 * 1024.0),
            LRU_BYTES / (1024 * 1024)
        );
        match peak_rss_mb() {
            Some(mb) => println!("peak RSS: {mb:.1} MB"),
            None => println!("peak RSS: not readable on this platform"),
        }
        println!("monitor: {}", self.monitor.describe());
        println!("thumb threads: {}", self.thumb_threads);
        let errors = self.stats.errors.lock().unwrap();
        if !errors.is_empty() {
            println!("decode errors ({} shown):", errors.len());
            for error in errors.iter() {
                println!("  {error}");
            }
        }
        println!("source: {}", self.source);
    }
}

/// Peak resident memory: `VmHWM` on Linux, `PeakWorkingSetSize` on
/// Windows.
#[cfg(target_os = "linux")]
fn peak_rss_mb() -> Option<f64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|line| line.starts_with("VmHWM:"))?;
    let kb: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb / 1024.0)
}

#[cfg(windows)]
fn peak_rss_mb() -> Option<f64> {
    use windows::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
    use windows::Win32::System::Threading::GetCurrentProcess;
    let mut counters = PROCESS_MEMORY_COUNTERS {
        cb: std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32,
        ..Default::default()
    };
    // SAFETY: the counters struct and its size are what the call takes.
    unsafe {
        GetProcessMemoryInfo(GetCurrentProcess(), &mut counters, counters.cb).ok()?;
    }
    Some(counters.PeakWorkingSetSize as f64 / (1024.0 * 1024.0))
}

#[cfg(not(any(target_os = "linux", windows)))]
fn peak_rss_mb() -> Option<f64> {
    None
}

fn print_metrics() {
    with_ctl(|ctl| ctl.print_metrics());
}

/// Every callback the window has, set once.
fn install_callbacks(app: &Spike, weak: &slint::Weak<Spike>) {
    {
        let weak = weak.clone();
        app.on_grid_view(move |width, height| {
            act(&weak, |app, ctl| ctl.grid_view(app, width, height));
        });
    }
    {
        app.on_grid_place(move |i, cell, columns, count| {
            with_ctl(|ctl| {
                ctl.layout_for(cell, columns, count)
                    .place(i)
                    .map(|place| GridPlace {
                        col: place.col,
                        y: place.y,
                    })
                    .unwrap_or_default()
            })
            .unwrap_or_default()
        });
    }
    {
        let weak = weak.clone();
        app.on_frame_picked(move |row, double| {
            act(&weak, |app, ctl| ctl.frame_picked(app, row, double));
        });
    }
    {
        let weak = weak.clone();
        app.on_wheel(move |delta| {
            act(&weak, |app, ctl| ctl.wheel(app, delta));
        });
    }
    {
        let weak = weak.clone();
        app.on_key_step(move |dx, dy| {
            act(&weak, |app, ctl| ctl.step(app, dx, dy));
        });
    }
    {
        let weak = weak.clone();
        app.on_key_home(move |end| {
            act(&weak, |app, ctl| ctl.home_end(app, end));
        });
    }
    {
        let weak = weak.clone();
        app.on_open_loupe(move || {
            act(&weak, |app, ctl| {
                let row = ctl.selected.max(0) as usize;
                if row < ctl.frames.len() {
                    ctl.open_loupe(app, row);
                }
            });
        });
    }
    {
        let weak = weak.clone();
        app.on_close_loupe(move || {
            act(&weak, |app, ctl| ctl.close_loupe(app));
        });
    }
    {
        let weak = weak.clone();
        app.on_loupe_view(move |width, height| {
            act(&weak, |app, ctl| ctl.loupe_view(app, width, height));
        });
    }
    {
        let weak = weak.clone();
        app.on_zoom_at(move |x, y, delta| {
            act(&weak, |app, ctl| ctl.zoom_at(app, x, y, delta));
        });
    }
    {
        let weak = weak.clone();
        app.on_pan_start(move |x, y| {
            act(&weak, |app, ctl| ctl.pan_start(app, x, y));
        });
    }
    {
        let weak = weak.clone();
        app.on_pan_to(move |x, y| {
            act(&weak, |app, ctl| ctl.pan_to(app, x, y));
        });
    }
    {
        let weak = weak.clone();
        app.on_pan_end(move || {
            act(&weak, |_app, ctl| ctl.pan_end());
        });
    }
    {
        let weak = weak.clone();
        app.on_set_fit(move || {
            act(&weak, |app, ctl| ctl.set_fit(app));
        });
    }
    {
        let weak = weak.clone();
        app.on_set_one_to_one(move || {
            act(&weak, |app, ctl| ctl.set_one_to_one(app));
        });
    }
}

/// Chrome: the title strip's drag, the edge resize and the maximize
/// toggle, through winit's own window where Slint's backend exposes it.
fn install_chrome(app: &Spike) {
    use slint::winit_030::WinitWindowAccessor;
    let weak = app.as_weak();
    {
        let weak = weak.clone();
        app.on_window_drag(move || {
            act(&weak, |app, _| {
                app.window().with_winit_window(|window| {
                    let _ = window.drag_window();
                });
            });
        });
    }
    {
        let weak = weak.clone();
        app.on_maximize_toggle(move || {
            act(&weak, |app, _| {
                let window = app.window();
                window.set_maximized(!window.is_maximized());
            });
        });
    }
    {
        let weak = weak.clone();
        app.on_resize_window(move |direction| {
            act(&weak, |app, _| {
                use slint::winit_030::winit::window::ResizeDirection;
                let edge = match direction {
                    0 => ResizeDirection::North,
                    1 => ResizeDirection::NorthEast,
                    2 => ResizeDirection::East,
                    3 => ResizeDirection::SouthEast,
                    4 => ResizeDirection::South,
                    5 => ResizeDirection::SouthWest,
                    6 => ResizeDirection::West,
                    _ => ResizeDirection::NorthWest,
                };
                app.window().with_winit_window(|window| {
                    let _ = window.drag_resize_window(edge);
                });
            });
        });
    }
}
