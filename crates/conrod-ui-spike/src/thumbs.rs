//! Thumbnail and preview decoding, and the in-memory LRU of decoded
//! pictures.
//!
//! The pool is `(cores / 2).clamp(2, 8)` threads, overridable with
//! `CONROD_THUMB_THREADS`. A request names a row; the decoder reads the
//! JPEG once, takes its embedded ICC profile, scales it to the cell,
//! transforms it to sRGB and hands the bytes to the event loop. A row
//! whose result arrives after it has left the window is dropped there.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use image::imageops::FilterType;
use image::GenericImageView;

use crate::Spike;

/// A decoded picture: RGB, three bytes a pixel.
pub struct Decoded {
    pub w: u32,
    pub h: u32,
    pub rgb: Vec<u8>,
}

impl Decoded {
    pub fn bytes(&self) -> usize {
        self.rgb.len()
    }
}

/// The decoded pictures kept for back-scrolling: 256 MB of RGB, evicting
/// the least recently asked for first.
pub struct Lru {
    entries: HashMap<usize, Entry>,
    budget: usize,
    bytes: usize,
    tick: u64,
}

struct Entry {
    tick: u64,
    data: Arc<Decoded>,
}

impl Lru {
    pub fn new(budget: usize) -> Self {
        Self {
            entries: HashMap::new(),
            budget,
            bytes: 0,
            tick: 0,
        }
    }

    pub fn get(&mut self, row: usize) -> Option<Arc<Decoded>> {
        self.tick += 1;
        let tick = self.tick;
        let entry = self.entries.get_mut(&row)?;
        entry.tick = tick;
        Some(entry.data.clone())
    }

    pub fn put(&mut self, row: usize, data: Arc<Decoded>) {
        self.tick += 1;
        let tick = self.tick;
        let bytes = data.bytes();
        if let Some(old) = self.entries.insert(row, Entry { tick, data }) {
            self.bytes -= old.data.bytes();
        }
        self.bytes += bytes;
        while self.bytes > self.budget {
            let Some(&oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.tick)
                .map(|(row, _)| row)
            else {
                break;
            };
            if let Some(entry) = self.entries.remove(&oldest) {
                self.bytes -= entry.data.bytes();
            }
        }
    }

    #[cfg(test)]
    pub fn forget(&mut self, row: usize) {
        if let Some(entry) = self.entries.remove(&row) {
            self.bytes -= entry.data.bytes();
        }
    }

    pub fn bytes(&self) -> usize {
        self.bytes
    }
}

/// What the decodes took, gathered for the report.
#[derive(Default)]
pub struct Stats {
    /// Microseconds per thumbnail decode (JPEG decode + scale).
    pub decode_us: Mutex<Vec<u32>>,
    /// Microseconds per lcms2 transform.
    pub lcms_us: Mutex<Vec<u32>>,
    pub thumbs: AtomicU64,
    pub previews: AtomicU64,
    pub errors: Mutex<Vec<String>>,
}

impl Stats {
    fn record(&self, stats: &Sample) {
        self.decode_us.lock().unwrap().push(stats.decode_us);
        self.lcms_us.lock().unwrap().push(stats.lcms_us);
    }

    fn error(&self, error: String) {
        let mut errors = self.errors.lock().unwrap();
        if errors.len() < 16 {
            errors.push(error);
        }
    }

    pub fn p50(&self, values: &Mutex<Vec<u32>>) -> Option<f32> {
        percentile(values, 0.50)
    }

    pub fn p95(&self, values: &Mutex<Vec<u32>>) -> Option<f32> {
        percentile(values, 0.95)
    }
}

fn percentile(values: &Mutex<Vec<u32>>, at: f64) -> Option<f32> {
    let values = values.lock().unwrap();
    if values.is_empty() {
        return None;
    }
    let mut sorted = values.clone();
    sorted.sort_unstable();
    let index = ((sorted.len() as f64 - 1.0) * at).round() as usize;
    Some(sorted[index] as f32 / 1000.0)
}

struct Sample {
    decode_us: u32,
    lcms_us: u32,
}

struct Request {
    row: usize,
    path: PathBuf,
    px: u32,
}

/// The thumbnail decoders.
pub struct ThumbPool {
    request: Sender<Request>,
    _threads: Vec<std::thread::JoinHandle<()>>,
}

impl ThumbPool {
    /// Start `threads` decoders, each handing its results to `app`'s
    /// event loop.
    pub fn new(threads: usize, app: slint::Weak<Spike>, stats: Arc<Stats>) -> Self {
        let (request, requests): (Sender<Request>, Receiver<Request>) = unbounded();
        let mut handles = Vec::with_capacity(threads);
        for n in 0..threads {
            let requests = requests.clone();
            let app = app.clone();
            let stats = stats.clone();
            handles.push(
                std::thread::Builder::new()
                    .name(format!("thumbs-{n}"))
                    .spawn(move || {
                        while let Ok(job) = requests.recv() {
                            let row = job.row;
                            let result = decode_thumb(&job.path, job.px, &stats);
                            let app = app.clone();
                            match result {
                                Ok((decoded, sample)) => {
                                    stats.record(&sample);
                                    stats.thumbs.fetch_add(1, Ordering::Relaxed);
                                    let _ = app.upgrade_in_event_loop(move |app| {
                                        crate::thumb_landed(&app, row, Arc::new(decoded));
                                    });
                                }
                                Err(error) => {
                                    let at = job.path.display().to_string();
                                    stats.error(format!("{at}: {error}"));
                                    let _ = app.upgrade_in_event_loop(move |app| {
                                        crate::thumb_failed(&app, row);
                                    });
                                }
                            }
                        }
                    })
                    .expect("a thumbnail thread"),
            );
        }
        Self {
            request,
            _threads: handles,
        }
    }

    /// Ask for row `row`'s picture, made at `px` on its long edge.
    pub fn request(&self, row: usize, path: PathBuf, px: u32) {
        let _ = self.request.send(Request { row, path, px });
    }
}

/// Decode a thumbnail: the JPEG once, its ICC, a scale to `px`, and the
/// transform to sRGB.
fn decode_thumb(
    path: &std::path::Path,
    px: u32,
    stats: &Stats,
) -> Result<(Decoded, Sample), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    let icc = crate::color::read_jpeg_icc(&bytes);
    let started = Instant::now();
    let image = image::load_from_memory(&bytes)
        .map_err(|e| format!("decoding: {e}"))?
        .resize(px, px, FilterType::Triangle);
    let decode_us = started.elapsed().as_micros().min(u128::from(u32::MAX)) as u32;
    let (w, h) = image.dimensions();
    let mut rgb = image.into_rgb8().into_raw();
    let lcms = match crate::color::transform_to_srgb(&mut rgb, icc.as_deref()) {
        Ok(took) => took,
        Err(error) => {
            stats.error(format!("{}: {error}", path.display()));
            Duration::ZERO
        }
    };
    Ok((
        Decoded { w, h, rgb },
        Sample {
            decode_us,
            lcms_us: lcms.as_micros().min(u128::from(u32::MAX)) as u32,
        },
    ))
}

/// Decode a frame's full JPEG for the loupe on a thread of its own.
pub fn open_preview(
    app: slint::Weak<Spike>,
    row: usize,
    path: PathBuf,
    stats: Arc<Stats>,
    generation: u64,
) {
    std::thread::Builder::new()
        .name("preview".into())
        .spawn(move || {
            let decoded = std::fs::read(&path)
                .map_err(|e| e.to_string())
                .and_then(|bytes| {
                    let icc = crate::color::read_jpeg_icc(&bytes);
                    image::load_from_memory(&bytes)
                        .map_err(|e| format!("decoding: {e}"))
                        .map(|image| (image, icc))
                })
                .map(|(image, icc)| {
                    // Under the largest texture the spike asks for.
                    let image = if image.width().max(image.height()) > 8192 {
                        image.resize(8192, 8192, FilterType::Triangle)
                    } else {
                        image
                    };
                    let (w, h) = image.dimensions();
                    let mut rgb = image.into_rgb8().into_raw();
                    let result = crate::color::transform_to_srgb(&mut rgb, icc.as_deref());
                    stats.previews.fetch_add(1, Ordering::Relaxed);
                    match result {
                        Ok(took) => {
                            stats
                                .lcms_us
                                .lock()
                                .unwrap()
                                .push(took.as_micros().min(u128::from(u32::MAX)) as u32);
                            Decoded { w, h, rgb }
                        }
                        Err(error) => {
                            stats.error(format!("{}: {error}", path.display()));
                            Decoded { w, h, rgb }
                        }
                    }
                });
            match decoded {
                Ok(decoded) => {
                    let _ = app.upgrade_in_event_loop(move |app| {
                        crate::preview_landed(&app, row, Arc::new(decoded), generation);
                    });
                }
                Err(error) => {
                    stats.error(format!("{}: {error}", path.display()));
                    let _ = app.upgrade_in_event_loop(move |app| {
                        crate::preview_failed(&app, row, generation);
                    });
                }
            }
        })
        .expect("a preview thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decoded(bytes: usize) -> Arc<Decoded> {
        Arc::new(Decoded {
            w: 1,
            h: bytes as u32 / 3,
            rgb: vec![0; bytes],
        })
    }

    #[test]
    fn the_lru_evicts_the_least_recently_asked_for() {
        let mut lru = Lru::new(300);
        lru.put(1, decoded(100));
        lru.put(2, decoded(100));
        lru.put(3, decoded(100));
        assert_eq!(lru.bytes(), 300);
        // Row 1 asked for: row 2 becomes the oldest.
        assert!(lru.get(1).is_some());
        lru.put(4, decoded(100));
        assert!(lru.get(2).is_none(), "row 2 was the oldest");
        assert!(lru.get(1).is_some());
        assert!(lru.get(3).is_some());
        assert!(lru.get(4).is_some());
        // Replacing a row keeps the budget honest.
        lru.put(4, decoded(50));
        assert!(lru.bytes() <= 300);
        lru.forget(4);
        assert!(lru.get(4).is_none());
    }

    #[test]
    fn percentiles_of_the_samples() {
        let values = Mutex::new(vec![1000, 2000, 3000, 4000]);
        assert_eq!(percentile(&values, 0.50), Some(3.0));
        assert_eq!(percentile(&values, 0.95), Some(4.0));
        let empty = Mutex::new(Vec::new());
        assert_eq!(percentile(&empty, 0.5), None);
    }
}
