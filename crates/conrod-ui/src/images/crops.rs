//! The subject crops: `crop-{id}.jpg`, square, decoded for the inspector,
//! the identify panels and the detections table.
//!
//! A crop is at most a few hundred pixels and comes from a file the engine
//! already cut, so the pool is smaller than the thumbnails' and caches
//! every crop it has decoded: a detections table revisited is a cache hit
//! and nothing else. [`CropService::request`] names the detection the crop
//! belongs to, not the frame, so two detections in one frame are two
//! entries.
//!
//! Delivery runs on the decoder thread for the same reason the thumbnails'
//! does: the event carries a `Send` [`Picture`] and a [`Pending`] ticket,
//! and the caller builds the `slint::Image` on the event loop.

use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};

use crate::color::ColorState;

use super::{
    default_threads, prepare, prepare_fit, read, Key, Lru, Pending, Picture, BUDGET, MAX_TEXTURE,
};

/// What a crop request finished with.
#[derive(Debug)]
pub enum CropEvent {
    /// The crop, `px` on its long edge.
    Ready {
        /// The detection the crop belongs to.
        det_id: i64,
        /// The long edge asked for.
        px: u32,
        /// Three bytes a pixel.
        picture: Arc<Picture>,
        /// True for a crop the cache already held.
        cached: bool,
        /// The decode's count in [`super::PENDING`]; `Pending::none` on a
        /// cache hit.
        pending: Pending,
    },
    /// The file could not be read or decoded.
    Failed {
        /// The detection the crop belongs to.
        det_id: i64,
        /// The long edge asked for.
        px: u32,
        /// What went wrong, with the path.
        error: String,
        /// The decode's count in [`super::PENDING`].
        pending: Pending,
    },
}

/// How many decoders, how much memory, what texture limit.
#[derive(Debug, Clone, Copy)]
pub struct CropSettings {
    /// Decoder threads: a quarter of the machine, one to four.
    pub threads: usize,
    /// Bytes of decoded crops kept.
    pub budget: usize,
    /// The device's largest texture; a bigger crop is reduced.
    pub max_texture: u32,
}

impl Default for CropSettings {
    fn default() -> Self {
        Self {
            threads: crop_threads(),
            budget: BUDGET,
            max_texture: MAX_TEXTURE,
        }
    }
}

/// How many threads cut crops: half the thumbnail pool's, as they are small
/// and the grid wants the cores.
pub fn crop_threads() -> usize {
    (default_threads() / 2).clamp(1, 4)
}

struct Job {
    key: Key,
    path: PathBuf,
    pending: Pending,
}

struct Inner {
    /// The jobs waiting, first in first out.
    queue: Mutex<VecDeque<Job>>,
    wake: Condvar,
    lru: Mutex<Lru>,
    inflight: Mutex<Vec<Key>>,
    closed: AtomicBool,
    deliver: Box<dyn Fn(CropEvent) + Send + Sync>,
    colors: Arc<ColorState>,
    max_texture: u32,
}

/// The crop decoders.
pub struct CropService {
    inner: Arc<Inner>,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
}

impl CropService {
    /// Start `settings.threads` decoders; `deliver` is called on those
    /// threads for everything that lands, fails or is served from the cache.
    pub fn new(
        settings: CropSettings,
        colors: Arc<ColorState>,
        deliver: impl Fn(CropEvent) + Send + Sync + 'static,
    ) -> Arc<CropService> {
        let inner = Arc::new(Inner {
            queue: Mutex::new(VecDeque::new()),
            wake: Condvar::new(),
            lru: Mutex::new(Lru::new(settings.budget)),
            inflight: Mutex::new(Vec::new()),
            closed: AtomicBool::new(false),
            deliver: Box::new(deliver),
            colors,
            max_texture: settings.max_texture,
        });
        let mut threads = Vec::with_capacity(settings.threads);
        for n in 0..settings.threads {
            let inner = inner.clone();
            let handle = std::thread::Builder::new()
                .name(format!("conrod-crop-{n}"))
                .spawn(move || work(inner))
                .expect("a crop thread");
            threads.push(handle);
        }
        Arc::new(CropService {
            inner,
            threads: Mutex::new(threads),
        })
    }

    /// Ask for detection `det_id`'s crop at `px` on its long edge.
    pub fn request(&self, det_id: i64, path: PathBuf, px: u32) {
        let key = Key::new(det_id, px);
        // The lock is released before the delivery: a caller that asks
        // again from its own closure must not find the cache held.
        let cached = lock(&self.inner.lru).get(key);
        if let Some(picture) = cached {
            (self.inner.deliver)(CropEvent::Ready {
                det_id,
                px,
                picture,
                cached: true,
                pending: Pending::none(),
            });
            return;
        }
        if lock(&self.inner.inflight).contains(&key) {
            return;
        }
        lock(&self.inner.inflight).push(key);
        let job = Job {
            key,
            path,
            pending: Pending::new(),
        };
        lock(&self.inner.queue).push_back(job);
        self.inner.wake.notify_one();
    }

    /// The bytes of decoded crops held.
    pub fn cached_bytes(&self) -> usize {
        lock(&self.inner.lru).bytes()
    }
}

impl CropService {
    /// Close the queue and wake the decoders, without joining them.
    fn close(&self) {
        {
            // Under the queue's lock: a decoder about to wait has seen it, or
            // will be woken by it.
            let _queue = lock(&self.inner.queue);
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

impl Drop for CropService {
    fn drop(&mut self) {
        // Close only, never join (see `Warmer`).
        self.close();
        drop(std::mem::take(&mut *lock(&self.threads)));
    }
}

fn work(inner: Arc<Inner>) {
    loop {
        let job = {
            let mut queue = lock(&inner.queue);
            loop {
                if inner.closed.load(Ordering::Relaxed) {
                    return;
                }
                if let Some(job) = queue.pop_front() {
                    break job;
                }
                queue = inner.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
        };
        let key = job.key;
        let done = read(&job.path).and_then(|bytes| {
            let target = inner.colors.target();
            match key.px {
                0 => prepare(&bytes, None, &target, inner.max_texture),
                px => prepare_fit(&bytes, px, &target, inner.max_texture),
            }
        });
        lock(&inner.inflight).retain(|k| *k != key);
        match done {
            Ok(picture) => {
                let picture = Arc::new(picture);
                lock(&inner.lru).put(key, picture.clone());
                (inner.deliver)(CropEvent::Ready {
                    det_id: key.id,
                    px: key.px,
                    picture,
                    cached: false,
                    pending: job.pending,
                });
            }
            Err(error) => {
                (inner.deliver)(CropEvent::Failed {
                    det_id: key.id,
                    px: key.px,
                    error,
                    pending: job.pending,
                });
            }
        }
    }
}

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
    use std::time::Duration;

    fn crop_jpeg(dir: &Path, name: &str) -> PathBuf {
        let _ = std::fs::create_dir_all(dir);
        let path = dir.join(name);
        image::RgbImage::from_pixel(120, 120, image::Rgb([40, 180, 90]))
            .save_with_format(&path, image::ImageFormat::Jpeg)
            .expect("the test crop writes");
        path
    }

    fn colors() -> Arc<ColorState> {
        Arc::new(ColorState::new(MonitorProfile::srgb()))
    }

    fn settings(threads: usize) -> CropSettings {
        CropSettings {
            threads,
            budget: 4 << 20,
            max_texture: 16384,
        }
    }

    #[test]
    fn a_crop_lands_and_the_second_ask_is_a_cache_hit() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-crops-{}", std::process::id()));
        let path = crop_jpeg(&dir, "crop-1.jpg");
        let (tx, rx) = mpsc::channel();
        let service = CropService::new(settings(1), colors(), move |event| {
            let _ = tx.send(event);
        });
        service.request(11, path.clone(), 120);
        match rx.recv_timeout(Duration::from_secs(5)).expect("lands") {
            CropEvent::Ready {
                det_id,
                picture,
                cached,
                pending,
                ..
            } => {
                assert_eq!(det_id, 11);
                assert!(!cached);
                assert_eq!((picture.width, picture.height), (120, 120));
                drop(pending);
            }
            CropEvent::Failed { error, .. } => panic!("{error}"),
        }
        service.request(11, path, 120);
        match rx.recv_timeout(Duration::from_secs(1)).expect("hit") {
            CropEvent::Ready { cached, .. } => assert!(cached),
            CropEvent::Failed { error, .. } => panic!("{error}"),
        }
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_missing_crop_fails_with_its_path() {
        let _serial = test_serial();
        let before = crate::images::pending();
        let (tx, rx) = mpsc::channel();
        let service = CropService::new(settings(1), colors(), move |event| {
            let _ = tx.send(event);
        });
        service.request(12, PathBuf::from("/nonexistent/conrod/crop.jpg"), 600);
        match rx
            .recv_timeout(Duration::from_secs(5))
            .expect("a failure lands")
        {
            CropEvent::Failed {
                det_id,
                error,
                pending,
                ..
            } => {
                assert_eq!(det_id, 12);
                assert!(error.contains("crop.jpg"), "{error}");
                assert_eq!(crate::images::pending(), before + 1);
                drop(pending);
                assert_eq!(crate::images::pending(), before);
            }
            CropEvent::Ready { .. } => panic!("a missing crop decoded"),
        }
        drop(service);
    }

    #[test]
    fn two_detections_in_one_frame_are_two_entries() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-crops-two-{}", std::process::id()));
        let path = crop_jpeg(&dir, "crop.jpg");
        let (tx, rx) = mpsc::channel();
        let service = CropService::new(settings(2), colors(), move |event| {
            let _ = tx.send(event);
        });
        service.request(20, path.clone(), 300);
        service.request(21, path, 300);
        let mut ids = Vec::new();
        for _ in 0..2 {
            match rx.recv_timeout(Duration::from_secs(5)).expect("both land") {
                CropEvent::Ready { det_id, .. } => ids.push(det_id),
                CropEvent::Failed { error, .. } => panic!("{error}"),
            }
        }
        ids.sort_unstable();
        assert_eq!(ids, vec![20, 21]);
        // The 120 px source is not upscaled to the 300 px asked for.
        assert!(service.cached_bytes() >= 2 * 120 * 120 * 3);
        drop(service);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
