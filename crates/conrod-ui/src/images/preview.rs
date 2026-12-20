//! The loupe's previews: `view-{id}.jpg`, decoded at the fit size first and
//! at its own size after.
//!
//! A CR3 preview is 6000 × 4000 at most, under the 16384 texture limit the
//! window asks for, so the full picture is the file as it is; the fit one is
//! the same file scaled to [`PreviewSettings::fit_px`], which lands in tens
//! of milliseconds where the full decode takes a few hundred. `on_fit` is
//! therefore called before `on_full`, once per [`PreviewService::open`], and
//! where a Slint event loop is running they run on it, where a
//! `slint::Image` may be made. A second `open` supersedes the first: the
//! older frame's full decode is dropped rather than drawn over the newer
//! one.
//!
//! [`PreviewService::prefetch`] fills the cache for the frames either side
//! of the one open, so stepping to the neighbour is a hit. A prefetch
//! changes nothing on the window: it has no callbacks.
//!
//! The full picture is what the cache keeps; the fit picture is thrown away
//! after its one delivery.

use std::collections::{HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use crate::color::ColorState;

use super::{prepare, read, Key, Lru, Pending, Picture, BUDGET, MAX_TEXTURE};

/// The fit picture's long edge: 2560 keeps a 6000 × 4000 preview whole in
/// the loupe of a 1440 × 920 window sharp at 2× scale.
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
    /// The fit picture's long edge.
    pub fit_px: u32,
    /// The device's largest texture; a bigger picture is reduced.
    pub max_texture: u32,
    /// Decoder threads.
    pub threads: usize,
    /// Bytes of full pictures kept.
    pub budget: usize,
}

impl Default for PreviewSettings {
    fn default() -> Self {
        Self {
            fit_px: FIT_PX,
            max_texture: MAX_TEXTURE,
            threads: default_preview_threads(),
            budget: BUDGET,
        }
    }
}

/// How many threads decode previews: a quarter of the machine, one or two,
/// so a prefetch never delays the frame being opened for long.
pub fn default_preview_threads() -> usize {
    let cores = std::thread::available_parallelism().map_or(2, |n| n.get());
    (cores / 4).clamp(1, 2)
}

/// A preview that has landed, on its way to the event loop.
enum PreviewEvent {
    Fit {
        token: u64,
        picture: Arc<Picture>,
        pending: Pending,
    },
    Full {
        token: u64,
        picture: Arc<Picture>,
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

struct Job {
    id: i64,
    /// The open this decode belongs to; `0` for a prefetch.
    token: u64,
    pending: Pending,
}

struct Inner {
    jobs: Mutex<VecDeque<Job>>,
    wake: Condvar,
    lru: Mutex<Lru>,
    /// The `(frame, token)` pairs being decoded, so a prefetch does not ask
    /// for one already in hand.
    inflight: Mutex<Vec<(i64, u64)>>,
    /// The token of the newest open: anything else is superseded.
    current: AtomicU64,
    next_token: AtomicU64,
    callbacks: Mutex<HashMap<u64, Callbacks>>,
    resolve: Box<dyn Fn(i64) -> Option<PathBuf> + Send + Sync>,
    colors: Arc<ColorState>,
    settings: PreviewSettings,
    closed: AtomicBool,
}

/// A mutex's contents, past a poisoned lock: a decoder that panicked leaves
/// no half-decoded picture behind.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

/// The preview decoders.
pub struct PreviewService {
    inner: Arc<Inner>,
    threads: Vec<std::thread::JoinHandle<()>>,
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
            jobs: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            lru: Mutex::new(Lru::new(settings.budget)),
            inflight: Mutex::new(Vec::new()),
            current: AtomicU64::new(0),
            next_token: AtomicU64::new(0),
            callbacks: Mutex::new(HashMap::new()),
            resolve: Box::new(resolve),
            colors,
            settings,
            closed: AtomicBool::new(false),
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
        Arc::new(PreviewService { inner, threads })
    }

    /// Open frame `id`: `on_fit` is called with the fit picture, then
    /// `on_full` with the whole one; if neither can be decoded (no file,
    /// no readable picture), `on_failed` is called instead. A call to
    /// `open` supersedes the one before it.
    pub fn open<F, G, H>(&self, id: i64, on_fit: F, on_full: G, on_failed: H)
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
        let key = Key::new(id, 0);
        // The lock is released before the callbacks: a callback that opens
        // another frame must not find the cache held. Scoped so the guard
        // is dropped here whichever way this toolchain scopes a let
        // temporary - held over the resolve/enqueue below it would invert
        // the inflight-then-lru order `prefetch` takes.
        let cached = { lock(&self.inner.lru).get(key) };
        if let Some(picture) = cached {
            // In hand: both callbacks at once, nothing queued. The fit
            // delivery carries a ticket of its own: the events are only
            // queued on the event loop at this point, and the capture's
            // idle test must not see PENDING at zero (and snapshot a
            // pane with no picture yet) while they are still in flight.
            self.inner.post(PreviewEvent::Fit {
                token,
                picture: picture.clone(),
                pending: Pending::new(),
            });
            self.inner.post(PreviewEvent::Full { token, picture });
            return;
        }
        self.inner.enqueue(Job {
            id,
            token,
            pending: Pending::new(),
        });
    }

    /// Fill the cache for `ids`, so stepping to one of them is a hit. The
    /// frame already being decoded is not asked for twice, and nothing is
    /// drawn.
    pub fn prefetch(&self, ids: &[i64]) {
        // The frames worth asking for, decided and marked in-flight under
        // the locks (`inflight` then `lru`); the queueing outside `lru`,
        // so no duplicate decodes or TOCTOU slips in between.
        let wanted: Vec<i64> = {
            let mut inflight = lock(&self.inner.inflight);
            let lru = lock(&self.inner.lru);
            let mut wanted = Vec::new();
            for &id in ids {
                if !inflight.iter().any(|(busy, _)| *busy == id)
                    && !lru.contains(Key::new(id, 0))
                {
                    inflight.push((id, 0));
                    wanted.push(id);
                }
            }
            wanted
        };
        if wanted.is_empty() {
            return;
        }
        {
            let mut jobs = lock(&self.inner.jobs);
            for id in wanted {
                jobs.push_back(Job {
                    id,
                    token: 0,
                    pending: Pending::none(),
                });
            }
        }
        self.inner.wake.notify_all();
    }

    /// The bytes of full pictures held.
    pub fn cached_bytes(&self) -> usize {
        lock(&self.inner.lru).bytes()
    }

    /// Forget `id`'s decoded picture, so the next open reads its file again.
    /// A preview warmed after a thumbnail fallback replaces that fallback
    /// once the viewer re-opens the frame.
    pub fn forget(&self, id: i64) {
        lock(&self.inner.lru).forget(Key::new(id, 0));
    }
}

impl Inner {
    /// Whether `token` is the open preview still.
    fn is_current(&self, token: u64) -> bool {
        token != 0 && token == self.current.load(Ordering::SeqCst)
    }

    /// Queue `job` and wake a decoder.
    fn enqueue(&self, job: Job) {
        {
            let mut inflight = lock(&self.inflight);
            if !inflight.contains(&(job.id, job.token)) {
                inflight.push((job.id, job.token));
            }
        }
        let mut jobs = lock(&self.jobs);
        if job.token == 0 {
            jobs.push_back(job);
        } else {
            jobs.push_front(job);
        }
        self.wake.notify_one();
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
                if !self.closed.load(Ordering::Relaxed) {
                    self.apply(event);
                }
            }
        }
    }

    /// Call the open preview's callback, if this token is still the open
    /// one: a superseded decode changes nothing on the window. Whatever the
    /// outcome, the decode's ticket is released here.
    fn apply(&self, event: PreviewEvent) {
        match event {
            PreviewEvent::Fit {
                token,
                picture,
                pending,
            } => {
                // Taken out for the call, so a callback that opens another
                // preview does not deadlock on the map's lock. The remove
                // is scoped: the guard must be gone before the callback
                // runs and before the re-insert below re-locks the map,
                // whichever way this toolchain scopes a let temporary -
                // held across either, the re-lock blocks on itself and
                // the thread applying the delivery (the event loop, or a
                // worker at teardown) never comes back.
                let held = { lock(&self.callbacks).remove(&token) };
                if self.is_current(token) {
                    if let Some(callbacks) = held.as_ref() {
                        (callbacks.fit)(picture.to_image());
                    }
                }
                let still_current = self.is_current(token);
                if let Some(callbacks) = held {
                    if still_current {
                        lock(&self.callbacks).insert(token, callbacks);
                    }
                }
                pending.done();
            }
            PreviewEvent::Full { token, picture } => {
                let callbacks = { lock(&self.callbacks).remove(&token) };
                if self.is_current(token) {
                    if let Some(callbacks) = callbacks {
                        (callbacks.full)(picture.to_image());
                    }
                }
            }
            PreviewEvent::FullFailed { token, error } => {
                lock(&self.callbacks).remove(&token);
                if self.is_current(token) {
                    eprintln!("Conrod preview: {error}");
                }
            }
            PreviewEvent::Failed {
                token,
                error,
                pending,
            } => {
                let callbacks = { lock(&self.callbacks).remove(&token) };
                if self.is_current(token) {
                    eprintln!("Conrod preview: {error}");
                    if let Some(callbacks) = callbacks {
                        (callbacks.failed)();
                    }
                }
                pending.done();
            }
        }
    }
}

impl Drop for PreviewService {
    fn drop(&mut self) {
        self.inner.closed.store(true, Ordering::Relaxed);
        self.inner.wake.notify_all();
        for thread in std::mem::take(&mut self.threads) {
            let _ = thread.join();
        }
    }
}

/// One decoder's loop.
fn work(inner: Arc<Inner>) {
    loop {
        let job = {
            let mut jobs = lock(&inner.jobs);
            loop {
                if inner.closed.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(job) = jobs.pop_front() {
                    break job;
                }
                let (guard, _) = inner
                    .wake
                    .wait_timeout(jobs, Duration::from_millis(200))
                    .unwrap_or_else(|e| e.into_inner());
                jobs = guard;
            }
        };
        run(&inner, job);
    }
}

/// Decode one job: the fit picture, then the full one, or the cache alone
/// for a prefetch.
fn run(inner: &Arc<Inner>, job: Job) {
    let key = Key::new(job.id, 0);
    let done = |id: i64, token: u64| {
        lock(&inner.inflight).retain(|(busy, ours)| (*busy, *ours) != (id, token));
    };
    // A superseded open stops before it costs a decode.
    if job.token != 0 && !inner.is_current(job.token) {
        done(job.id, job.token);
        return;
    }
    let Some(path) = (inner.resolve)(job.id) else {
        done(job.id, job.token);
        inner.post(PreviewEvent::Failed {
            token: job.token,
            error: format!("frame {}: no preview file", job.id),
            pending: job.pending,
        });
        return;
    };
    let bytes = match read(&path) {
        Ok(bytes) => bytes,
        Err(error) => {
            done(job.id, job.token);
            inner.post(PreviewEvent::Failed {
                token: job.token,
                error,
                pending: job.pending,
            });
            return;
        }
    };
    let target = inner.colors.target();

    // The ticket covers the fit picture: it is released once the fit has
    // been drawn, or with the failure that stopped either decode.
    let mut pending = Some(job.pending);
    if job.token != 0 {
        match prepare(
            &bytes,
            Some(inner.settings.fit_px),
            &target,
            inner.settings.max_texture,
        ) {
            Ok(picture) => inner.post(PreviewEvent::Fit {
                token: job.token,
                picture: Arc::new(picture),
                pending: pending.take().expect("one ticket"),
            }),
            Err(error) => {
                done(job.id, job.token);
                inner.post(PreviewEvent::Failed {
                    token: job.token,
                    error,
                    pending: pending.take().expect("one ticket"),
                });
                return;
            }
        }
    }

    let full = prepare(&bytes, None, &target, inner.settings.max_texture);
    done(job.id, job.token);
    match full {
        Ok(picture) => {
            let picture = Arc::new(picture);
            { lock(&inner.lru).put(key, picture.clone()); }
            if inner.is_current(job.token) {
                inner.post(PreviewEvent::Full {
                    token: job.token,
                    picture,
                });
            }
        }
        Err(error) => {
            // The fit picture is already on the window (or this was a
            // prefetch): there is no second callback to fail, so the loupe
            // keeps what it shows, drops the callback entry after Fit on the
            // event loop, and logs why it never sharpens.
            if job.token != 0 {
                inner.post(PreviewEvent::FullFailed {
                    token: job.token,
                    error,
                });
            }
        }
    }
    // A prefetch, or an open superseded during its full decode: the ticket
    // is released here rather than travelling with an event nobody waits
    // for.
    drop(pending);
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
        }
    }

    /// Fit is stage 0, full is stage 1; the frame says which open it was.
    fn stages(rx: &Receiver<(u8, i64, u32, u32)>) -> Vec<(u8, i64, u32, u32)> {
        let mut events = Vec::new();
        while let Ok(event) = rx.recv_timeout(Duration::from_millis(700)) {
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
    fn a_second_open_of_a_cached_frame_is_both_callbacks_at_once() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-hit-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-6.jpg", 640, 480);
        let (tx, rx) = std::sync::mpsc::channel();
        let service = PreviewService::new(move |_id| Some(path.clone()), settings(320), colors());
        service.open(6, watch(0, 6, tx.clone()), watch(1, 6, tx.clone()), || {});
        let _ = stages(&rx);
        // In hand now: both callbacks fire from the cache, at native size.
        service.open(6, watch(0, 6, tx.clone()), watch(1, 6, tx), || {});
        let events = stages(&rx);
        assert_eq!(events, vec![(0, 6, 640, 480), (1, 6, 640, 480)]);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_prefetch_makes_the_next_open_a_hit() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-preview-pre-{}", std::process::id()));
        let path = view_jpeg(&dir, "view-7.jpg", 900, 600);
        let service = PreviewService::new(move |_id| Some(path.clone()), settings(300), colors());
        service.prefetch(&[7]);
        let started = std::time::Instant::now();
        while service.cached_bytes() == 0 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(
            service.cached_bytes() >= 900 * 600 * 4,
            "the prefetch fills the cache"
        );
        let (tx, rx) = std::sync::mpsc::channel();
        service.open(7, watch(0, 7, tx.clone()), watch(1, 7, tx), || {});
        let events = stages(&rx);
        assert_eq!(
            events,
            vec![(0, 7, 900, 600), (1, 7, 900, 600)],
            "a hit needs no fit decode: the full picture serves both"
        );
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
        let dir = std::env::temp_dir().join(format!("conrod-preview-reopen-{}", std::process::id()));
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
        service.prefetch(&[11]);
        let started = std::time::Instant::now();
        while service.cached_bytes() == 0 && started.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let held = service.cached_bytes();
        assert!(held > 0);
        // A second prefetch of the same frame adds nothing and decodes
        // nothing: the cache is what it was.
        service.prefetch(&[11]);
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(service.cached_bytes(), held);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
