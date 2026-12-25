//! The loupe's pictures of `view-{id}.jpg`: one made to fit the stage, and the
//! photo at its own size for a zoom.
//!
//! The fit picture is about as many pixels as the stage has
//! ([`PreviewService::set_fit_px`]). It is scaled while it is decoded, a few
//! dozen of them stay in hand, and it is the sharper of the two at fit: a whole
//! photo squeezed four times over by the graphics card sparkles. So stepping
//! from frame to frame needs fit pictures only, and [`PreviewService::prefetch`]
//! has the next few ready before the person gets there.
//!
//! The full picture is the file as it is, 130 MB of a 32 megapixel photo. It is
//! made for the open frame alone once the person has rested on it
//! ([`PreviewSettings::rest`]), or at once when a zoom asks for it
//! ([`PreviewService::ask`]).
//!
//! Where a Slint event loop is running the callbacks run on it, where a
//! `slint::Image` may be made. A second `open` supersedes the first: what is
//! still being made for the older frame is kept for a step back, not drawn.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use crate::color::ColorState;

use super::{prepare, prepare_fit, read, Key, Lru, Pending, Picture, BUDGET, MAX_TEXTURE};

/// The fit picture's long edge until a stage says what it needs.
pub const FIT_PX: u32 = 2560;

/// A callback the caller gives [`PreviewService::open`]. Boxed and only
/// ever called behind the callback map's lock, so it needs no `Sync`.
type Callback = Box<dyn Fn(slint::Image) + Send>;

/// The failure callback of one open preview: called (once, on the event
/// loop like the picture callbacks) when neither picture could be
/// decoded, so the caller can forget it ever asked — a failed open must
/// not leave the frame marked as opening forever.
type FailedCallback = Box<dyn Fn() + Send>;

/// The callbacks of one open preview.
struct Callbacks {
    fit: Callback,
    full: Callback,
    failed: FailedCallback,
}

/// What a preview is decoded at, and how much of it is kept.
#[derive(Debug, Clone, Copy)]
pub struct PreviewSettings {
    /// The fit picture's long edge, to begin with.
    pub fit_px: u32,
    /// The device's largest texture; a bigger picture is reduced.
    pub max_texture: u32,
    /// Decoder threads.
    pub threads: usize,
    /// Bytes of fit pictures kept, and as many again of full ones.
    pub budget: usize,
    /// How long a frame stays open before its full picture is made unasked.
    pub rest: Duration,
}

impl Default for PreviewSettings {
    fn default() -> Self {
        Self {
            fit_px: FIT_PX,
            max_texture: MAX_TEXTURE,
            threads: default_preview_threads(),
            budget: BUDGET,
            rest: Duration::ZERO,
        }
    }
}

/// How many threads decode previews: a quarter of the machine, from two (the
/// open frame never waits behind a prefetch) to four.
pub fn default_preview_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    (cores / 4).clamp(2, 4)
}

/// A preview that has landed, on its way to the event loop.
enum PreviewEvent {
    Fit {
        token: u64,
        picture: Arc<Picture>,
        pending: Pending,
    },
    /// A full picture that overtook the fit one carries its ticket.
    Full {
        token: u64,
        picture: Arc<Picture>,
        pending: Option<Pending>,
    },
    FullFailed {
        token: u64,
        error: String,
    },
    Failed {
        token: u64,
        error: String,
        pending: Pending,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Size {
    Fit,
    Full,
}

/// One picture to make.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Job {
    id: i64,
    size: Size,
}

/// The frame the window has open, and what it is still owed.
struct Opened {
    id: i64,
    token: u64,
    /// The fit picture's ticket, until it lands.
    fit: Option<Pending>,
    full: bool,
    /// When the full picture is due.
    full_at: Instant,
}

/// What the decoders share.
struct Work {
    opened: Option<Opened>,
    /// The pictures to have ready, the likeliest step first.
    ahead: VecDeque<Job>,
    busy: Vec<Job>,
    fits: Lru,
    fulls: Lru,
    fit_px: u32,
    closed: bool,
}

impl Work {
    fn held(&self, job: Job) -> bool {
        match job.size {
            Size::Fit => self.fits.contains(Key::new(job.id, self.fit_px)),
            Size::Full => self.fulls.contains(Key::new(job.id, 0)),
        }
    }

    fn get(&mut self, job: Job) -> Option<Arc<Picture>> {
        match job.size {
            Size::Fit => self.fits.get(Key::new(job.id, self.fit_px)),
            Size::Full => self.fulls.get(Key::new(job.id, 0)),
        }
    }

    /// The next picture to make: the open frame's, then the ones ahead. With
    /// none to make now, how long until the open frame's full one is due.
    fn next(&mut self, now: Instant) -> Result<Job, Option<Duration>> {
        let mut wait = None;
        if let Some(opened) = &self.opened {
            let fit = Job {
                id: opened.id,
                size: Size::Fit,
            };
            let full = Job {
                id: opened.id,
                size: Size::Full,
            };
            if opened.fit.is_some() && !self.busy.contains(&fit) {
                return Ok(fit);
            }
            if opened.full && !self.busy.contains(&full) {
                if opened.full_at <= now {
                    return Ok(full);
                }
                wait = Some(opened.full_at - now);
            }
        }
        while let Some(job) = self.ahead.pop_front() {
            if !self.busy.contains(&job) && !self.held(job) {
                return Ok(job);
            }
        }
        Err(wait)
    }
}

struct Inner {
    work: Mutex<Work>,
    wake: Condvar,
    /// The token of the newest open: anything else is superseded.
    current: AtomicU64,
    next_token: AtomicU64,
    callbacks: Mutex<HashMap<u64, Callbacks>>,
    resolve: Box<dyn Fn(i64) -> Option<PathBuf> + Send + Sync>,
    colors: Arc<ColorState>,
    settings: PreviewSettings,
}

/// A mutex's contents, past a poisoned lock: a decoder that panicked leaves
/// no half-decoded picture behind.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The preview decoders.
pub struct PreviewService {
    inner: Arc<Inner>,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl PreviewService {
    /// Start the decoders; `resolve` turns a frame id into its preview
    /// file's path.
    pub fn new(
        resolve: impl Fn(i64) -> Option<PathBuf> + Send + Sync + 'static,
        settings: PreviewSettings,
        colors: Arc<ColorState>,
    ) -> Arc<PreviewService> {
        let inner = Arc::new(Inner {
            work: Mutex::new(Work {
                opened: None,
                ahead: VecDeque::new(),
                busy: Vec::new(),
                fits: Lru::new(settings.budget),
                fulls: Lru::new(settings.budget),
                fit_px: settings.fit_px,
                closed: false,
            }),
            wake: Condvar::new(),
            current: AtomicU64::new(0),
            next_token: AtomicU64::new(0),
            callbacks: Mutex::new(HashMap::new()),
            resolve: Box::new(resolve),
            colors,
            settings,
        });
        let mut threads = Vec::with_capacity(settings.threads);
        for n in 0..settings.threads {
            let inner = inner.clone();
            let handle = std::thread::Builder::new()
                .name(format!("conrod-preview-{n}"))
                .spawn(move || work(inner))
                .expect("a preview thread");
            threads.push(handle);
        }
        Arc::new(PreviewService {
            inner,
            threads: Mutex::new(threads),
        })
    }

    /// Open frame `id`. A fit picture in hand is the answer; otherwise
    /// `on_fit` is called with it once it is made. `on_full` is called with
    /// the photo at its own size after that, and `on_failed` instead of
    /// either when the file cannot be decoded at all. A call to `open`
    /// supersedes the one before it.
    pub fn open<F, G, H>(
        &self,
        id: i64,
        on_fit: F,
        on_full: G,
        on_failed: H,
    ) -> Option<slint::Image>
    where
        F: Fn(slint::Image) + Send + 'static,
        G: Fn(slint::Image) + Send + 'static,
        H: Fn() + Send + 'static,
    {
        let token = self.inner.next_token.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut callbacks = lock(&self.inner.callbacks);
            callbacks.clear();
            callbacks.insert(
                token,
                Callbacks {
                    fit: Box::new(on_fit),
                    full: Box::new(on_full),
                    failed: Box::new(on_failed),
                },
            );
        }
        self.inner.current.store(token, Ordering::SeqCst);
        // The lock is released before anything is delivered: a callback that
        // opens another frame must not find it held.
        let (fit, full) = {
            let mut work = lock(&self.inner.work);
            let full = work.get(Job {
                id,
                size: Size::Full,
            });
            let fit = work
                .get(Job {
                    id,
                    size: Size::Fit,
                })
                .or_else(|| full.clone());
            work.opened = Some(Opened {
                id,
                token,
                fit: fit.is_none().then(Pending::new),
                full: full.is_none(),
                full_at: Instant::now() + self.inner.settings.rest,
            });
            (fit, full)
        };
        self.inner.wake.notify_all();
        if let Some(picture) = full {
            // The ticket: a capture must not snapshot the window while the
            // delivery is still on its way to it.
            self.inner.post(PreviewEvent::Full {
                token,
                picture,
                pending: Some(Pending::new()),
            });
        }
        fit.map(|picture| picture.to_image())
    }

    /// The open frame's fit picture, or its full one, for a stage that has
    /// zoomed past the other. One that is not in hand is made next, and comes
    /// through the callbacks of the `open`.
    pub fn ask(&self, id: i64, full: bool) -> Option<slint::Image> {
        let size = if full { Size::Full } else { Size::Fit };
        let picture = {
            let mut work = lock(&self.inner.work);
            let picture = work.get(Job { id, size });
            if let Some(opened) = work.opened.as_mut().filter(|opened| opened.id == id) {
                match (size, picture.is_some()) {
                    (_, true) => {}
                    (Size::Full, false) => {
                        opened.full = true;
                        opened.full_at = Instant::now();
                    }
                    (Size::Fit, false) => {
                        opened.fit.get_or_insert_with(Pending::new);
                    }
                }
            }
            picture
        };
        if picture.is_none() {
            self.inner.wake.notify_all();
        }
        picture.map(|picture| picture.to_image())
    }

    /// Have the pictures of `fits` ready, and the full ones of `fulls`, in that
    /// order. They stand in for whatever an earlier call still had to make: the
    /// person has moved on.
    pub fn prefetch(&self, fits: &[i64], fulls: &[i64]) {
        {
            let mut work = lock(&self.inner.work);
            work.ahead.clear();
            work.ahead.extend(fits.iter().map(|&id| Job {
                id,
                size: Size::Fit,
            }));
            work.ahead.extend(fulls.iter().map(|&id| Job {
                id,
                size: Size::Full,
            }));
        }
        self.inner.wake.notify_all();
    }

    /// Make fit pictures `px` on the long edge from now on.
    pub fn set_fit_px(&self, px: u32) {
        lock(&self.inner.work).fit_px = px.max(1);
    }

    /// The bytes of pictures held.
    pub fn cached_bytes(&self) -> usize {
        let work = lock(&self.inner.work);
        work.fits.bytes() + work.fulls.bytes()
    }

    /// Forget `id`'s decoded pictures, so the next open reads its file again.
    /// A preview warmed after a thumbnail fallback replaces that fallback
    /// once the viewer re-opens the frame.
    pub fn forget(&self, id: i64) {
        let mut work = lock(&self.inner.work);
        work.fits.forget_frame(id);
        work.fulls.forget_frame(id);
    }
}

impl Inner {
    /// Whether `token` is the open preview still.
    fn is_current(&self, token: u64) -> bool {
        token != 0 && token == self.current.load(Ordering::SeqCst)
    }

    /// Hand a finished decode to the event loop, where a `slint::Image` may
    /// be made. Without a loop (a test, or the loop already ended) the event
    /// is applied on this thread instead, so neither the cache nor the
    /// callback is dropped silently.
    fn post(self: &Arc<Self>, event: PreviewEvent) {
        let slot = Arc::new(Mutex::new(Some(event)));
        let taken = slot.clone();
        let inner = self.clone();
        // The event is taken out of its slot in a scope of its own, so
        // the slot's lock is never held across `apply` - a delivery's
        // callback may open another preview, and a scrutinee temporary
        // would keep the slot locked for the whole delivery.
        let result = slint::invoke_from_event_loop(move || {
            let event = { lock(&taken).take() };
            if let Some(event) = event {
                inner.apply(event);
            }
        });
        if result.is_err() {
            let event = { lock(&slot).take() };
            if let Some(event) = event {
                // No loop to apply on. While the service is being torn
                // down (its threads are about to be joined) the event
                // is dropped instead: its ticket releases itself, and
                // no worker is left calling into the window from the
                // wrong thread while the join waits for it.
                if !lock(&self.work).closed {
                    self.apply(event);
                }
            }
        }
    }

    /// Call one of the open preview's callbacks, if `token` is still the open
    /// one. They are taken out of the map for the call, so a callback that
    /// opens another preview does not deadlock on its lock, and go back for
    /// the next delivery if it did not.
    fn call(&self, token: u64, act: impl FnOnce(&Callbacks)) {
        let held = { lock(&self.callbacks).remove(&token) };
        let Some(callbacks) = held.filter(|_| self.is_current(token)) else {
            return;
        };
        act(&callbacks);
        if self.is_current(token) {
            lock(&self.callbacks).insert(token, callbacks);
        }
    }

    /// Deliver an event to the open preview: a superseded decode changes
    /// nothing on the window. Whatever the outcome, its ticket is released
    /// here.
    fn apply(&self, event: PreviewEvent) {
        match event {
            PreviewEvent::Fit {
                token,
                picture,
                pending,
            } => {
                self.call(token, |callbacks| (callbacks.fit)(picture.to_image()));
                pending.done();
            }
            PreviewEvent::Full {
                token,
                picture,
                pending,
            } => {
                self.call(token, |callbacks| (callbacks.full)(picture.to_image()));
                drop(pending);
            }
            PreviewEvent::FullFailed { token, error } => {
                if self.is_current(token) {
                    eprintln!("Conrod preview: {error}");
                }
            }
            PreviewEvent::Failed {
                token,
                error,
                pending,
            } => {
                if self.is_current(token) {
                    eprintln!("Conrod preview: {error}");
                }
                self.call(token, |callbacks| (callbacks.failed)());
                pending.done();
            }
        }
    }

    /// Keep a picture that was made for `job` at `px`, and deliver it if the
    /// open frame is waiting for it.
    fn finish(self: &Arc<Self>, job: Job, px: u32, made: Result<Picture, String>) {
        let event = {
            let mut work = lock(&self.work);
            work.busy.retain(|busy| *busy != job);
            let picture = made.map(Arc::new);
            if let Ok(picture) = &picture {
                match job.size {
                    Size::Fit => work.fits.put(Key::new(job.id, px), picture.clone()),
                    Size::Full => work.fulls.put(Key::new(job.id, 0), picture.clone()),
                }
            }
            let opened = work.opened.as_mut().filter(|opened| opened.id == job.id);
            opened.and_then(|opened| {
                let token = opened.token;
                match (job.size, picture) {
                    (Size::Fit, Ok(picture)) => {
                        opened.fit.take().map(|pending| PreviewEvent::Fit {
                            token,
                            picture,
                            pending,
                        })
                    }
                    (Size::Fit, Err(error)) => opened.fit.take().map(|pending| {
                        opened.full = false;
                        PreviewEvent::Failed {
                            token,
                            error,
                            pending,
                        }
                    }),
                    (Size::Full, Ok(picture)) => {
                        std::mem::take(&mut opened.full).then(|| PreviewEvent::Full {
                            token,
                            picture,
                            pending: opened.fit.take(),
                        })
                    }
                    // The fit picture is on the window: the loupe keeps what it
                    // shows, and the log says why it never sharpens.
                    (Size::Full, Err(error)) => std::mem::take(&mut opened.full)
                        .then_some(PreviewEvent::FullFailed { token, error }),
                }
            })
        };
        if let Some(event) = event {
            self.post(event);
        }
    }
}

impl PreviewService {
    /// Close the work queue and wake the decoders, without joining them.
    fn close(&self) {
        lock(&self.inner.work).closed = true;
        self.inner.wake.notify_all();
    }

    /// Close and join the decoders. The window's teardown calls this; a
    /// drop (the loupe's live state sits in a thread-local) only closes.
    pub fn shutdown(&self) {
        self.close();
        for thread in std::mem::take(&mut *lock(&self.threads)) {
            let _ = thread.join();
        }
    }
}

impl Drop for PreviewService {
    fn drop(&mut self) {
        // Close only, never join (see `Warmer`).
        self.close();
        drop(std::mem::take(&mut *lock(&self.threads)));
    }
}

/// One decoder's loop.
fn work(inner: Arc<Inner>) {
    loop {
        let (job, px) = {
            let mut work = lock(&inner.work);
            loop {
                if work.closed {
                    return;
                }
                work = match work.next(Instant::now()) {
                    Ok(job) => {
                        work.busy.push(job);
                        break (job, work.fit_px);
                    }
                    Err(Some(due)) => {
                        inner
                            .wake
                            .wait_timeout(work, due)
                            .unwrap_or_else(|e| e.into_inner())
                            .0
                    }
                    Err(None) => inner.wake.wait(work).unwrap_or_else(|e| e.into_inner()),
                };
            }
        };
        let made = make(&inner, job, px);
        inner.finish(job, px, made);
    }
}

/// Decode one picture.
fn make(inner: &Inner, job: Job, px: u32) -> Result<Picture, String> {
    let path =
        (inner.resolve)(job.id).ok_or_else(|| format!("frame {}: no preview file", job.id))?;
    let bytes = read(&path)?;
    let target = inner.colors.target();
    let most = inner.settings.max_texture;
    match job.size {
        Size::Fit => prepare_fit(&bytes, px, &target, most),
        Size::Full => prepare(&bytes, None, &target, most),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::monitor::MonitorProfile;
    use crate::images::test_serial;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{Receiver, Sender};

    /// A flat-coloured preview JPEG of `width` × `height`.
    fn view_jpeg(dir: &Path, name: &str, width: u32, height: u32) -> PathBuf {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join(name);
        image::RgbImage::from_pixel(width, height, image::Rgb([90, 140, 200]))
            .save_with_format(&path, image::ImageFormat::Jpeg)
            .expect("the test preview writes");
        path
    }

    fn colors() -> Arc<ColorState> {
        Arc::new(ColorState::new(MonitorProfile::srgb()))
    }

    fn settings(fit_px: u32) -> PreviewSettings {
        PreviewSettings {
            fit_px,
            max_texture: 16384,
            threads: 1,
            budget: 64 << 20,
            rest: Duration::ZERO,
        }
    }

    /// Fit is stage 0, full is stage 1; the frame says which open it was.
    fn stages(rx: &Receiver<(u8, i64, u32, u32)>) -> Vec<(u8, i64, u32, u32)> {
        let mut events = Vec::new();
        while let Ok(event) = rx.recv_timeout(Duration::from_secs(3)) {
            events.push(event);
        }
        events
    }

    /// The two callbacks of one open, reporting their sizes.
    fn watch(
        stage: u8,
        id: i64,
        tx: Sender<(u8, i64, u32, u32)>,
    ) -> impl Fn(slint::Image) + Send + 'static {
        move |image: slint::Image| {
            let size = image.size();
            let _ = tx.send((stage, id, size.width, size.height));
        }
    }

    #[test]
    fn the_fit_picture_lands_before_the_full_one() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-fit-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-5.jpg", 800, 600);
        let (tx, rx) = std::sync::mpsc::channel();
        let service = PreviewService::new(move |_id| Some(path.clone()), settings(400), colors());
        service.open(5, watch(0, 5, tx.clone()), watch(1, 5, tx), || {});
        let events = stages(&rx);
        assert_eq!(events, vec![(0, 5, 400, 300), (1, 5, 800, 600)]);
        assert!(
            service.cached_bytes() >= 800 * 600 * 4,
            "the full picture is kept"
        );
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_second_open_of_a_frame_in_hand_is_answered_at_once() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-hit-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-6.jpg", 640, 480);
        let (tx, rx) = std::sync::mpsc::channel();
        let service = PreviewService::new(move |_id| Some(path.clone()), settings(320), colors());
        service.open(6, watch(0, 6, tx.clone()), watch(1, 6, tx.clone()), || {});
        let _ = stages(&rx);
        let fit = service.open(6, watch(0, 6, tx.clone()), watch(1, 6, tx), || {});
        let size = fit.expect("the fit picture is in hand").size();
        assert_eq!((size.width, size.height), (320, 240));
        let events = stages(&rx);
        assert_eq!(events, vec![(1, 6, 640, 480)], "and the full one with it");
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prefetch_makes_the_next_open_a_hit() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-pre-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-7.jpg", 900, 600);
        let service = PreviewService::new(move |_id| Some(path.clone()), settings(300), colors());
        service.prefetch(&[7], &[]);
        let started = std::time::Instant::now();
        while service.cached_bytes() == 0 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(
            service.cached_bytes(),
            300 * 200 * 4,
            "a step ahead costs a fit picture, not the whole photo"
        );
        let (tx, rx) = std::sync::mpsc::channel();
        let fit = service.open(7, watch(0, 7, tx.clone()), watch(1, 7, tx), || {});
        assert_eq!(fit.map(|image| image.size().width), Some(300));
        assert_eq!(stages(&rx), vec![(1, 7, 900, 600)]);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_superseded_open_never_draws_its_full_picture() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-sup-{}", std::process::id()));
        let one = view_jpeg(&dir, "view-8.jpg", 1200, 900);
        let two = view_jpeg(&dir, "view-9.jpg", 1200, 900);
        let (tx, rx) = std::sync::mpsc::channel();
        let (entered, reached) = std::sync::mpsc::channel();
        // The window's busy gate: frame 8's fit is delivered, then the
        // decoder is held before frame 8's full decode is delivered.
        let hold = Arc::new((Mutex::new(false), Condvar::new()));
        let gate = hold.clone();
        let service = PreviewService::new(
            move |id| match id {
                8 => Some(one.clone()),
                _ => Some(two.clone()),
            },
            settings(600),
            colors(),
        );

        let fit_tx = tx.clone();
        service.open(
            8,
            move |image: slint::Image| {
                let size = image.size();
                let _ = fit_tx.send((0, 8, size.width, size.height));
                let _ = entered.send(());
                let (lock, wake) = &*gate;
                let mut open = lock.lock().unwrap_or_else(|e| e.into_inner());
                while !*open {
                    open = wake.wait(open).unwrap_or_else(|e| e.into_inner());
                }
            },
            watch(1, 8, tx.clone()),
            || {},
        );
        reached
            .recv_timeout(Duration::from_secs(5))
            .expect("frame 8's fit is on the window");

        // Frame 9 opens while frame 8 is held before its full delivery.
        service.open(9, watch(0, 9, tx.clone()), watch(1, 9, tx), || {});
        *hold.0.lock().unwrap_or_else(|e| e.into_inner()) = true;
        hold.1.notify_all();

        let events = stages(&rx);
        assert!(
            events.contains(&(0, 8, 600, 450)),
            "frame 8's fit was drawn: {events:?}"
        );
        assert!(
            !events.iter().any(|(stage, id, ..)| *stage == 1 && *id == 8),
            "frame 8's full picture is not drawn over frame 9: {events:?}"
        );
        assert!(
            events.contains(&(0, 9, 600, 450)) && events.contains(&(1, 9, 1200, 900)),
            "frame 9 arrives whole: {events:?}"
        );
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The fit delivery takes its callbacks out of the map before calling
    /// them, so a callback that itself opens another frame (a landing
    /// that triggers a rebuild asks the same service again) must not
    /// find the map - or any lock on the way to it - still held: that
    /// wedged the applying thread inside the re-insert afterwards,
    /// leaving the pane blank and the service unjoinable at teardown.
    #[test]
    fn a_fit_callback_that_opens_another_frame_does_not_deadlock() {
        let _serial = test_serial();
        let dir =
            std::env::temp_dir().join(format!("conrod-preview-reopen-{}", std::process::id()));
        let one = view_jpeg(&dir, "view-8.jpg", 800, 600);
        let two = view_jpeg(&dir, "view-9.jpg", 800, 600);
        let (tx, rx) = std::sync::mpsc::channel();
        let service = PreviewService::new(
            move |id| match id {
                8 => Some(one.clone()),
                _ => Some(two.clone()),
            },
            settings(400),
            colors(),
        );
        let weak = Arc::downgrade(&service);
        let fit_tx = tx.clone();
        let reopen_tx = tx.clone();
        let reopen_full_tx = tx.clone();
        service.open(
            8,
            move |image: slint::Image| {
                let size = image.size();
                let _ = fit_tx.send((0, 8, size.width, size.height));
                // Re-open from inside the delivery, on the applying thread.
                if let Some(service) = weak.upgrade() {
                    service.open(
                        9,
                        watch(0, 9, reopen_tx.clone()),
                        watch(1, 9, reopen_full_tx.clone()),
                        || {},
                    );
                }
            },
            watch(1, 8, tx.clone()),
            || {},
        );
        let events = stages(&rx);
        if !events.contains(&(0, 9, 400, 300)) || !events.contains(&(1, 9, 800, 600)) {
            // A wedged worker would hang the join in drop: leak the
            // service instead, so the failure reports and the binary
            // still exits (the thread dies with the process).
            std::mem::forget(service);
            panic!("the re-opened frame never landed: {events:?}");
        }
        assert!(
            !events.iter().any(|(stage, id, ..)| *stage == 1 && *id == 8),
            "frame 8's full picture is superseded by the re-open: {events:?}"
        );
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_frame_with_no_preview_file_delivers_nothing_and_releases_its_ticket() {
        let _serial = test_serial();
        let before = crate::images::pending();
        let (tx, rx) = std::sync::mpsc::channel();
        let (fail_tx, fail_rx) = std::sync::mpsc::channel();
        let service = PreviewService::new(|_id| None, settings(400), colors());
        service.open(10, watch(0, 10, tx.clone()), watch(1, 10, tx), move || {
            let _ = fail_tx.send(());
        });
        assert!(
            rx.recv_timeout(Duration::from_millis(400)).is_err(),
            "no file, no picture"
        );
        assert!(
            fail_rx.recv_timeout(Duration::from_secs(5)).is_ok(),
            "the failure is reported, so the caller can ask again \
             instead of believing this frame is still opening"
        );
        let started = std::time::Instant::now();
        while crate::images::pending() != before && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(crate::images::pending(), before, "the ticket is released");
        assert_eq!(service.cached_bytes(), 0);
        drop(service);
    }

    #[test]
    fn the_prefetch_skips_the_frame_it_already_holds() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-skip-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-11.jpg", 300, 300);
        let service = PreviewService::new(move |_id| Some(path.clone()), settings(300), colors());
        service.prefetch(&[11], &[]);
        let started = std::time::Instant::now();
        while service.cached_bytes() == 0 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let held = service.cached_bytes();
        assert!(held > 0);
        // A second prefetch of the same frame adds nothing and decodes
        // nothing: the cache is what it was.
        service.prefetch(&[11], &[]);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(service.cached_bytes(), held);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_full_picture_waits_until_the_person_rests_on_the_frame_or_zooms_in() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-rest-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-12.jpg", 800, 600);
        let (tx, rx) = std::sync::mpsc::channel();
        let service = PreviewService::new(
            move |_id| Some(path.clone()),
            PreviewSettings {
                rest: Duration::from_secs(3600),
                ..settings(400)
            },
            colors(),
        );
        let in_hand = service.open(12, watch(0, 12, tx.clone()), watch(1, 12, tx), || {});
        assert!(in_hand.is_none());
        let first = rx.recv_timeout(Duration::from_secs(5));
        assert_eq!(first, Ok((0, 12, 400, 300)));
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "a frame passed by never costs its full picture"
        );
        assert!(service.ask(12, true).is_none(), "a zoom asks for it");
        let full = rx.recv_timeout(Duration::from_secs(5));
        assert_eq!(full, Ok((1, 12, 800, 600)));
        let again = service.ask(12, true).expect("it stays in hand");
        assert_eq!(again.size().width, 800);
        let fit = service.ask(12, false).expect("so does the fit one");
        assert_eq!(fit.size().width, 400);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_step_on_replaces_what_the_last_one_wanted_ready() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-ahead-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-20.jpg", 60, 40);
        let (asked, asks) = std::sync::mpsc::channel();
        let (release, held) = std::sync::mpsc::channel::<()>();
        let held = Mutex::new(held);
        let service = PreviewService::new(
            move |id| {
                let _ = asked.send(id);
                let _ = lock(&held).recv_timeout(Duration::from_secs(5));
                Some(path.clone())
            },
            settings(60),
            colors(),
        );
        service.prefetch(&[20, 21, 22], &[]);
        assert_eq!(asks.recv_timeout(Duration::from_secs(5)), Ok(20));
        // The one decoder is on frame 20: the person is two steps on.
        service.prefetch(&[22, 23], &[]);
        for _ in 0..4 {
            let _ = release.send(());
        }
        assert_eq!(asks.recv_timeout(Duration::from_secs(5)), Ok(22));
        assert_eq!(asks.recv_timeout(Duration::from_secs(5)), Ok(23));
        assert!(asks.recv_timeout(Duration::from_millis(200)).is_err());
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stage_of_another_size_gets_fit_pictures_of_that_size() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-px-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-30.jpg", 900, 600);
        let (tx, rx) = std::sync::mpsc::channel();
        let service = PreviewService::new(
            move |_id| Some(path.clone()),
            PreviewSettings {
                rest: Duration::from_secs(3600),
                ..settings(300)
            },
            colors(),
        );
        service.open(30, watch(0, 30, tx.clone()), watch(1, 30, tx), || {});
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok((0, 30, 300, 200))
        );
        service.set_fit_px(600);
        assert!(
            service.ask(30, false).is_none(),
            "the small one no longer serves"
        );
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)),
            Ok((0, 30, 600, 400))
        );
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
