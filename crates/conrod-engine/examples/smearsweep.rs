//! One-off sweep: which rated subjects would the smeared-subject gate
//! (`SMEARED_CONTRAST`) cap? Reads the database READ-ONLY and the RAW previews.
//! Not part of the app.
//!
//! cargo run --release -p conrod-engine --example smearsweep -- <db> <job>... > out.csv

use conrod_vision::imageops::Rgb;
use rusqlite::Connection;
use std::collections::BTreeMap;
use std::path::Path;

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let db = Connection::open_with_flags(&args[0], rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    println!("job,path,det,rating,contrast,sigma_worst,capped");
    let (mut seen, mut capped) = (0usize, 0usize);
    let mut hist: BTreeMap<i64, usize> = BTreeMap::new();
    for job in &args[1..] {
        let job: i64 = job.parse().map_err(|e| format!("{e}"))?;
        let mut stmt = db
            .prepare(
                "SELECT i.path, i.width, i.height, d.id, d.x1, d.y1, d.x2, d.y2, d.rating \
                 FROM detections d JOIN images i ON i.id=d.image_id \
                 WHERE i.job_id=?1 AND COALESCE(d.region_type,'vehicle')='vehicle' \
                 AND COALESCE(d.bystander,0)=0 AND d.rating >= 0.728 AND COALESCE(i.copy_of,0)=0 \
                 ORDER BY i.path",
            )
            .map_err(|e| e.to_string())?;
        let rows: Vec<(String, f64, f64, i64, [f64; 4], f64)> = stmt
            .query_map([job], |r| {
                Ok((
                    r.get(0)?,
                    r.get::<_, i64>(1)? as f64,
                    r.get::<_, i64>(2)? as f64,
                    r.get(3)?,
                    [r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?],
                    r.get(8)?,
                ))
            })
            .map_err(|e| e.to_string())?
            .filter_map(|r| r.ok())
            .collect();
        let mut last: Option<(String, conrod_vision::imageops::Gray)> = None;
        for (path, w, h, det, b, rating) in rows {
            if last.as_ref().map(|(p, _)| p != &path).unwrap_or(true) {
                let Ok(frame) = conrod_io::raw::read(Path::new(&path)) else {
                    continue;
                };
                let Ok(image) = Rgb::decode_jpeg(&frame.preview, 1) else {
                    continue;
                };
                last = Some((path.clone(), image.orient(frame.orientation).to_gray()));
            }
            let grey = &last.as_ref().unwrap().1;
            let (sx, sy) = (
                grey.width as f64 / w.max(1.0),
                grey.height as f64 / h.max(1.0),
            );
            let bbox = [b[0] * sx, b[1] * sy, b[2] * sx, b[3] * sy];
            let blur = conrod_engine::subject_blur(grey, bbox, grey.width.max(grey.height));
            let cap = blur.contrast >= conrod_vision::edgeblur::MIN_CONTRAST
                && blur.contrast < conrod_engine::SMEARED_CONTRAST;
            seen += 1;
            capped += cap as usize;
            *hist
                .entry((blur.contrast / 4.0).floor() as i64 * 4)
                .or_default() += 1;
            println!(
                "{job},{},{det},{rating:.3},{:.1},{:.2},{}",
                Path::new(&path)
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&path),
                blur.contrast,
                blur.worst,
                cap as u8
            );
        }
    }
    eprintln!("subjects rated 3+ stars: {seen}; the gate would cap {capped}");
    eprintln!("contrast histogram (bucket start: count):");
    for (k, v) in hist {
        eprintln!("  {k:>4}: {v}");
    }
    Ok(())
}
