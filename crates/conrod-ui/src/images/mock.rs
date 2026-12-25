//! The `--mock` album's pictures.
//!
//! Every frame id gets its own colour and its own number drawn in big block
//! digits, so a grid of them reads like a shoot and two frames are never
//! mistaken for one another. Three sizes per frame:
//!
//! - `thumb-{id}.jpg`, 320 px wide, what the review grid and filmstrip show;
//! - `view-{id}.jpg`, 3000 × 2000, what the loupe opens;
//! - `crop-{id}.jpg`, 600 × 600, what the inspector and identify panels show.
//!
//! Writing 7000 full-size JPEGs takes a long time, so [`Library::new`] returns
//! at once and paints in the background in two passes: every 320 px thumbnail
//! first (a 7000-frame grid is complete within seconds), then the loupe views
//! and crops. Each pass spreads the frames over a few painter threads.

use std::path::PathBuf;
use std::sync::Arc;

use image::codecs::jpeg::JpegEncoder;
use image::{ImageResult, Rgb, RgbImage};

/// Width of the review-grid thumbnail, in pixels.
pub const THUMB_WIDTH: u32 = 320;
/// The loupe's preview, matching what the engine writes for a CR3 preview.
pub const VIEW_WIDTH: u32 = 3000;
/// Height of the loupe's preview.
pub const VIEW_HEIGHT: u32 = 2000;
/// Edge of the square subject crop.
pub const CROP_EDGE: u32 = 600;
/// How many threads paint the album at once: a quarter of the machine, so the
/// window keeps its cores.
const MAX_PAINTERS: usize = 4;

/// The album's three image sizes and where they live.
pub struct Library {
    dir: PathBuf,
}

impl Library {
    /// Make (or open) the image folder for `frames` ids from `first_id`, and
    /// paint them in the background.
    pub fn new(dir: PathBuf, first_id: i64, frames: usize) -> Arc<Library> {
        let library = Arc::new(Library { dir });
        if let Err(error) = std::fs::create_dir_all(&library.dir) {
            eprintln!("Conrod mock: creating {}: {error}", library.dir.display());
            return library;
        }
        let painter = library.clone();
        std::thread::Builder::new()
            .name("conrod-mock-images".into())
            .spawn(move || {
                for pass in [Pass::Thumb, Pass::Full] {
                    if let Err(error) = painter.paint(first_id, frames, pass) {
                        eprintln!("Conrod mock: painting frame: {error}");
                        return;
                    }
                }
            })
            .expect("a thread for the mock images");
        library
    }

    /// Where frame `id`'s 320 px thumbnail lives.
    pub fn thumb(&self, id: i64) -> String {
        self.path(&format!("thumb-{id}.jpg"))
    }

    /// Where frame `id`'s 3000 × 2000 preview lives.
    pub fn view(&self, id: i64) -> String {
        self.path(&format!("view-{id}.jpg"))
    }

    /// Where frame `id`'s square subject crop lives.
    pub fn crop(&self, id: i64) -> String {
        self.path(&format!("crop-{id}.jpg"))
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).to_string_lossy().into_owned()
    }

    /// Write all three sizes for one frame now. Tests call this directly; the
    /// album's passes call the two halves.
    pub fn render_frame(&self, id: i64) -> ImageResult<()> {
        self.render_thumb(id)?;
        self.render_full(id)
    }

    /// Write just the first-pass thumbnails for `frames` ids now.
    ///
    /// The demo viewers resolve their stage picture through
    /// `screens::loupe_ctl::decoded_view`, which serves a painted thumbnail
    /// while the full view is still being written. Painting the thumbnails
    /// synchronously — they are small; the 3000 × 2000 views stay on the
    /// background pass — makes a cold demo's first open find a file instead
    /// of failing into a blank stage. A detached painter would still be
    /// writing its first view when the window asked for the frame.
    pub fn render_thumbs(&self, first_id: i64, frames: usize) -> ImageResult<()> {
        for index in 0..frames {
            self.render_thumb(first_id + index as i64)?;
        }
        Ok(())
    }

    fn render_thumb(&self, id: i64) -> ImageResult<()> {
        let path = self.thumb(id);
        if painted(&path) {
            return Ok(());
        }
        let mut thumb = canvas(THUMB_WIDTH, THUMB_WIDTH * 2 / 3, id);
        paint_number(&mut thumb, id);
        save_jpeg(&thumb, &path, 85)
    }

    fn render_full(&self, id: i64) -> ImageResult<()> {
        let view_path = self.view(id);
        if !painted(&view_path) {
            let mut view = canvas(VIEW_WIDTH, VIEW_HEIGHT, id);
            paint_number(&mut view, id);
            save_jpeg(&view, &view_path, 80)?;
        }

        let crop_path = self.crop(id);
        if !painted(&crop_path) {
            let mut crop = canvas(CROP_EDGE, CROP_EDGE, id);
            paint_number(&mut crop, id);
            save_jpeg(&crop, &crop_path, 80)?;
        }
        Ok(())
    }

    /// One pass over the album, split between the painter threads.
    fn paint(&self, first_id: i64, frames: usize, pass: Pass) -> ImageResult<()> {
        let painters = painter_count(frames);
        std::thread::scope(|scope| {
            let workers: Vec<_> = (0..painters)
                .map(|painter| {
                    let library = self;
                    scope.spawn(move || -> ImageResult<()> {
                        let mut index = painter;
                        while index < frames {
                            let id = first_id + index as i64;
                            match pass {
                                Pass::Thumb => library.render_thumb(id)?,
                                Pass::Full => library.render_full(id)?,
                            }
                            index += painters;
                        }
                        Ok(())
                    })
                })
                .collect();
            let mut failed = None;
            for worker in workers {
                if let Ok(Err(error)) = worker.join() {
                    failed.get_or_insert(error);
                }
            }
            match failed {
                Some(error) => Err(error),
                None => Ok(()),
            }
        })
    }
}

#[derive(Clone, Copy)]
enum Pass {
    Thumb,
    Full,
}

/// How many threads this album's pass uses.
fn painter_count(frames: usize) -> usize {
    let quarter = std::thread::available_parallelism()
        .map(|cores| cores.get() / 4)
        .unwrap_or(1);
    quarter.clamp(1, MAX_PAINTERS).min(frames.max(1))
}

/// Whether `path` already holds a painted frame: a finished paint, so a
/// later pass (the next launch, a second controller for the same folder)
/// does not repaint it. Paints land by rename (see [`save_jpeg`]), so an
/// existing file is always whole.
fn painted(path: &str) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    // A file an older build left half-written (it was killed mid-write, before
    // paints landed by rename) is not a painted frame: it decodes as a band of
    // picture over flat grey. A whole JPEG ends with its end-of-image marker.
    let mut tail = [0u8; 2];
    file.seek(SeekFrom::End(-2)).is_ok()
        && file.read_exact(&mut tail).is_ok()
        && tail == [0xff, 0xd9]
}

/// Encode one canvas as a JPEG, at the quality the grid and the loupe can use.
///
/// Written to a sibling temporary file and renamed over `path`, so a reader
/// (or a second painter racing this one) never sees a half-written frame.
fn save_jpeg(image: &RgbImage, path: &str, quality: u8) -> ImageResult<()> {
    let tmp = format!("{path}.tmp{:?}", std::thread::current().id());
    let encoded = {
        let file = std::fs::File::create(&tmp).map_err(image::ImageError::IoError)?;
        let mut writer = std::io::BufWriter::new(file);
        JpegEncoder::new_with_quality(&mut writer, quality).encode_image(image)
    };
    match encoded {
        Ok(()) => std::fs::rename(&tmp, path).map_err(image::ImageError::IoError),
        Err(error) => {
            let _ = std::fs::remove_file(&tmp);
            Err(error)
        }
    }
}

/// The frame's own colour: a muted hue a long way from its neighbours, so
/// consecutive frames never look alike.
fn colour(id: i64) -> Rgb<u8> {
    let hue = (id as f64 * 137.508) % 360.0;
    let saturation = 0.45 + ((id % 5) as f64) * 0.05;
    let value = 0.55 + ((id % 7) as f64) * 0.03;
    let (r, g, b) = hsv(hue, saturation, value);
    Rgb([r, g, b])
}

/// A frame-coloured canvas with a slightly darker floor, so the picture has a
/// horizon rather than reading as a flat swatch.
fn canvas(width: u32, height: u32, id: i64) -> RgbImage {
    let base = colour(id);
    let shade = |channel: u8| (channel as f64 * 0.72) as u8;
    let floor = Rgb([shade(base[0]), shade(base[1]), shade(base[2])]);
    let horizon = (height as f64 * 0.68) as u32;
    let mut image = RgbImage::from_pixel(width, height, base);
    if horizon < height {
        for y in horizon..height {
            for x in 0..width {
                image.put_pixel(x, y, floor);
            }
        }
    }
    image
}

/// Draw `number` across the middle in block digits, as tall as the picture
/// allows while staying inside it.
fn paint_number(image: &mut RgbImage, number: i64) {
    let text = number.to_string();
    let glyphs = text.len() as u32;
    // Five columns per digit, one blank column between digits.
    let columns = glyphs * 6 - 1;
    let (width, height) = (image.width(), image.height());
    // As tall as the picture allows while staying inside it -- in both
    // directions: a height-only scale overflowed a square crop's width, so
    // the last digits fell off the canvas and the crop showed only "100",
    // hard against its left edge.
    let by_height = (height as f64 * 0.42 / 7.0).floor().max(1.0);
    let by_width = ((width as f64 * 0.86).floor() / columns as f64)
        .floor()
        .max(1.0);
    let scale = by_height.min(by_width) as u32;
    let text_width = columns * scale;
    let text_height = 7 * scale;
    let left = width.saturating_sub(text_width) / 2;
    let top = height.saturating_sub(text_height) / 2;
    let ink = Rgb([250, 250, 245]);
    for (index, digit) in text.bytes().enumerate() {
        let Some(rows) = DIGITS.get((digit - b'0') as usize) else {
            continue;
        };
        for (row, bits) in rows.iter().enumerate() {
            for column in 0..5u32 {
                if bits & (1 << (4 - column)) == 0 {
                    continue;
                }
                for dy in 0..scale {
                    for dx in 0..scale {
                        let x = left + (index as u32 * 6 + column) * scale + dx;
                        let y = top + row as u32 * scale + dy;
                        if x < width && y < height {
                            image.put_pixel(x, y, ink);
                        }
                    }
                }
            }
        }
    }
}

/// Digits 0-9 as 5 × 7 bitmaps, most significant bit leftmost.
const DIGITS: [[u8; 7]; 10] = [
    [
        0b01110, 0b10001, 0b10011, 0b10101, 0b11001, 0b10001, 0b01110,
    ],
    [
        0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b00001, 0b00010, 0b00100, 0b01000, 0b11111,
    ],
    [
        0b11111, 0b00010, 0b00100, 0b00010, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
    ],
    [
        0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
    ],
    [
        0b00110, 0b01000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b11111, 0b00001, 0b00010, 0b00100, 0b01000, 0b01000, 0b01000,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
    ],
    [
        0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00010, 0b01100,
    ],
];

/// HSV (h in degrees, s and v in 0..1) to 8-bit RGB.
fn hsv(hue: f64, saturation: f64, value: f64) -> (u8, u8, u8) {
    let h = hue.rem_euclid(360.0) / 60.0;
    let c = value * saturation;
    let x = c * (1.0 - (h % 2.0 - 1.0).abs());
    let (r, g, b) = match h as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    let m = value - c;
    let byte = |channel: f64| ((channel + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    (byte(r), byte(g), byte(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_is_three_jpegs_at_the_sizes_the_ui_expects() {
        let dir = std::env::temp_dir().join(format!("conrod-mock-images-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let library = Library::new(dir.clone(), 1000, 0);
        library.render_frame(1000).unwrap();

        let thumb = image::open(library.thumb(1000)).unwrap();
        assert_eq!((thumb.width(), thumb.height()), (THUMB_WIDTH, 213));
        let view = image::open(library.view(1000)).unwrap();
        assert_eq!((view.width(), view.height()), (VIEW_WIDTH, VIEW_HEIGHT));
        let crop = image::open(library.crop(1000)).unwrap();
        assert_eq!((crop.width(), crop.height()), (CROP_EDGE, CROP_EDGE));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_thumbnail_pass_writes_every_strip_frame_before_the_views() {
        // The demo installers paint this pass synchronously so a cold
        // viewer's first open has a file to decode; only the thumbnails
        // are promised here, the full views stay on the background pass.
        let dir = std::env::temp_dir().join(format!("conrod-mock-thumbs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let library = Library::new(dir.clone(), 1000, 0);
        library.render_thumbs(1000, 3).unwrap();
        for id in 1000..1003 {
            assert!(painted(&library.thumb(id)), "thumb {id} is painted");
        }
        assert!(
            image::open(library.thumb(1000)).is_ok(),
            "and each thumbnail is a readable JPEG"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_half_written_frame_is_painted_again_not_trusted() {
        let dir = std::env::temp_dir().join("conrod-mock-truncated-test");
        let _ = std::fs::remove_dir_all(&dir);
        let library = Library::new(dir.clone(), 1000, 0);
        library.render_frame(1000).expect("paints");
        let whole = std::fs::read(library.view(1000)).expect("reads");
        assert!(painted(&library.view(1000)));
        std::fs::write(library.view(1000), &whole[..whole.len() / 2]).expect("cuts it");
        assert!(
            !painted(&library.view(1000)),
            "a cut file is not a painted one"
        );
        library.render_frame(1000).expect("paints again");
        assert_eq!(std::fs::read(library.view(1000)).expect("reads"), whole);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn neighbouring_frames_get_different_colours() {
        assert_ne!(colour(1000), colour(1001));
        assert_ne!(colour(1001), colour(1002));
        // The same id always paints the same colour, so snapshots repeat.
        assert_eq!(colour(1000), colour(1000));
    }

    #[test]
    fn the_number_stays_inside_and_centred_on_a_square_crop() {
        // The square subject crop: a height-only scale put every digit past
        // the right edge but the first three, hard against the left.
        let mut image = canvas(CROP_EDGE, CROP_EDGE, 1000);
        paint_number(&mut image, 1000);
        let ink = [250, 250, 245];
        let mut bounds = (u32::MAX, 0u32);
        let mut right_third_ink = 0u32;
        for y in 0..CROP_EDGE {
            for x in 0..CROP_EDGE {
                if image.get_pixel(x, y).0 == ink {
                    bounds.0 = bounds.0.min(x);
                    bounds.1 = bounds.1.max(x);
                    if x > CROP_EDGE * 2 / 3 {
                        right_third_ink += 1;
                    }
                }
            }
        }
        assert!(bounds.1 > bounds.0, "the digits leave ink on the crop");
        assert!(
            bounds.1 < CROP_EDGE,
            "no ink is clipped at the right edge: {}..={}",
            bounds.0,
            bounds.1
        );
        let centre = (bounds.0 + bounds.1) as f64 / 2.0;
        assert!(
            (centre - CROP_EDGE as f64 / 2.0).abs() <= 12.0,
            "the number is centred horizontally, ink centre {centre}"
        );
        assert!(
            right_third_ink > 0,
            "the last digit is on the canvas, not past its right edge"
        );
    }

    #[test]
    fn the_number_is_drawn_in_ink_over_the_frame_colour() {
        let mut image = canvas(200, 200, 1000);
        let background = image.get_pixel(0, 0).0;
        paint_number(&mut image, 1000);
        let painted = (0..200)
            .flat_map(|y| (0..200).map(move |x| (x, y)))
            .filter(|(x, y)| image.get_pixel(*x, *y).0 == [250, 250, 245])
            .count();
        assert!(
            painted > 100,
            "the digits leave ink on the canvas, got {painted}"
        );
        assert_eq!(
            image.get_pixel(0, 0).0,
            background,
            "and leave the corners alone"
        );
    }
}
