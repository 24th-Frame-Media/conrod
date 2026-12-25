//! The thumbnail decoders: `(cores / 2).clamp(2, 8)` threads, overridable
//! with `CONROD_THUMB_THREADS`, behind a priority queue and a generation
//! floor.
//!
//! Three priorities, as §2.5 asks: the cells on screen first, then the rows
//! in the window's margin, then the prefetch behind both. Within one
//! priority the queue is first in, first out. A request for a picture the
//! cache holds is answered at once on the caller's thread, with no decode
//! and no thread hop.
//!
//! A generation is the caller's scroll epoch. [`ThumbService::cancel_below`]
//! drops every queued request from an older one, and a decode still running
//! whose generation is under the floor is dropped instead of delivered, so
//! a fast scroll never paints a row the window has left. The caller is told
//! either way through the delivery closure it gave the service: `Ready`,
//! `Failed`, or a `cached` hit already in hand.
//!
//! Delivery runs on the decoder thread, because [`Picture`] is `Send` and
//! `slint::Image` is not: the caller marshals to the event loop, builds the
//! `Image` there and drops the event's [`Pending`] ticket once the cell has
//! its picture. A file is never decoded by two threads at once: a second
//! ask for one in hand is dropped, and the running decode's result serves
//! both rows.

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Duration;

use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;

use super::{default_threads, prepare_file, Key, Lru, Pending, Picture, BUDGET, MAX_TEXTURE};

/// How many priority queues: on screen, the margin, the prefetch.
const PRIORITIES: usize = 3;

/// The most urgent priority: a cell on screen.
pub const VISIBLE: u8 = 0;
/// The rows a screen's worth above and below the window.
pub const MARGIN: u8 = 1;
/// Behind everything: the rows a scroll may bring in.
pub const PREFETCH: u8 = 2;

/// What a thumbnail request finished with.
#[derive(Debug)]
pub enum ThumbEvent {
    /// The picture, at `px` on its long edge.
    Ready {
        /// The frame.
        id: i64,
        /// The long edge asked for.
        px: u32,
        /// The scroll epoch the request was made in.
        generation: u64,
        /// Three bytes a pixel.
        picture: Arc<Picture>,
        /// True for a picture the cache already held: no decode ran.
        cached: bool,
        /// The decode's count in [`super::PENDING`], released once the
        /// picture is on the window. `Pending::none` for a cache hit.
        pending: Pending,
    },
    /// The file could not be read or decoded.
    Failed {
        /// The frame.
        id: i64,
        /// The long edge asked for.
        px: u32,
        /// The scroll epoch the request was made in.
        generation: u64,
        /// What went wrong, with the path.
        error: String,
        /// The decode's count in [`super::PENDING`].
        pending: Pending,
    },
}

/// Makes the picture of a file: at most so many pixels on its long edge, in the
/// monitor's colours, within the texture limit.
pub type Make = fn(&Path, Option<u32>, &MonitorProfile, u32) -> Result<Picture, String>;

/// How many decoders, how much memory, what texture limit.
#[derive(Debug, Clone, Copy)]
pub struct ThumbSettings {
    /// Decoder threads.
    pub threads: usize,
    /// Bytes of decoded pictures kept for back-scrolling.
    pub budget: usize,
    /// The device's largest texture; a bigger picture is reduced.
    pub max_texture: u32,
    /// How a file becomes a picture: read whole and decoded, unless it is a
    /// kind of file that has its picture somewhere inside.
    pub make: Make,
}

impl Default for ThumbSettings {
    fn default() -> Self {
        Self {
            threads: default_threads(),
            budget: BUDGET,
            max_texture: MAX_TEXTURE,
            make: prepare_file,
        }
    }
}

/// One request waiting for a decoder.
struct Job {
    key: Key,
    path: PathBuf,
    generation: u64,
    pending: Pending,
}

/// The three queues, the in-flight map, and the generation floor.
struct Queues {
    jobs: [VecDeque<Job>; PRIORITIES],
    /// What is queued or in a decoder's hands, with the last generation that
    /// asked for it.
    inflight: HashMap<Key, u64>,
    floor: u64,
}

impl Queues {
    fn new() -> Queues {
        Queues {
            jobs: Default::default(),
            inflight: HashMap::new(),
            floor: 0,
        }
    }

    /// Queue or update `key` at `priority` and `generation`, returning `true`
    /// when a new job was enqueued.
    fn request(&mut self, key: Key, path: PathBuf, priority: u8, generation: u64) -> bool {
        if generation < self.floor {
            return false;
        }
        let new_prio = usize::from(priority).min(PRIORITIES - 1);
        for old_prio in 0..PRIORITIES {
            if let Some(pos) = self.jobs[old_prio].iter().position(|job| job.key == key) {
                let updated_gen = {
                    let job = &mut self.jobs[old_prio][pos];
                    job.generation = job.generation.max(generation);
                    job.path = path;
                    job.generation
                };
                self.inflight.insert(key, updated_gen);
                if new_prio < old_prio {
                    if let Some(job) = self.jobs[old_prio].remove(pos) {
                        self.jobs[new_prio].push_back(job);
                    }
                }
                return false;
            }
        }
        // A decoder has it in hand: what it makes is still wanted, and lands
        // when it is made, not behind everything that waits.
        if let Some(asked) = self.inflight.get_mut(&key) {
            *asked = generation.max(*asked);
            return false;
        }
        self.inflight.insert(key, generation);
        self.jobs[new_prio].push_back(Job {
            key,
            path,
            generation,
            pending: Pending::new(),
        });
        true
    }

    /// The most urgent job, first in first out within its priority.
    fn pop(&mut self) -> Option<Job> {
        self.jobs.iter_mut().find_map(|queue| queue.pop_front())
    }

    /// Drop every job from a generation under `generation`, and refuse
    /// later arrivals from one; clears their in-flight marks.
    fn cancel_below(&mut self, generation: u64) {
        self.floor = self.floor.max(generation);
        for queue in &mut self.jobs {
            let mut kept = VecDeque::with_capacity(queue.len());
            for job in queue.drain(..) {
                if job.generation < generation {
                    if self.inflight.get(&job.key) == Some(&job.generation) {
                        self.inflight.remove(&job.key);
                    }
                } else {
                    kept.push_back(job);
                }
            }
            *queue = kept;
        }
    }

    /// A decoder is done with `key`: the generation that still wants it.
    fn finish(&mut self, key: Key) -> Option<u64> {
        self.inflight
            .remove(&key)
            .filter(|asked| *asked >= self.floor)
    }
}

/// The state the decoders share: the queues, the cache, and what is in hand.
struct Inner {
    queues: Mutex<Queues>,
    wake: Condvar,
    lru: Mutex<Lru>,
    floor: AtomicU64,
    closed: AtomicBool,
    deliver: Box<dyn Fn(ThumbEvent) + Send + Sync>,
    colors: Arc<ColorState>,
    max_texture: u32,
    make: Make,
}

impl Inner {
    fn is_stale(&self, generation: u64) -> bool {
        generation < self.floor.load(Ordering::Acquire)
    }

    /// Decode one job: read, prepare at `px`, to `Picture`.
    fn decode(&self, job: &Job) -> Result<Arc<Picture>, String> {
        // A look at the cells' loading state: `CONROD_MOCK_SLOW_THUMB_MS` holds
        // each decode that long. Unset in every real run.
        static SLOW_MOCK: OnceLock<Option<Duration>> = OnceLock::new();
        if let Some(delay) = *SLOW_MOCK.get_or_init(|| {
            std::env::var("CONROD_MOCK_SLOW_THUMB_MS")
                .ok()
                .and_then(|value| value.parse::<u64>().ok())
                .map(Duration::from_millis)
        }) {
            std::thread::sleep(delay);
        }
        let px = (job.key.px > 0).then_some(job.key.px);
        let target = self.colors.target();
        (self.make)(&job.path, px, &target, self.max_texture).map(Arc::new)
    }
}

/// The thumbnail decoders, owned by whoever draws the grid.
pub struct ThumbService {
    inner: Arc<Inner>,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl ThumbService {
    /// Start `settings.threads` decoders; `deliver` is called on those
    /// threads for everything that lands, fails or is served from the
    /// cache.
    pub fn new(
        settings: ThumbSettings,
        colors: Arc<ColorState>,
        deliver: impl Fn(ThumbEvent) + Send + Sync + 'static,
    ) -> Arc<ThumbService> {
        let inner = Arc::new(Inner {
            queues: Mutex::new(Queues::new()),
            wake: Condvar::new(),
            lru: Mutex::new(Lru::new(settings.budget)),
            floor: AtomicU64::new(0),
            closed: AtomicBool::new(false),
            deliver: Box::new(deliver),
            colors,
            max_texture: settings.max_texture,
            make: settings.make,
        });
        let mut threads = Vec::with_capacity(settings.threads);
        for n in 0..settings.threads {
            let inner = inner.clone();
            let handle = std::thread::Builder::new()
                .name(format!("conrod-thumb-{n}"))
                .spawn(move || work(inner))
                .expect("a thumbnail thread");
            threads.push(handle);
        }
        Arc::new(ThumbService {
            inner,
            threads: Mutex::new(threads),
        })
    }

    /// Ask for frame `id`'s picture at `px` on its long edge.
    ///
    /// `priority` is [`VISIBLE`], [`MARGIN`] or [`PREFETCH`] (and is
    /// clamped to the last); `generation` is the caller's scroll epoch.
    pub fn request(&self, id: i64, path: PathBuf, px: u32, priority: u8, generation: u64) {
        let key = Key::new(id, px);
        if self.inner.is_stale(generation) {
            return;
        }
        // The lock is released before the delivery: a caller that asks
        // again from its own closure must not find the cache held.
        let cached = lock(&self.inner.lru).get(key);
        if let Some(picture) = cached {
            (self.inner.deliver)(ThumbEvent::Ready {
                id,
                px,
                generation,
                picture,
                cached: true,
                pending: Pending::none(),
            });
            return;
        }
        if lock(&self.inner.queues).request(key, path, priority, generation) {
            self.inner.wake.notify_one();
        }
    }

    /// Cancel every request made in an older generation: queued ones are
    /// dropped now, running ones are dropped when their decode finishes.
    pub fn cancel_below(&self, generation: u64) {
        let mut queues = lock(&self.inner.queues);
        queues.cancel_below(generation);
        self.inner.floor.fetch_max(generation, Ordering::Release);
    }

    /// The bytes of decoded pictures held.
    pub fn cached_bytes(&self) -> usize {
        lock(&self.inner.lru).bytes()
    }
}

impl ThumbService {
    /// Close the queues and wake the decoders, without joining them.
    fn close(&self) {
        {
            // Under the queue's lock: a decoder about to wait has seen it, or
            // will be woken by it.
            let _queues = lock(&self.inner.queues);
            self.inner.closed.store(true, Ordering::Relaxed);
        }
        self.inner.wake.notify_all();
    }

    /// Close and join the decoders. The window's teardown calls this; a
    /// drop (a controller may sit in a thread-local) only closes.
    pub fn shutdown(&self) {
        self.close();
        for thread in std::mem::take(&mut *lock(&self.threads)) {
            let _ = thread.join();
        }
    }
}

impl Drop for ThumbService {
    fn drop(&mut self) {
        // Close only, never join: a drop must not join a thread that may
        // already be gone (see `Warmer`).
        self.close();
        drop(std::mem::take(&mut *lock(&self.threads)));
    }
}

/// One decoder's loop: take the most urgent job, decode it, hand it over.
fn work(inner: Arc<Inner>) {
    loop {
        let job = {
            let mut queues = lock(&inner.queues);
            loop {
                if inner.closed.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(job) = queues.pop() {
                    break job;
                }
                queues = inner.wake.wait(queues).unwrap_or_else(|e| e.into_inner());
            }
        };
        let key = job.key;
        // One that landed just as it was asked for again may be here.
        let made = lock(&inner.lru).get(key);
        let made = made.map_or_else(|| inner.decode(&job), Ok);
        if let Ok(picture) = &made {
            lock(&inner.lru).put(key, picture.clone());
        }
        // The wall may have moved on while the decode ran.
        let Some(generation) = lock(&inner.queues).finish(key) else {
            continue;
        };
        let (id, px, pending) = (key.id, key.px, job.pending);
        (inner.deliver)(match made {
            Ok(picture) => ThumbEvent::Ready {
                id,
                px,
                generation,
                picture,
                cached: false,
                pending,
            },
            Err(error) => ThumbEvent::Failed {
                id,
                px,
                generation,
                error,
                pending,
            },
        });
    }
}

/// A mutex's contents, past a poisoned lock: a decoder that panicked leaves
/// no half-written picture behind, only a count it never released.
fn lock<T>(mutex: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::color::monitor::MonitorProfile;
    use crate::images::test_serial;
    use std::path::Path;
    use std::sync::mpsc;
    use std::sync::mpsc::{Receiver, Sender};

    /// A flat-coloured JPEG, so a decode is real and its result checkable.
    fn jpeg(dir: &Path, name: &str) -> PathBuf {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join(name);
        let image = image::RgbImage::from_pixel(160, 120, image::Rgb([200, 30, 40]));
        image
            .save_with_format(&path, image::ImageFormat::Jpeg)
            .expect("the test JPEG writes");
        path
    }

    fn settings(threads: usize) -> ThumbSettings {
        ThumbSettings {
            threads,
            budget: 8 << 20,
            max_texture: 16384,
            ..ThumbSettings::default()
        }
    }

    fn colors() -> Arc<ColorState> {
        Arc::new(ColorState::new(MonitorProfile::srgb()))
    }

    /// A gate the delivery closure holds a decoder at, so the queue can be
    /// filled in a known order while nothing is popped. `entered` says the
    /// decoder has reached a delivery. Dropping a clone releases the gate,
    /// so a panicking test never leaves a decoder blocked on join.
    #[derive(Clone)]
    struct Gate {
        open: Arc<(Mutex<bool>, Condvar)>,
        entered: Sender<()>,
    }

    impl Gate {
        fn new() -> (Gate, Receiver<()>) {
            let (entered, reached) = mpsc::channel();
            (
                Gate {
                    open: Arc::new((Mutex::new(false), Condvar::new())),
                    entered,
                },
                reached,
            )
        }

        fn hold(&self) {
            let _ = self.entered.send(());
            let (lock, wake) = &*self.open;
            let mut open = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !*open {
                open = wake.wait(open).unwrap_or_else(|e| e.into_inner());
            }
        }

        fn release(&self) {
            let (lock, wake) = &*self.open;
            *lock.lock().unwrap_or_else(|e| e.into_inner()) = true;
            wake.notify_all();
        }
    }

    impl Drop for Gate {
        fn drop(&mut self) {
            self.release();
        }
    }

    #[test]
    fn the_generation_floor_cancels_queued_and_running_requests() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-thumbs-gen-{}", std::process::id()));
        let one = jpeg(&dir, "one.jpg");
        let two = jpeg(&dir, "two.jpg");
        let three = jpeg(&dir, "three.jpg");
        let (tx, rx) = mpsc::channel();
        let (gate, entered) = Gate::new();
        // One decoder, and its delivery holds it, so the rest of the queue
        // is under the test's hand when it cancels.
        let set = gate.clone();
        let service = ThumbService::new(settings(1), colors(), move |event| {
            set.hold();
            let _ = tx.send(event);
        });

        service.request(1, one, 160, VISIBLE, 1);
        entered
            .recv_timeout(Duration::from_secs(5))
            .expect("the decoder reaches the delivery");
        // Frame 1 has passed the stale check and is held at its delivery;
        // everything queued from here waits behind it.
        service.request(2, two, 160, VISIBLE, 1);
        service.request(3, three.clone(), 160, VISIBLE, 1);
        service.cancel_below(2);
        gate.release();

        match rx
            .recv_timeout(Duration::from_secs(5))
            .expect("frame 1 lands")
        {
            ThumbEvent::Ready { id, generation, .. } => {
                assert_eq!((id, generation), (1, 1), "frame 1 was already delivered");
            }
            ThumbEvent::Failed { error, .. } => panic!("{error}"),
        }

        // Frame 2 was queued in the cancelled generation and must not land.
        // Frame 3 was too, so asking for it again in generation 2 decodes
        // it afresh rather than finding a stale in-flight mark.
        service.request(3, three, 160, VISIBLE, 2);
        let mut seen = Vec::new();
        while let Ok(event) = rx.recv_timeout(Duration::from_millis(700)) {
            match event {
                ThumbEvent::Ready { id, generation, .. } => seen.push((id, generation)),
                ThumbEvent::Failed { id, generation, .. } => seen.push((id, generation)),
            }
        }
        assert_eq!(seen, vec![(3, 2)], "only the new generation lands");
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_most_urgent_priority_is_decoded_first() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-thumbs-prio-{}", std::process::id()));
        let first = jpeg(&dir, "first.jpg");
        let background = jpeg(&dir, "background.jpg");
        let urgent = jpeg(&dir, "urgent.jpg");
        let (tx, rx) = mpsc::channel();
        let (gate, entered) = Gate::new();
        let set = gate.clone();
        let service = ThumbService::new(settings(1), colors(), move |event| {
            set.hold();
            let _ = tx.send(event);
        });

        // Frame 1 holds the decoder; then a prefetch and a visible row wait
        // behind it, the prefetch queued first.
        service.request(1, first, 160, VISIBLE, 0);
        entered
            .recv_timeout(Duration::from_secs(5))
            .expect("the decoder reaches the first delivery");
        service.request(2, background, 160, PREFETCH, 0);
        service.request(3, urgent, 160, VISIBLE, 0);
        gate.release();

        let mut ids = Vec::new();
        for _ in 0..3 {
            match rx.recv_timeout(Duration::from_secs(5)).expect("all land") {
                ThumbEvent::Ready { id, .. } => ids.push(id),
                ThumbEvent::Failed { id, error, .. } => panic!("frame {id}: {error}"),
            }
        }
        assert_eq!(ids, vec![1, 3, 2], "visible before prefetch");
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_repeat_ask_waits_for_the_one_in_hand_and_a_hit_comes_from_the_cache() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-thumbs-hit-{}", std::process::id()));
        let path = jpeg(&dir, "frame.jpg");
        let (tx, rx) = mpsc::channel();
        let (gate, entered) = Gate::new();
        let set = gate.clone();
        let service = ThumbService::new(settings(1), colors(), move |event| {
            set.hold();
            let _ = tx.send(event);
        });

        // Three asks for one file while nothing can be delivered: one decode.
        service.request(7, path.clone(), 160, VISIBLE, 0);
        service.request(7, path.clone(), 160, MARGIN, 0);
        service.request(7, path.clone(), 160, PREFETCH, 0);
        entered
            .recv_timeout(Duration::from_secs(5))
            .expect("a decode");
        gate.release();
        match rx.recv_timeout(Duration::from_secs(5)).expect("lands") {
            ThumbEvent::Ready {
                picture, cached, ..
            } => {
                assert!(!cached);
                assert_eq!((picture.width, picture.height), (160, 120));
                assert_eq!(picture.bytes(), 160 * 120 * 4);
            }
            ThumbEvent::Failed { error, .. } => panic!("{error}"),
        }
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "a second ask for one in hand is dropped"
        );

        // Once it is cached the same request is answered on this thread.
        service.request(7, path, 160, VISIBLE, 0);
        match rx.recv_timeout(Duration::from_secs(1)).expect("hit") {
            ThumbEvent::Ready {
                cached, picture, ..
            } => {
                assert!(cached);
                assert_eq!(picture.bytes(), 160 * 120 * 4);
            }
            ThumbEvent::Failed { error, .. } => panic!("{error}"),
        }
        assert!(service.cached_bytes() >= 160 * 120 * 4);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_file_fails_with_its_path_and_releases_the_ticket() {
        let _serial = test_serial();
        let before = crate::images::pending();
        let (tx, rx) = mpsc::channel();
        let service = ThumbService::new(settings(1), colors(), move |event| {
            let _ = tx.send(event);
        });
        service.request(
            9,
            PathBuf::from("/nonexistent/conrod/frame.jpg"),
            320,
            VISIBLE,
            0,
        );
        match rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a failure lands")
        {
            ThumbEvent::Failed {
                id, error, pending, ..
            } => {
                assert_eq!(id, 9);
                assert!(error.contains("frame.jpg"), "{error}");
                assert_eq!(
                    crate::images::pending(),
                    before + 1,
                    "counted until the event is dropped"
                );
                drop(pending);
                assert_eq!(crate::images::pending(), before, "and released after");
            }
            ThumbEvent::Ready { .. } => panic!("a missing file decoded"),
        }
        drop(service);
    }

    #[test]
    fn one_asked_for_again_while_it_is_made_lands_when_it_is_made() {
        let _serial = test_serial();
        let mut queues = Queues::new();
        let (one, two) = (Key::new(1, 160), Key::new(2, 160));
        assert!(queues.request(one, "1.jpg".into(), VISIBLE, 1));
        assert!(queues.request(two, "2.jpg".into(), VISIBLE, 1));
        assert_eq!(queues.pop().map(|job| job.key), Some(one));
        // The wall moves a little, and wants both still.
        assert!(!queues.request(one, "1.jpg".into(), VISIBLE, 2));
        assert!(!queues.request(two, "2.jpg".into(), VISIBLE, 2));
        queues.cancel_below(2);
        assert_eq!(
            queues.finish(one),
            Some(2),
            "it does not wait behind the other"
        );
        assert_eq!(queues.pop().map(|job| job.key), Some(two));
        // It moves on, and wants neither.
        queues.cancel_below(3);
        assert_eq!(queues.finish(two), None);
        assert!(queues.pop().is_none());
        assert!(
            queues.request(two, "2.jpg".into(), VISIBLE, 3),
            "it can come back"
        );
    }

    #[test]
    fn a_stale_generation_is_refused_before_it_is_queued() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-thumbs-stale-{}", std::process::id()));
        let path = jpeg(&dir, "frame.jpg");
        let (tx, rx) = mpsc::channel();
        let service = ThumbService::new(settings(2), colors(), move |event| {
            let _ = tx.send(event);
        });
        service.cancel_below(5);
        service.request(1, path, 160, VISIBLE, 4);
        assert!(
            rx.recv_timeout(Duration::from_millis(300)).is_err(),
            "a request under the floor never starts"
        );
        assert_eq!(service.cached_bytes(), 0);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
