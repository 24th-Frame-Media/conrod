//! Pictures of whole photos and of subjects cut out of them, decoded off the
//! window's thread and held only while something shows them.
//!
//! The Scan page's wall and its list of steps share one [`Pictures`], so a photo
//! a worker has in hand is there already when its result goes up. A sheet with a
//! long list has a [`ListPictures`].

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use slint::{Image, Timer, TimerMode};

use crate::color::monitor::MonitorProfile;
use crate::color::ColorState;
use crate::images::crops::{CropEvent, CropService, CropSettings};
use crate::images::thumbs::{ThumbEvent, ThumbService, ThumbSettings, VISIBLE};

/// The long edges asked for: the photos' small pictures are no larger, and a
/// subject across a tile is about this wide on a large screen.
const PHOTO_PX: u32 = 480;
const CROP_PX: u32 = 640;
/// Decoder threads of each kind, and what each keeps of what it decoded. The
/// scan needs the processor more than its page does.
const THREADS: usize = 2;
const BUDGET: usize = 48 << 20;
/// A file that could not be read may still be on its way to the disk.
const TRIES: u32 = 3;
const AGAIN: Duration = Duration::from_millis(700);
/// How often a list looks for the pictures that are on their way to it.
const DRAIN: Duration = Duration::from_millis(40);

/// One picture, by the row it belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Pic {
    Photo(i64),
    Crop(i64),
}

enum Held {
    Asked { tries: u32 },
    Here(Image),
    Missing { tries: u32, at: Instant },
}

enum Landed {
    Photo(ThumbEvent),
    Crop(CropEvent),
}

struct Decoders {
    photos: Arc<ThumbService>,
    crops: Arc<CropService>,
}

pub struct Pictures {
    /// Started by the first picture asked for: most sessions never scan.
    decoders: OnceCell<Decoders>,
    send: Sender<Landed>,
    landed: Receiver<Landed>,
    held: RefCell<HashMap<Pic, Held>>,
}

impl Default for Pictures {
    fn default() -> Self {
        let (send, landed) = unbounded();
        Pictures {
            decoders: OnceCell::new(),
            send,
            landed,
            held: RefCell::new(HashMap::new()),
        }
    }
}

impl Pictures {
    fn decoders(&self) -> &Decoders {
        self.decoders.get_or_init(|| {
            let colors = Arc::new(ColorState::new(MonitorProfile::srgb()));
            let photos = self.send.clone();
            let crops = self.send.clone();
            Decoders {
                photos: ThumbService::new(
                    ThumbSettings {
                        threads: THREADS,
                        budget: BUDGET,
                        ..ThumbSettings::default()
                    },
                    colors.clone(),
                    move |event| {
                        let _ = photos.send(Landed::Photo(event));
                    },
                ),
                crops: CropService::new(
                    CropSettings {
                        threads: THREADS,
                        budget: BUDGET,
                        ..CropSettings::default()
                    },
                    colors,
                    move |event| {
                        let _ = crops.send(Landed::Crop(event));
                    },
                ),
            }
        })
    }

    /// Ask for a picture that is not here yet.
    pub fn want(&self, pic: Pic, path: &Path) {
        let tries = match self.held.borrow().get(&pic) {
            None => 1,
            Some(Held::Missing { tries, at }) if *tries < TRIES && at.elapsed() >= AGAIN => {
                tries + 1
            }
            Some(_) => return,
        };
        self.held.borrow_mut().insert(pic, Held::Asked { tries });
        let path = PathBuf::from(path);
        match pic {
            Pic::Photo(id) => self
                .decoders()
                .photos
                .request(id, path, PHOTO_PX, VISIBLE, 0),
            Pic::Crop(id) => self.decoders().crops.request(id, path, CROP_PX),
        }
    }

    /// Take in what the decoders finished. Returns whether a picture came.
    pub fn drain(&self) -> bool {
        let mut came = false;
        while let Ok(landed) = self.landed.try_recv() {
            let (pic, image, pending) = match landed {
                Landed::Photo(ThumbEvent::Ready {
                    id,
                    picture,
                    pending,
                    ..
                }) => (Pic::Photo(id), Some(picture), pending),
                Landed::Photo(ThumbEvent::Failed { id, pending, .. }) => {
                    (Pic::Photo(id), None, pending)
                }
                Landed::Crop(CropEvent::Ready {
                    det_id,
                    picture,
                    pending,
                    ..
                }) => (Pic::Crop(det_id), Some(picture), pending),
                Landed::Crop(CropEvent::Failed {
                    det_id, pending, ..
                }) => (Pic::Crop(det_id), None, pending),
            };
            let mut held = self.held.borrow_mut();
            // One nobody waits for any more is let go.
            if let Some(slot) = held.get_mut(&pic) {
                let tries = match slot {
                    Held::Asked { tries } | Held::Missing { tries, .. } => *tries,
                    Held::Here(_) => 0,
                };
                *slot = match image {
                    Some(picture) => {
                        came = true;
                        Held::Here(picture.to_image())
                    }
                    None => Held::Missing {
                        tries,
                        at: Instant::now(),
                    },
                };
            }
            drop(pending);
        }
        came
    }

    pub fn get(&self, pic: Pic) -> Option<Image> {
        match self.held.borrow().get(&pic) {
            Some(Held::Here(image)) => Some(image.clone()),
            _ => None,
        }
    }

    /// The file is not there and is not coming.
    pub fn given_up(&self, pic: Pic) -> bool {
        matches!(self.held.borrow().get(&pic), Some(Held::Missing { tries, .. }) if *tries >= TRIES)
    }

    /// Let go of every picture that nothing on the page shows or waits for.
    pub fn keep(&self, used: &HashSet<Pic>) {
        self.held.borrow_mut().retain(|pic, _| used.contains(pic));
    }
}

/// The pictures of a long list. The rows in view have theirs, and no others.
#[derive(Default)]
pub struct ListPictures {
    pictures: Pictures,
    view: RefCell<Range<usize>>,
    drain: Timer,
}

impl ListPictures {
    pub fn get(&self, pic: Pic) -> Option<Image> {
        self.pictures.get(pic)
    }

    /// Give the rows of `view` their pictures, and take them from all others.
    /// `files` names what a row shows: its picture, or the next one where the
    /// file of that is not there. `put` hands a row what it has now. While some
    /// are on their way `again` is called, which is to look once more.
    pub fn look(
        &self,
        view: Range<usize>,
        files: impl Fn(usize) -> Vec<(Pic, PathBuf)>,
        put: impl Fn(usize, Option<Image>),
        again: fn(),
    ) {
        self.pictures.drain();
        let mut used = HashSet::new();
        let mut coming = false;
        for at in view.clone() {
            let files = files(at);
            used.extend(files.iter().map(|(pic, _)| *pic));
            let next = files.iter().find(|(pic, _)| !self.pictures.given_up(*pic));
            let picture = next.and_then(|(pic, file)| {
                self.pictures.want(*pic, file);
                self.pictures.get(*pic)
            });
            coming |= next.is_some() && picture.is_none();
            put(at, picture);
        }
        for at in self.view.replace(view.clone()) {
            if !view.contains(&at) {
                put(at, None);
            }
        }
        self.pictures.keep(&used);
        if !coming {
            self.drain.stop();
        } else if !self.drain.running() {
            self.drain.start(TimerMode::Repeated, DRAIN, again);
        }
    }

    /// The list is gone: wait for nothing, and hold nothing.
    pub fn rest(&self) {
        self.drain.stop();
        self.view.replace(0..0);
        self.pictures.keep(&HashSet::new());
    }

    /// Whether pictures are on their way.
    #[cfg(test)]
    pub fn waiting(&self) -> bool {
        self.drain.running()
    }
}

/// Shared retry bookkeeping for the thumbnail and crop queues across the
/// review and library controllers: attempt counts and next-retry timestamps.
#[derive(Default)]
pub(super) struct RetryQueue {
    tries: RefCell<HashMap<i64, u32>>,
    retry_at: RefCell<HashMap<i64, Instant>>,
}

impl RetryQueue {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&self) {
        self.tries.borrow_mut().clear();
        self.retry_at.borrow_mut().clear();
    }

    /// Remove and return every id whose retry time has arrived.
    pub fn take_due(&self, now: Instant) -> Vec<i64> {
        let due: Vec<i64> = self
            .retry_at
            .borrow()
            .iter()
            .filter(|(_, at)| **at <= now)
            .map(|(id, _)| *id)
            .collect();
        if !due.is_empty() {
            let mut retry_at = self.retry_at.borrow_mut();
            for id in &due {
                retry_at.remove(id);
            }
        }
        due
    }

    pub fn succeeded(&self, id: i64) {
        self.tries.borrow_mut().remove(&id);
        self.retry_at.borrow_mut().remove(&id);
    }

    pub fn clear_tries(&self, id: i64) {
        self.tries.borrow_mut().remove(&id);
    }

    /// Count one failure for `id`. When `tries < max_tries`, schedules a retry
    /// after `delay` and returns `true`; otherwise returns `false`.
    pub fn fail(&self, id: i64, max_tries: u32, delay: Duration) -> bool {
        let tries = {
            let mut tries = self.tries.borrow_mut();
            let count = tries.entry(id).or_insert(0);
            *count += 1;
            *count
        };
        if tries < max_tries {
            self.schedule(id, delay);
            true
        } else {
            false
        }
    }

    pub fn schedule(&self, id: i64, delay: Duration) {
        self.retry_at
            .borrow_mut()
            .insert(id, Instant::now() + delay);
    }

    #[cfg(test)]
    pub fn is_waiting(&self, id: i64) -> bool {
        self.retry_at.borrow().contains_key(&id)
    }

    #[cfg(test)]
    pub fn set_tries(&self, id: i64, count: u32) {
        self.tries.borrow_mut().insert(id, count);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::images::test_serial;

    fn wait(pictures: &Pictures, done: impl Fn() -> bool) {
        let until = Instant::now() + Duration::from_secs(20);
        while !done() {
            assert!(Instant::now() < until, "the decoders never answered");
            pictures.drain();
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn a_picture_is_asked_for_once_and_kept_while_it_is_shown() {
        let _serial = test_serial();
        let dir = std::env::temp_dir().join(format!("conrod-scan-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("crop-3.jpg");
        image::RgbImage::from_pixel(1300, 500, image::Rgb([40, 180, 90]))
            .save_with_format(&file, image::ImageFormat::Jpeg)
            .unwrap();
        let pictures = Pictures::default();
        let (photo, crop) = (Pic::Photo(3), Pic::Crop(3));
        assert!(pictures.get(crop).is_none());
        pictures.want(crop, &file);
        pictures.want(photo, &file);
        wait(&pictures, || {
            pictures.get(crop).is_some() && pictures.get(photo).is_some()
        });
        let size = pictures.get(crop).unwrap().size();
        assert_eq!(
            (size.width, size.height),
            (CROP_PX, 246),
            "the subject's own shape"
        );
        pictures.keep(&HashSet::from([crop]));
        assert!(pictures.get(photo).is_none(), "nothing shows it");
        assert!(pictures.get(crop).is_some());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_list_has_the_pictures_in_view_and_no_others() {
        let _serial = test_serial();
        crate::testing::backend();
        let dir = std::env::temp_dir().join(format!("conrod-list-pictures-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("photo.jpg");
        image::RgbImage::from_pixel(90, 60, image::Rgb([40, 180, 90]))
            .save_with_format(&file, image::ImageFormat::Jpeg)
            .unwrap();
        let list = ListPictures::default();
        let has = RefCell::new([false; 9]);
        let look = |view: Range<usize>| {
            list.look(
                view,
                // The fifth has no close-up: its photo stands in for it.
                |at| match at {
                    4 => vec![
                        (Pic::Crop(4), dir.join("gone.jpg")),
                        (Pic::Photo(4), file.clone()),
                    ],
                    at => vec![(Pic::Photo(at as i64), file.clone())],
                },
                |at, picture| has.borrow_mut()[at] = picture.is_some(),
                || {},
            );
        };
        let until = |view: Range<usize>| {
            let end = Instant::now() + Duration::from_secs(20);
            while !view.clone().all(|at| has.borrow()[at]) {
                assert!(Instant::now() < end, "no pictures for {view:?}");
                std::thread::sleep(Duration::from_millis(5));
                look(view.clone());
            }
        };
        look(0..5);
        assert!(list.waiting());
        until(0..5);
        assert!(!list.waiting(), "all of them are here");
        until(3..8);
        assert_eq!(
            *has.borrow(),
            [false, false, false, true, true, true, true, true, false]
        );
        assert!(list.get(Pic::Photo(0)).is_none(), "let go of");
        look(0..0);
        assert_eq!(*has.borrow(), [false; 9]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_file_that_never_comes_is_given_up() {
        let _serial = test_serial();
        let pictures = Pictures::default();
        let pic = Pic::Crop(9);
        let nowhere = Path::new("/nowhere/crop-9.jpg");
        for tries in 1..=TRIES {
            assert!(!pictures.given_up(pic));
            wait(&pictures, || {
                pictures.want(pic, nowhere);
                matches!(pictures.held.borrow().get(&pic), Some(Held::Missing { tries: at, .. }) if *at == tries)
            });
        }
        assert!(pictures.given_up(pic));
        assert!(pictures.get(pic).is_none());
    }
}
