//! Race-number reading ("RoundelReader"): detects number boxes on a vehicle
//! crop, reads each with PARSeq-tiny at three horizontal stretches, and
//! scores the candidates with the fitted logistic selector.
//!
//! This is the number reader only -- unrelated to the plate detector's
//! round-number panels in `plates.rs`, which keep their own names.
//! Mode `Ours` only for now; `Union` (extra PP-OCR candidates + the other
//! selector) is stubbed at `RoundelReader::append_extra_source`.

mod crop;
mod imgops;
mod selector;

pub use selector::normalise;

use crop::{crop_box, letterbox_960, reader_preprocess, DET_SIZE};
use selector::{decode_logits, vote, Selector};
use std::path::Path;

/// Selector threshold for the default operating point (mode `Ours`).
pub const DEFAULT_THRESHOLD: f64 = 0.68;
/// Selector threshold for the conservative operating point (mode `Ours`).
pub const CONSERVATIVE_THRESHOLD: f64 = 0.84;
/// Margin by which the strongest unlisted candidate must beat the best
/// listed one for a listed choice to abstain instead of winning (#48): a
/// late entry missing from the list (71 at 0.97) must not be tagged as the
/// weaker listed partial read (7 at 0.85), while a near tie still lets the
/// entry list decide.
pub const UNLISTED_MARGIN: f64 = 0.10;

/// Horizontal stretches the reader runs per box, always all three.
pub const STRETCHES: [f64; 3] = [1.0, 1.6, 2.4];

const CONF_FLOOR: f32 = 0.05;
const NMS_IOU: f64 = 0.7;
const TOPK: usize = 6;

/// Where a detected box came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DetSrc {
    Ours,
    Pp,
}

impl DetSrc {
    pub fn as_str(&self) -> &'static str {
        match self {
            DetSrc::Ours => "ours",
            DetSrc::Pp => "pp",
        }
    }
}

/// Which reader produced a candidate's text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReaderKind {
    Ours,
    Pp,
}

impl ReaderKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            ReaderKind::Ours => "ours",
            ReaderKind::Pp => "pp",
        }
    }
}

/// One stretch read of one box: `(stretch, raw text, conf)`.
#[derive(Debug, Clone, PartialEq)]
pub struct StretchRead {
    pub stretch: f64,
    pub text: String,
    pub conf: f64,
}

/// One detector box and what was read off it, in pipeline order.
#[derive(Debug, Clone, PartialEq)]
pub struct BoxTrace {
    pub bid: usize,
    pub det_src: DetSrc,
    pub det_conf: f64,
    pub det_rank: usize,
    /// `[x0, y0, x1, y1]` in vehicle-crop pixels.
    pub bbox: [f64; 4],
    /// Reader crop size `(height, width)` after the 10% pad and any
    /// 90° rotation; `None` when the box produced no crop.
    pub crop_hw: Option<(usize, usize)>,
    pub stretch_reads: Vec<StretchRead>,
    pub skipped: bool,
}

/// One candidate (spec section 6) with its 20 selector features and `p`.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub bid: usize,
    pub det_src: DetSrc,
    pub det_conf: f64,
    pub det_rank: usize,
    pub rel_w: f64,
    pub rel_h: f64,
    pub reader: ReaderKind,
    pub text: String,
    pub norm: String,
    pub conf: f64,
    pub s_agree: f64,
    pub features: [f32; 20],
    pub p: f64,
}

/// The accepted read: the winning candidate's normalised number and its
/// selector probability.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub number: String,
    pub p: f64,
}

/// Everything one vehicle crop produced: detector trace, per-box reads,
/// and the scored candidate list.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Reading {
    /// `(width, height)` of the vehicle crop.
    pub image_wh: (usize, usize),
    pub det_n_raw_ge_floor: usize,
    pub det_n_after_nms: usize,
    pub boxes: Vec<BoxTrace>,
    pub candidates: Vec<Candidate>,
}

impl Reading {
    /// Top candidate by `p` (ties keep list order), optionally restricted
    /// to candidates whose `norm` satisfies `listed`. Probabilities always
    /// come from the full candidate list. `None` (abstain) when there is
    /// no such candidate or its `p` is below `threshold`, or when a
    /// restricted choice would need dropping an unlisted candidate that
    /// beats the best listed one by more than [`UNLISTED_MARGIN`].
    pub fn choose(&self, listed: Option<&dyn Fn(&str) -> bool>, threshold: f64) -> Option<Choice> {
        let mut best: Option<&Candidate> = None;
        let mut best_unlisted_p: Option<f64> = None;
        for c in &self.candidates {
            if c.norm.is_empty() || !c.p.is_finite() {
                continue;
            }
            if let Some(listed) = listed {
                if !listed(&c.norm) {
                    best_unlisted_p = Some(best_unlisted_p.map_or(c.p, |p| p.max(c.p)));
                    continue;
                }
            }
            if best.is_none_or(|b| c.p > b.p) {
                best = Some(c);
            }
        }
        let best = best?;
        if !threshold.is_finite() || best.p < threshold {
            return None;
        }
        if let Some(unlisted_p) = best_unlisted_p {
            if unlisted_p > best.p + UNLISTED_MARGIN {
                return None;
            }
        }
        Some(Choice {
            number: best.norm.clone(),
            p: best.p,
        })
    }
}

/// Candidate/selector mode. `Union` is not implemented yet (part 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoundelMode {
    Ours,
    Union,
}

struct DetCand {
    score: f32,
    bbox: [f64; 4],
}

struct DetResult {
    boxes: Vec<DetCand>,
    n_raw_ge_floor: usize,
    n_after_nms: usize,
}

/// A box queued for reading (ours now; the UNION hook appends PP boxes).
struct PendingBox {
    det_src: DetSrc,
    det_conf: f64,
    det_rank: usize,
    bbox: [f64; 4],
    crop: Option<crate::imageops::Rgb>,
    /// PP rec read, when a UNION source supplies one.
    pp_read: Option<(String, f64)>,
}

pub struct RoundelReader {
    detector: ort::session::Session,
    reader: ort::session::Session,
    selector: Selector,
    mode: RoundelMode,
}

fn open_cpu_session(path: &Path) -> Result<ort::session::Session, String> {
    let mut builder = ort::session::Session::builder().map_err(|e| e.to_string())?;
    builder = builder.with_intra_threads(1).map_err(|e| e.to_string())?;
    builder = builder
        .with_execution_providers([ort::ep::CPU::default().build()])
        .map_err(|e| e.to_string())?;
    builder.commit_from_file(path).map_err(|e| e.to_string())
}

impl RoundelReader {
    /// Load the detector and reader ONNX models from `models`
    /// (`number_det_v5.onnx`, `number_rec_v5.onnx`), CPU only, in mode
    /// `Ours` with the embedded selector.
    pub fn load(models: &Path) -> Result<Self, String> {
        Self::load_with_mode(models, RoundelMode::Ours)
    }

    pub fn load_with_mode(models: &Path, mode: RoundelMode) -> Result<Self, String> {
        let selector = match mode {
            RoundelMode::Ours => Selector::parse(include_str!("roundel/selector_v5_ours.json"))?,
            RoundelMode::Union => {
                return Err("roundel union mode is not implemented yet".to_string())
            }
        };
        Ok(RoundelReader {
            detector: open_cpu_session(&models.join("number_det_v5.onnx"))?,
            reader: open_cpu_session(&models.join("number_rec_v5.onnx"))?,
            selector,
            mode,
        })
    }

    /// The mode this reader was loaded with.
    pub fn mode(&self) -> RoundelMode {
        self.mode
    }

    /// UNION hook: append extra-source boxes (PP-OCR) to `todo`. Empty in
    /// mode `Ours`; part 2 fills this in and emits the PP candidate
    /// alongside the PARSeq candidate for each appended box.
    fn append_extra_source(&mut self, _crop: &crate::imageops::Rgb, _todo: &mut Vec<PendingBox>) {}

    /// Detect and read race numbers on one vehicle crop.
    pub fn read(&mut self, crop: &crate::imageops::Rgb) -> Result<Reading, String> {
        let (iw, ih) = (crop.width, crop.height);
        if iw == 0 || ih == 0 {
            return Ok(Reading {
                image_wh: (iw, ih),
                ..Default::default()
            });
        }
        let det = self.detect(crop)?;
        let mut todo: Vec<PendingBox> = det
            .boxes
            .iter()
            .enumerate()
            .map(|(rank, b)| PendingBox {
                det_src: DetSrc::Ours,
                det_conf: f64::from(b.score),
                det_rank: rank,
                bbox: b.bbox,
                crop: crop_box(crop, b.bbox),
                pp_read: None,
            })
            .collect();
        self.append_extra_source(crop, &mut todo);

        let mut boxes: Vec<BoxTrace> = Vec::new();
        let mut candidates: Vec<Candidate> = Vec::new();
        for (bid, pending) in todo.iter().enumerate() {
            let mut trace = BoxTrace {
                bid,
                det_src: pending.det_src,
                det_conf: pending.det_conf,
                det_rank: pending.det_rank,
                bbox: pending.bbox,
                crop_hw: None,
                stretch_reads: Vec::new(),
                skipped: false,
            };
            let Some(box_crop) = pending.crop.as_ref() else {
                // No crop: the bid is consumed, nothing is emitted.
                trace.skipped = true;
                boxes.push(trace);
                continue;
            };
            trace.crop_hw = Some((box_crop.height, box_crop.width));
            let mut reads: Vec<(String, f64)> = Vec::with_capacity(STRETCHES.len());
            for &stretch in &STRETCHES {
                let (text, conf) = self.read_stretch(box_crop, stretch)?;
                trace.stretch_reads.push(StretchRead {
                    stretch,
                    text: text.clone(),
                    conf,
                });
                reads.push((text, conf));
            }
            let (text, conf, s_agree) = vote(&reads);
            let base = Candidate {
                bid,
                det_src: pending.det_src,
                det_conf: pending.det_conf,
                det_rank: pending.det_rank,
                rel_w: (pending.bbox[2] - pending.bbox[0]) / iw as f64,
                rel_h: (pending.bbox[3] - pending.bbox[1]) / ih as f64,
                reader: ReaderKind::Ours,
                text: text.clone(),
                norm: normalise(&text),
                conf,
                s_agree,
                features: [0.0; 20],
                p: 0.0,
            };
            candidates.push(base);
            if let Some((pp_text, pp_conf)) = &pending.pp_read {
                let mut c = candidates.last().expect("just pushed").clone();
                c.reader = ReaderKind::Pp;
                c.text = pp_text.clone();
                c.norm = normalise(pp_text);
                c.conf = *pp_conf;
                c.s_agree = 1.0;
                candidates.push(c);
            }
            boxes.push(trace);
        }

        let feats = selector::features(&candidates);
        for (c, f) in candidates.iter_mut().zip(&feats) {
            c.features = *f;
            c.p = self.selector.probability(f);
        }

        Ok(Reading {
            image_wh: (iw, ih),
            det_n_raw_ge_floor: det.n_raw_ge_floor,
            det_n_after_nms: det.n_after_nms,
            boxes,
            candidates,
        })
    }

    fn detect(&mut self, crop: &crate::imageops::Rgb) -> Result<DetResult, String> {
        let lb = letterbox_960(crop);
        let tensor = ort::value::Tensor::from_array(([1usize, 3, DET_SIZE, DET_SIZE], lb.tensor))
            .map_err(|e| e.to_string())?;
        let outputs = self
            .detector
            .run(ort::inputs![tensor])
            .map_err(|e| e.to_string())?;
        let output = outputs
            .values()
            .next()
            .ok_or_else(|| "roundel detector returned no outputs".to_string())?;
        let (shape, raw) = output
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        if shape.len() != 3 || (shape[0] as usize) < 1 || (shape[1] as usize) < 5 {
            return Err(format!(
                "unexpected roundel detector output shape {:?}",
                &shape[..]
            ));
        }
        let anchors = shape[2] as usize;
        if raw.len() < 5 * anchors {
            return Err(format!(
                "roundel detector output truncated: {} < {}",
                raw.len(),
                5 * anchors
            ));
        }
        let score_at = |a: usize| raw[4 * anchors + a];
        let n_raw = (0..anchors).filter(|&a| score_at(a) >= CONF_FLOOR).count();
        if n_raw == 0 {
            return Ok(DetResult {
                boxes: Vec::new(),
                n_raw_ge_floor: n_raw,
                n_after_nms: 0,
            });
        }
        let (r, dw, dh) = (lb.r as f32, lb.dw as f32, lb.dh as f32);
        let (fw, fh) = (crop.width as f32, crop.height as f32);
        let mut cands: Vec<DetCand> = Vec::new();
        for a in 0..anchors {
            let score = score_at(a);
            if score < CONF_FLOOR || score.is_nan() {
                continue;
            }
            let (cx, cy, w, h) = (
                raw[a],
                raw[anchors + a],
                raw[2 * anchors + a],
                raw[3 * anchors + a],
            );
            let mut bbox = [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0];
            bbox[0] = ((bbox[0] - dw) / r).clamp(0.0, fw);
            bbox[2] = ((bbox[2] - dw) / r).clamp(0.0, fw);
            bbox[1] = ((bbox[1] - dh) / r).clamp(0.0, fh);
            bbox[3] = ((bbox[3] - dh) / r).clamp(0.0, fh);
            cands.push(DetCand {
                score,
                bbox: bbox.map(f64::from),
            });
        }
        let keep = nms_cv2_quirk(&cands);
        let n_after_nms = keep.len();
        let mut order = keep;
        order.sort_by(|&a, &b| cands[b].score.total_cmp(&cands[a].score));
        order.truncate(TOPK);
        let boxes = order
            .into_iter()
            .filter(|&i| cands[i].score >= CONF_FLOOR)
            .map(|i| DetCand {
                score: cands[i].score,
                bbox: cands[i].bbox,
            })
            .collect();
        Ok(DetResult {
            boxes,
            n_raw_ge_floor: n_raw,
            n_after_nms,
        })
    }

    fn read_stretch(
        &mut self,
        crop: &crate::imageops::Rgb,
        stretch: f64,
    ) -> Result<(String, f64), String> {
        let tensor = ort::value::Tensor::from_array((
            [1usize, 3, crop::READER_H, crop::READER_W],
            reader_preprocess(crop, stretch),
        ))
        .map_err(|e| e.to_string())?;
        let outputs = self
            .reader
            .run(ort::inputs![tensor])
            .map_err(|e| e.to_string())?;
        let output = outputs
            .values()
            .next()
            .ok_or_else(|| "roundel reader returned no outputs".to_string())?;
        let (shape, raw) = output
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        let expected = selector::READER_POSITIONS * selector::READER_CLASSES;
        if shape.len() != 3
            || (shape[0] as usize) < 1
            || (shape[1] as usize) != selector::READER_POSITIONS
            || (shape[2] as usize) != selector::READER_CLASSES
            || raw.len() < expected
        {
            return Err(format!(
                "unexpected roundel reader output shape {:?} ({} values)",
                &shape[..],
                raw.len()
            ));
        }
        Ok(decode_logits(&raw[..expected]))
    }
}

/// NMS exactly as the reference ran it: `cv2.dnn.NMSBoxes` was handed
/// `[x0, y0, x1, y1]` boxes, which OpenCV reads as `[x, y, w, h]`, so the
/// "width" is `x1` and the "height" is `y1`. Greedy in descending score
/// order (stable), suppress when overlap > 0.7. Parity trap 1: replicate.
fn nms_cv2_quirk(cands: &[DetCand]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..cands.len()).collect();
    order.sort_by(|&a, &b| cands[b].score.total_cmp(&cands[a].score));
    let mut keep: Vec<usize> = Vec::new();
    for i in order {
        if keep
            .iter()
            .all(|&k| overlap_xywh(cands[i].bbox, cands[k].bbox) <= NMS_IOU)
        {
            keep.push(i);
        }
    }
    keep
}

fn overlap_xywh(a: [f64; 4], b: [f64; 4]) -> f64 {
    let iw = ((a[0] + a[2]).min(b[0] + b[2]) - a[0].max(b[0])).max(0.0);
    let ih = ((a[1] + a[3]).min(b[1] + b[3]) - a[1].max(b[1])).max(0.0);
    let inter = iw * ih;
    let union = a[2] * a[3] + b[2] * b[3] - inter;
    if union <= 2.220446049250313e-16 {
        1.0
    } else {
        inter / union
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cand(norm: &str, p: f64) -> Candidate {
        Candidate {
            bid: 0,
            det_src: DetSrc::Ours,
            det_conf: 0.5,
            det_rank: 0,
            rel_w: 0.1,
            rel_h: 0.1,
            reader: ReaderKind::Ours,
            text: norm.to_string(),
            norm: norm.to_string(),
            conf: 0.0,
            s_agree: 1.0,
            features: [0.0; 20],
            p,
        }
    }

    #[test]
    fn thresholds_are_the_ours_pair() {
        assert_eq!(DEFAULT_THRESHOLD, 0.68);
        assert_eq!(CONSERVATIVE_THRESHOLD, 0.84);
    }

    #[test]
    fn nms_quirk_suppresses_where_proper_iou_would_not() {
        // Two 10x10 boxes 5px apart in the lower right. Proper xyxy IoU is
        // 25/175 = 0.14 (both kept); the quirk rectangles are ~810x810 and
        // overlap 0.96 (second suppressed). The selector was fitted with
        // the quirk, so keep it.
        let cands = vec![
            DetCand {
                score: 0.9,
                bbox: [800.0, 800.0, 810.0, 810.0],
            },
            DetCand {
                score: 0.8,
                bbox: [805.0, 805.0, 815.0, 815.0],
            },
        ];
        let proper = |a: [f64; 4], b: [f64; 4]| {
            let iw = (a[2].min(b[2]) - a[0].max(b[0])).max(0.0);
            let ih = (a[3].min(b[3]) - a[1].max(b[1])).max(0.0);
            let inter = iw * ih;
            inter / ((a[2] - a[0]) * (a[3] - a[1]) + (b[2] - b[0]) * (b[3] - b[1]) - inter)
        };
        assert!(proper(cands[0].bbox, cands[1].bbox) < NMS_IOU);
        assert!(overlap_xywh(cands[0].bbox, cands[1].bbox) > NMS_IOU);
        assert_eq!(nms_cv2_quirk(&cands), vec![0]);

        // Far-apart boxes are both kept, best score first.
        let cands = vec![
            DetCand {
                score: 0.8,
                bbox: [500.0, 500.0, 600.0, 600.0],
            },
            DetCand {
                score: 0.9,
                bbox: [0.0, 0.0, 50.0, 50.0],
            },
        ];
        assert_eq!(nms_cv2_quirk(&cands), vec![1, 0]);
    }

    #[test]
    fn embedded_selector_parses_and_checks_feats() {
        let sel = Selector::parse(include_str!("roundel/selector_v5_ours.json"));
        assert!(sel.is_ok(), "{sel:?}");
        let good = include_str!("roundel/selector_v5_ours.json");
        let bad = good.replacen("\"has_text\"", "\"bogus\"", 1);
        assert!(Selector::parse(&bad).is_err());
    }

    #[test]
    fn choose_restricts_to_entry_list_and_abstains_below_threshold() {
        let reading = Reading {
            candidates: vec![cand("41", 0.90), cand("571", 0.30), cand("", 0.99)],
            ..Default::default()
        };
        // No list: best probability wins; the empty candidate never does.
        assert_eq!(
            reading.choose(None, DEFAULT_THRESHOLD),
            Some(Choice {
                number: "41".into(),
                p: 0.90
            })
        );
        // Listed: choice restricted, p unchanged (0.30 < 0.68 abstains). The
        // unlisted rival here is only just stronger, so the list decides.
        let listed = |n: &str| n == "571";
        let close = Reading {
            candidates: vec![cand("41", 0.35), cand("571", 0.30)],
            ..Default::default()
        };
        assert_eq!(close.choose(Some(&listed), DEFAULT_THRESHOLD), None);
        assert_eq!(
            close.choose(Some(&listed), 0.20),
            Some(Choice {
                number: "571".into(),
                p: 0.30
            })
        );
        // A list matching nothing abstains.
        let none = |_: &str| false;
        assert_eq!(reading.choose(Some(&none), 0.0), None);
        // No candidates at all.
        assert_eq!(Reading::default().choose(None, 0.0), None);
    }

    #[test]
    fn choose_abstains_when_an_unlisted_read_beats_the_listed_one_by_a_margin() {
        // #48: car 71 is missing from the list; its strong read must not be
        // dropped in favour of the weaker listed partial read 7.
        let reading = Reading {
            candidates: vec![cand("71", 0.97), cand("7", 0.85)],
            ..Default::default()
        };
        let listed = |n: &str| n == "7";
        assert_eq!(reading.choose(Some(&listed), DEFAULT_THRESHOLD), None);
        // Unrestricted, the strong unlisted read wins as before.
        assert_eq!(
            reading.choose(None, DEFAULT_THRESHOLD),
            Some(Choice {
                number: "71".into(),
                p: 0.97
            })
        );
        // A near tie still lets the list decide (margin 0.05 < 0.10).
        let close = Reading {
            candidates: vec![cand("71", 0.90), cand("7", 0.85)],
            ..Default::default()
        };
        assert_eq!(
            close.choose(Some(&listed), DEFAULT_THRESHOLD),
            Some(Choice {
                number: "7".into(),
                p: 0.85
            })
        );
    }

    #[test]
    fn choose_keeps_list_order_on_ties() {
        let reading = Reading {
            candidates: vec![cand("12", 0.5), cand("34", 0.5)],
            ..Default::default()
        };
        assert_eq!(
            reading.choose(None, 0.5).map(|c| c.number),
            Some("12".to_string())
        );
        assert_eq!(reading.choose(None, 0.51), None, "below threshold");
    }
}
