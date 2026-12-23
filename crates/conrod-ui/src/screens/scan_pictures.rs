//! The Scan page's pictures: whole photos and subjects cut out of them, decoded
//! off the window's thread and held only while a tile or a worker shows them.
//!
//! The wall and the list of steps share one [`Pictures`], so a photo a worker
//! has in hand is there already when its result goes up.

use std::cell::{OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use crossbeam_channel::{unbounded, Receiver, Sender};
use slint::Image;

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
            Pic::Photo(id) => self.decoders().photos.request(id, path, PHOTO_PX, VISIBLE, 0),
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
        assert_eq!((size.width, size.height), (CROP_PX, 246), "the subject's own shape");
        pictures.keep(&HashSet::from([crop]));
        assert!(pictures.get(photo).is_none(), "nothing shows it");
        assert!(pictures.get(crop).is_some());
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
