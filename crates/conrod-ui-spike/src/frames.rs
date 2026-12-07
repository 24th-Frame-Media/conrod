//! The frames the spike draws: the rows of a real review payload, or a
//! folder listed from disk when there is no album to open.

use std::path::{Path, PathBuf};

use serde_json::Value;

/// One frame, as the grid and the loupe need it: where its JPEGs are,
/// how large it is, and the boxes drawn over it (fractions of the
/// upright frame).
#[derive(Debug, Clone)]
pub struct Frame {
    pub name: String,
    pub path: PathBuf,
    /// The engine's thumbnail, when the frame came from an album.
    pub thumb: Option<PathBuf>,
    /// The picture the loupe shows.
    pub preview: PathBuf,
    pub width: u32,
    pub height: u32,
    /// Detections: solid white boxes, `[x1, y1, x2, y2]` fractions.
    pub boxes: Vec<[f32; 4]>,
    /// The autofocus area, drawn as the amber dashed box.
    pub af: Option<[f32; 4]>,
}

/// The two boxes a frame with no detections is drawn with, and its focus
/// area: the spike's proof that the overlays follow the zoom and the pan,
/// on a folder that has never been through a detector.
pub const FAKE_BOXES: [[f32; 4]; 2] = [[0.18, 0.20, 0.42, 0.58], [0.55, 0.30, 0.82, 0.66]];
pub const FAKE_AF: [f32; 4] = [0.40, 0.42, 0.60, 0.56];

/// The frames of a review payload: every row the engine returned, with
/// the detections the payload carries for it.
pub fn from_review(payload: &Value) -> Vec<Frame> {
    let frames = payload["frames"].as_array().cloned().unwrap_or_default();
    let detections = payload["detections"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let mut boxes: std::collections::HashMap<i64, Vec<[f32; 4]>> = std::collections::HashMap::new();
    for det in &detections {
        let Some(image) = det["image_id"].as_i64() else {
            continue;
        };
        let (Some(x1), Some(y1), Some(x2), Some(y2)) = (
            det["x1"].as_f64(),
            det["y1"].as_f64(),
            det["x2"].as_f64(),
            det["y2"].as_f64(),
        ) else {
            continue;
        };
        boxes
            .entry(image)
            .or_default()
            .push([x1 as f32, y1 as f32, x2 as f32, y2 as f32]);
    }
    frames
        .iter()
        .filter_map(|frame| {
            let id = frame["id"].as_i64()?;
            let path = PathBuf::from(frame["path"].as_str()?);
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| id.to_string());
            let thumb = frame["thumb_path"]
                .as_str()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from);
            let preview = frame["preview_path"]
                .as_str()
                .filter(|p| !p.is_empty())
                .map(PathBuf::from)
                .unwrap_or_else(|| path.clone());
            let af = match (
                frame["af_x1"].as_f64(),
                frame["af_y1"].as_f64(),
                frame["af_x2"].as_f64(),
                frame["af_y2"].as_f64(),
            ) {
                (Some(x1), Some(y1), Some(x2), Some(y2)) => {
                    Some([x1 as f32, y1 as f32, x2 as f32, y2 as f32])
                }
                _ => None,
            };
            let mut found = boxes.remove(&id).unwrap_or_default();
            found.sort_by(|a, b| a[0].total_cmp(&b[0]));
            found.truncate(2);
            Some(Frame {
                name,
                path,
                thumb,
                preview,
                width: frame["width"].as_u64().unwrap_or(0) as u32,
                height: frame["height"].as_u64().unwrap_or(0) as u32,
                boxes: found,
                af,
            })
        })
        .collect()
}

/// Every JPEG in `folder`, by name, in name order: the fallback when no
/// album exists on this host.
pub fn from_folder(folder: &Path) -> std::io::Result<Vec<Frame>> {
    let mut paths: Vec<PathBuf> = std::fs::read_dir(folder)?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_file()
                && path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
                    e.eq_ignore_ascii_case("jpg") || e.eq_ignore_ascii_case("jpeg")
                })
        })
        .collect();
    paths.sort();
    Ok(paths
        .into_iter()
        .map(|path| {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            Frame {
                name,
                preview: path.clone(),
                path,
                thumb: None,
                width: 0,
                height: 0,
                boxes: Vec::new(),
                af: None,
            }
        })
        .collect())
}

/// The boxes a frame is drawn with: its own, or the spike's two when the
/// frame has none (nothing has looked at it).
pub fn boxes_of(frame: &Frame) -> Vec<[f32; 4]> {
    if frame.boxes.is_empty() {
        FAKE_BOXES.to_vec()
    } else {
        frame.boxes.clone()
    }
}

/// The focus area a frame is drawn with: its own, or the spike's.
pub fn af_of(frame: &Frame) -> [f32; 4] {
    frame.af.unwrap_or(FAKE_AF)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_payload_gives_its_frames_and_detections() {
        let payload = serde_json::json!({
            "frames": [
                {"id": 7, "path": "/photos/a.jpg", "thumb_path": "/cache/thumb-7.jpg",
                 "preview_path": "/cache/view-7.jpg", "width": 6000, "height": 4000,
                 "af_x1": 0.4, "af_y1": 0.4, "af_x2": 0.6, "af_y2": 0.5},
                {"id": 8, "path": "/photos/b.jpg", "thumb_path": "/cache/thumb-8.jpg",
                 "preview_path": null, "width": 6000, "height": 4000,
                 "af_x1": null, "af_y1": null, "af_x2": null, "af_y2": null}
            ],
            "detections": [
                {"image_id": 7, "x1": 0.1, "y1": 0.2, "x2": 0.3, "y2": 0.4},
                {"image_id": 7, "x1": 0.5, "y1": 0.2, "x2": 0.7, "y2": 0.4},
                {"image_id": 7, "x1": 0.9, "y1": 0.2, "x2": 0.95, "y2": 0.3}
            ]
        });
        let frames = from_review(&payload);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0].name, "a.jpg");
        // Two boxes at most, left to right.
        assert_eq!(frames[0].boxes.len(), 2);
        assert_eq!(frames[0].boxes[0], [0.1, 0.2, 0.3, 0.4]);
        assert_eq!(frames[0].boxes[1], [0.5, 0.2, 0.7, 0.4]);
        assert_eq!(frames[0].af, Some([0.4, 0.4, 0.6, 0.5]));
        // A null preview falls back to the file itself.
        assert_eq!(frames[1].preview, PathBuf::from("/photos/b.jpg"));
        assert_eq!(frames[1].af, None);
        assert!(frames[1].boxes.is_empty());
    }

    #[test]
    fn a_frame_with_no_detection_gets_the_spikes_boxes() {
        let frame = Frame {
            name: "x.jpg".into(),
            path: "/x.jpg".into(),
            thumb: None,
            preview: "/x.jpg".into(),
            width: 0,
            height: 0,
            boxes: Vec::new(),
            af: None,
        };
        assert_eq!(boxes_of(&frame), FAKE_BOXES.to_vec());
        assert_eq!(af_of(&frame), FAKE_AF);
    }

    #[test]
    fn a_folder_lists_its_jpegs_in_name_order() {
        let dir = std::env::temp_dir().join(format!("conrod-spike-frames-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["b.JPG", "a.jpg", "notes.txt"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let frames = from_folder(&dir).unwrap();
        let names: Vec<&str> = frames.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["a.jpg", "b.JPG"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
