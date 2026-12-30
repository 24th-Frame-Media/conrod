//! RAW files of every maker, read as the app reads them and held against
//! exiftool: `CONROD_RAW_SAMPLES=folder cargo test -p conrod-io --test
//! raw_samples`. Without the folder it does nothing. docs/raw-support.md says
//! which files it was run on. The samples are only read; what is written goes
//! beside copies in the temporary folder.

use conrod_io::writer::{sidecar_for, Before, MetadataWriter, Rule, Rules, Values};
use conrod_io::{af, raw};
use serde_json::Value;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;

fn samples() -> Vec<PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        for path in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = path.path();
            if path.is_dir() {
                walk(&path, out);
            } else if raw::is_raw(&path) {
                out.push(path);
            }
        }
    }
    let mut out = Vec::new();
    match std::env::var_os("CONROD_RAW_SAMPLES") {
        Some(folder) => walk(Path::new(&folder), &mut out),
        None => eprintln!("no RAW samples; set CONROD_RAW_SAMPLES to a folder of them"),
    }
    out.sort();
    out
}

fn exiftool(path: &Path, args: &[&str]) -> Value {
    let out = Command::new("exiftool")
        .args(["-n", "-json"])
        .args(args)
        .arg(path)
        .output()
        .expect("exiftool on the PATH");
    let mut records: Vec<Value> = serde_json::from_slice(&out.stdout).unwrap();
    records.remove(0)
}

#[test]
fn every_sample_reads_as_exiftool_reads_it() {
    let (mut read, mut refused) = (0, Vec::new());
    for path in samples() {
        let name = path.display();
        let frame = match raw::read(&path) {
            Ok(frame) => frame,
            Err(reason) => {
                refused.push(reason);
                continue;
            }
        };
        let want = exiftool(
            &path,
            &[
                "-Orientation",
                "-Model",
                "-EXIF:ExposureTime",
                "-EXIF:FNumber",
            ],
        );
        assert_eq!(
            u64::from(frame.orientation),
            want["Orientation"].as_u64().unwrap_or(1),
            "{name}"
        );
        assert_eq!(
            frame.tags["Model"].as_str().map(str::trim),
            want["Model"].as_str().map(str::trim),
            "{name}"
        );
        for (tag, got) in [
            ("ExposureTime", frame.exposure.exposure_time),
            ("FNumber", frame.exposure.f_number),
        ] {
            let wanted = want[tag].as_f64().filter(|v| *v > 0.0);
            let close = match (got, wanted) {
                (Some(got), Some(wanted)) => (got / wanted - 1.0).abs() < 0.01,
                (got, wanted) => got.is_none() && wanted.is_none(),
            };
            assert!(close, "{name}: {tag} {got:?}, exiftool says {wanted:?}");
        }

        // The seed pass reads the header alone, and must agree on what groups
        // the frames of a burst.
        let scanned = raw::scan_header(&path, None).unwrap();
        assert_eq!(scanned.exposure.taken, frame.taken(), "{name}");

        // The focus area, against exiftool's reading of the same tags. Canon's
        // own record has its own check (examples/af_validate.rs).
        if !raw::is_canon_raw(&path) {
            let picture = image::ImageReader::new(std::io::Cursor::new(&frame.preview))
                .with_guessed_format()
                .unwrap()
                .into_dimensions()
                .unwrap();
            let size = match frame.orientation {
                6 | 8 => (picture.1, picture.0),
                _ => picture,
            };
            let frames = HashMap::from([(path.clone(), (size.0, size.1, frame.orientation))]);
            let want = af::read(std::slice::from_ref(&path), Path::new("exiftool"), &frames);
            let same = match (frame.af_area(size), want[0].1) {
                (Some(a), Some(b)) => [(a.x1, b.x1), (a.y1, b.y1), (a.x2, b.x2), (a.y2, b.y2)]
                    .iter()
                    .all(|(a, b)| (a - b).abs() < 0.002),
                (a, b) => a.is_none() && b.is_none(),
            };
            assert!(same, "{name}: {:?} and {:?}", frame.af_area(size), want[0]);
            assert_eq!(
                raw::af_header(&path).unwrap().area(size),
                frame.af_area(size),
                "{name}"
            );
        }
        read += 1;
    }
    eprintln!("{read} read as exiftool reads them; refused:");
    for reason in refused {
        eprintln!("  {reason}");
    }
}

/// Stars given in the camera are found, and Conrod's own go beside the file,
/// whatever the settings ask for.
#[test]
fn stars_are_read_from_inside_and_written_beside() {
    let folder = std::env::temp_dir().join(format!("conrod-raw-samples-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let (mut done, mut inside) = (0, 0);
    for path in samples() {
        if raw::is_canon_raw(&path) || raw::read(&path).is_err() {
            continue;
        }
        let name = path.display();
        let copy = folder.join(path.file_name().unwrap());
        std::fs::copy(&path, &copy).unwrap();
        // As a body with a rating button writes it: an XMP packet inside.
        let rated = Command::new("exiftool")
            .args(["-q", "-m", "-overwrite_original", "-XMP-xmp:Rating=3"])
            .arg(&copy)
            .status()
            .unwrap();
        // exiftool itself refuses to write into some (a Galaxy NX's).
        if rated.success() {
            assert_eq!(raw::file_rating(&copy), Some(3), "{name}");
            inside += 1;
        }

        std::fs::copy(&path, &copy).unwrap();
        let fill = Rules {
            rating: Rule::Fill,
            label: Rule::Fill,
            caption: Rule::Fill,
            flag: Rule::Off,
            sidecar: false,
        };
        let stars = Values {
            rating: Some(5),
            keywords: vec!["Porsche".into()],
            ..Values::default()
        };
        let out = MetadataWriter::new("exiftool")
            .write(&copy, &stars, &fill, &Before::default())
            .unwrap();
        assert_eq!(out.target, sidecar_for(&copy), "{name}");
        assert!(
            std::fs::read(&path).unwrap() == std::fs::read(&copy).unwrap(),
            "{name}: the RAW file changed"
        );
        assert_eq!(raw::file_rating(&copy), Some(5), "{name}");
        let told = exiftool(&out.target, &["-Rating", "-Subject"]);
        assert_eq!(told["Rating"], 5, "{name}");
        assert_eq!(told["Subject"], "Porsche", "{name}");
        std::fs::remove_file(&out.target).unwrap();
        std::fs::remove_file(&copy).unwrap();
        done += 1;
    }
    let _ = std::fs::remove_dir_all(&folder);
    eprintln!(
        "{done} files with stars written beside and the RAW untouched; {inside} read from inside"
    );
}
