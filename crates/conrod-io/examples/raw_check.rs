//! What Conrod makes of a folder of RAW files, one JSON line a file: the
//! preview it would judge, which way up it goes, and the camera, time and
//! settings it read. The check behind docs/raw-support.md; run it on files of
//! a new camera before calling it supported.
//!
//!     cargo run --release -p conrod-io --example raw_check -- FOLDER [PICTURES]
//!
//! With PICTURES, an upright copy of each preview goes into that folder, to
//! look at, with the focus area marked in red. With `exiftool` on the PATH its
//! reading of the focus area is given beside Conrod's own.

use conrod_io::{af, raw};
use conrod_vision::imageops::Rgb;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for path in entries.flatten().map(|entry| entry.path()) {
        if path.is_dir() {
            walk(&path, out);
        } else if raw::is_raw(&path) {
            out.push(path);
        }
    }
}

fn check(path: &Path, pictures: Option<&Path>) -> Result<Value, String> {
    let start = Instant::now();
    let scanned = raw::scan_header(path, Some(&raw::Sidecars::default()))?;
    let header_ms = start.elapsed().as_secs_f64() * 1000.0;
    let start = Instant::now();
    let frame = raw::read(path)?;
    let read_ms = start.elapsed().as_secs_f64() * 1000.0;
    let image = Rgb::decode_jpeg(&frame.preview, 1)?.orient(frame.orientation);
    let size = (image.width as u32, image.height as u32);
    // The app's own reading, and exiftool's of the same file beside it.
    let area = frame.af_area(size);
    let frames = HashMap::from([(path.to_path_buf(), (size.0, size.1, frame.orientation))]);
    let exiftool = af::read(&[path.to_path_buf()], Path::new("exiftool"), &frames)
        .into_iter()
        .find_map(|(_, area)| area);
    let corners = |area: af::AfArea| [area.x1, area.y1, area.x2, area.y2];
    let look = raw::look(path)?;
    let small = Rgb::decode_jpeg(&look.jpeg, 1)?.orient(look.orientation);
    if let Some(dir) = pictures {
        let name = format!("{}.jpg", path.file_name().unwrap().to_string_lossy());
        let picture =
            image::RgbImage::from_raw(image.width as u32, image.height as u32, image.data.clone())
                .ok_or("a picture of the wrong size")?;
        let (w, h) = (640, 640 * size.1 / size.0);
        let mut small = image::imageops::thumbnail(&picture, w, h);
        if let Some(area) = area {
            let at = |share: f64, edge: u32| (share * f64::from(edge - 1)) as u32;
            let (x1, y1) = (at(area.x1, w), at(area.y1, h));
            let (x2, y2) = (at(area.x2, w), at(area.y2, h));
            let red = image::Rgb([255, 0, 0]);
            for x in x1..=x2 {
                small.put_pixel(x, y1, red);
                small.put_pixel(x, y2, red);
            }
            for y in y1..=y2 {
                small.put_pixel(x1, y, red);
                small.put_pixel(x2, y, red);
            }
        }
        small.save(dir.join(name)).map_err(|e| e.to_string())?;
    }
    Ok(json!({
        "camera": frame.camera(""),
        "scan_camera": scanned.exposure.camera,
        "taken": frame.taken(),
        "scan_taken": scanned.exposure.taken,
        "orientation": frame.orientation,
        "af_orientation": raw::af_header(path)?.orientation,
        "size": [image.width, image.height],
        "look": [small.width, small.height],
        "lens": frame.tags.get("LensModel"),
        "exposure_time": frame.exposure.exposure_time,
        "f_number": frame.exposure.f_number,
        "iso": frame.exposure.iso,
        "focal_length": frame.exposure.focal_length,
        "bias": frame.exposure.exposure_bias,
        "rating": scanned.rating,
        "af": area.map(corners),
        "af_exiftool": exiftool.map(corners),
        "header_ms": header_ms,
        "read_ms": read_ms,
    }))
}

fn main() {
    let mut args = std::env::args_os().skip(1).map(PathBuf::from);
    let Some(folder) = args.next() else {
        eprintln!("usage: raw_check FOLDER [PICTURES]");
        std::process::exit(2);
    };
    let pictures = args.next();
    if let Some(dir) = &pictures {
        std::fs::create_dir_all(dir).expect("the pictures' folder");
    }
    let mut files = Vec::new();
    walk(&folder, &mut files);
    files.sort();
    for path in files {
        let mut line =
            check(&path, pictures.as_deref()).unwrap_or_else(|error| json!({ "error": error }));
        line["path"] = json!(path.to_string_lossy());
        println!("{line}");
    }
}
