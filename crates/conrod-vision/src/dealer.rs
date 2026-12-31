//! Experimental Dealership Shot Tagger ONNX inference (`kapsikkum/conrod-dealer`).
//!
//! Uses `crate::detect::open_session` so Linux WebGPU Vulkan preflight and
//! `EnvironmentPin` safety match every other ONNX model in the crate.

use crate::detect::Device;
use crate::imageops::{Filter, Rgb};
use conrod_core::dealer::{
    is_side_required, DealerTag, DealerTagCandidate, DealerTagFlags, DEFAULT_TEMP_TAG, FLAGS,
    FLAG_THRESHOLD,
};
use ort::session::Session;
use ort::value::Tensor;
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

pub const DEFAULT_WIDTH: usize = 512;
pub const DEFAULT_HEIGHT: usize = 512;
pub const DEFAULT_PAD_RGB: [u8; 3] = [124, 116, 104];
pub const DEFAULT_INPUT_NAME: &str = "pixel_values";

#[derive(Debug, Clone)]
pub struct DealerConfig {
    pub preprocess: PreprocessConfig,
    pub tta: TtaConfig,
    pub outputs: OutputsConfig,
    pub tags: Vec<String>,
    pub side_required_tags: Vec<String>,
    pub flags: Vec<String>,
    pub side_role_mapping: Option<SideRoleMapping>,
    pub tag_metadata: Vec<ConfigTagMeta>,
}

#[derive(Debug, Clone)]
pub struct PreprocessConfig {
    pub input_name: String,
    pub width: usize,
    pub height: usize,
    pub pad_rgb: [u8; 3],
    pub rescale: f32,
    pub mean: [f32; 3],
    pub std: [f32; 3],
}

#[derive(Debug, Clone)]
pub struct TtaConfig {
    pub enabled: bool,
    pub side_logit_swap_on_flip: bool,
}

impl Default for TtaConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            side_logit_swap_on_flip: true,
        }
    }
}

#[derive(Debug, Clone)]
pub struct OutputsConfig {
    pub tag_logits: TagLogitsConfig,
    pub side_logits: SideLogitsConfig,
    pub flag_logits: FlagLogitsConfig,
}

#[derive(Debug, Clone)]
pub struct TagLogitsConfig {
    pub temperature: f32,
}

#[derive(Debug, Clone)]
pub struct SideLogitsConfig {
    pub labels: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct FlagLogitsConfig {
    pub labels: Vec<String>,
    pub thresholds: HashMap<String, f32>,
}

#[derive(Debug, Clone)]
pub struct SideRoleMapping {
    pub default_hand: Option<String>,
    pub rhd: HashMap<String, String>,
    pub lhd: HashMap<String, String>,
}

#[derive(Debug, Clone)]
pub struct ConfigTagMeta {
    pub id: String,
    pub group: String,
    pub side_required: bool,
    pub xmp_keyword: String,
    pub definition: String,
}

fn str_list(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn f32_triplet(v: &Value, default: [f32; 3]) -> [f32; 3] {
    match v.as_array() {
        Some(arr) if arr.len() >= 3 => [
            arr[0].as_f64().unwrap_or(default[0] as f64) as f32,
            arr[1].as_f64().unwrap_or(default[1] as f64) as f32,
            arr[2].as_f64().unwrap_or(default[2] as f64) as f32,
        ],
        _ => default,
    }
}

fn u8_triplet(v: &Value, default: [u8; 3]) -> [u8; 3] {
    match v.as_array() {
        Some(arr) if arr.len() >= 3 => [
            arr[0].as_u64().unwrap_or(default[0] as u64).min(255) as u8,
            arr[1].as_u64().unwrap_or(default[1] as u64).min(255) as u8,
            arr[2].as_u64().unwrap_or(default[2] as u64).min(255) as u8,
        ],
        _ => default,
    }
}

fn str_map(v: &Value) -> HashMap<String, String> {
    v.as_object()
        .map(|obj| {
            obj.iter()
                .filter_map(|(k, val)| Some((k.clone(), val.as_str()?.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

impl DealerConfig {
    pub fn parse(text: &str) -> Result<Self, String> {
        let doc: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let tags = str_list(&doc["tags"]);
        if tags.is_empty() {
            return Err("dealer tagger config has no tags".into());
        }
        let pre = &doc["preprocess"];
        let input_name = pre["input_name"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or(DEFAULT_INPUT_NAME)
            .to_string();
        let width = pre["width"].as_u64().unwrap_or(DEFAULT_WIDTH as u64) as usize;
        let height = pre["height"].as_u64().unwrap_or(DEFAULT_HEIGHT as u64) as usize;
        let pad_rgb = u8_triplet(&pre["pad_rgb"], DEFAULT_PAD_RGB);
        let rescale = pre["rescale"].as_f64().unwrap_or(1.0 / 255.0) as f32;
        let mean = f32_triplet(&pre["mean"], [0.5, 0.5, 0.5]);
        let std = f32_triplet(&pre["std"], [0.5, 0.5, 0.5]);
        if width == 0 || height == 0 {
            return Err("dealer tagger config has zero input size".into());
        }
        if std.iter().any(|&s| !s.is_finite() || s <= 0.0) {
            return Err("dealer tagger config has invalid std".into());
        }

        let tta_v = &doc["tta"];
        let tta = TtaConfig {
            enabled: tta_v["enabled"].as_bool().unwrap_or(true),
            side_logit_swap_on_flip: tta_v["side_logit_swap_on_flip"].as_bool().unwrap_or(true),
        };

        let out_v = &doc["outputs"];
        let temperature = out_v["tag_logits"]["temperature"]
            .as_f64()
            .unwrap_or(f64::from(DEFAULT_TEMP_TAG)) as f32;
        if !temperature.is_finite() || temperature <= 0.0 {
            return Err("dealer tagger config has invalid temperature".into());
        }
        let side_labels = {
            let parsed = str_list(&out_v["side_logits"]["labels"]);
            if parsed.is_empty() {
                vec!["L".to_string(), "R".to_string()]
            } else {
                parsed
            }
        };
        let flag_labels = {
            let parsed = str_list(&out_v["flag_logits"]["labels"]);
            if parsed.is_empty() {
                FLAGS.iter().map(|s| (*s).to_string()).collect()
            } else {
                parsed
            }
        };
        let thresholds = out_v["flag_logits"]["thresholds"]
            .as_object()
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| Some((k.clone(), v.as_f64()? as f32)))
                    .collect()
            })
            .unwrap_or_default();

        let side_role_mapping = doc["side_role_mapping"].as_object().map(|obj| {
            let val = Value::Object(obj.clone());
            SideRoleMapping {
                default_hand: obj
                    .get("default_hand")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                rhd: str_map(&val["RHD"]),
                lhd: str_map(&val["LHD"]),
            }
        });
        let tag_metadata = doc["tag_metadata"]
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(|row| {
                        Some(ConfigTagMeta {
                            id: row["id"].as_str()?.to_string(),
                            group: row["group"].as_str().unwrap_or_default().to_string(),
                            side_required: row["side_required"].as_bool().unwrap_or(false),
                            xmp_keyword: row["xmp_keyword"]
                                .as_str()
                                .unwrap_or_default()
                                .to_string(),
                            definition: row["definition"].as_str().unwrap_or_default().to_string(),
                        })
                    })
                    .collect()
            })
            .unwrap_or_default();

        Ok(Self {
            preprocess: PreprocessConfig {
                input_name,
                width,
                height,
                pad_rgb,
                rescale,
                mean,
                std,
            },
            tta,
            outputs: OutputsConfig {
                tag_logits: TagLogitsConfig { temperature },
                side_logits: SideLogitsConfig {
                    labels: side_labels,
                },
                flag_logits: FlagLogitsConfig {
                    labels: flag_labels,
                    thresholds,
                },
            },
            tags,
            side_required_tags: str_list(&doc["side_required_tags"]),
            flags: str_list(&doc["flags"]),
            side_role_mapping,
            tag_metadata,
        })
    }

    fn flag_threshold(&self, name: &str) -> f32 {
        self.outputs
            .flag_logits
            .thresholds
            .get(name)
            .copied()
            .filter(|t| t.is_finite())
            .unwrap_or(FLAG_THRESHOLD)
    }

    fn needs_side(&self, tag: &str) -> bool {
        if self.side_required_tags.is_empty() {
            is_side_required(tag)
        } else {
            self.side_required_tags.iter().any(|t| t == tag)
        }
    }

    /// Look up XMP keyword from the loaded config, falling back to the built-in table.
    pub fn xmp_keyword(&self, tag: &str) -> Option<String> {
        self.tag_metadata
            .iter()
            .find(|m| m.id == tag)
            .map(|m| m.xmp_keyword.clone())
            .or_else(|| conrod_core::dealer::tag_meta(tag).map(|m| m.xmp_keyword.to_string()))
    }
}

/// Letterbox `image` into `width x height` using bicubic resampling, centred
/// on `pad_rgb` (`(124, 116, 104)` for `conrod-dealer`).
pub fn letterbox_rgb(image: &Rgb, width: usize, height: usize, pad_rgb: [u8; 3]) -> Rgb {
    let mut data = Vec::with_capacity(width * height * 3);
    for _ in 0..(width * height) {
        data.extend_from_slice(&pad_rgb);
    }
    let mut out = Rgb::new(width, height, data);
    if width == 0 || height == 0 || image.width == 0 || image.height == 0 {
        return out;
    }
    let s = (width as f32 / image.width as f32).min(height as f32 / image.height as f32);
    let nw = ((image.width as f32 * s).round() as usize).clamp(1, width);
    let nh = ((image.height as f32 * s).round() as usize).clamp(1, height);
    let resized = if (nw, nh) == (image.width, image.height) {
        image.clone()
    } else {
        image.resize(nw, nh, Filter::Bicubic)
    };
    let ox = (width - nw) / 2;
    let oy = (height - nh) / 2;
    for y in 0..nh {
        let src = y * nw * 3;
        let dst = ((y + oy) * width + ox) * 3;
        out.data[dst..dst + nw * 3].copy_from_slice(&resized.data[src..src + nw * 3]);
    }
    out
}

/// Convert an RGB image into NCHW `float32` normalized by `(px * rescale - mean) / std`.
pub fn normalize_nchw(rgb: &Rgb, rescale: f32, mean: [f32; 3], std: [f32; 3]) -> Vec<f32> {
    let plane = rgb.width * rgb.height;
    let mut out = vec![0.0f32; 3 * plane];
    for (i, px) in rgb.data.as_chunks::<3>().0.iter().enumerate() {
        for c in 0..3 {
            out[c * plane + i] = (f32::from(px[c]) * rescale - mean[c]) / std[c];
        }
    }
    out
}

/// Build the `[batch, 3, H, W]` tensor payload (`batch=2` with `[orig, hflip]` when `use_tta`).
pub fn build_input(image: &Rgb, cfg: &DealerConfig, use_tta: bool) -> ([usize; 4], Vec<f32>) {
    let p = &cfg.preprocess;
    let lb = letterbox_rgb(image, p.width, p.height, p.pad_rgb);
    let mut batch = normalize_nchw(&lb, p.rescale, p.mean, p.std);
    if use_tta {
        let flipped = lb.flip_horizontal();
        batch.extend(normalize_nchw(&flipped, p.rescale, p.mean, p.std));
        ([2, 3, p.height, p.width], batch)
    } else {
        ([1, 3, p.height, p.width], batch)
    }
}

/// Combine batch-2 TTA logits by averaging `tag_logits` and `flag_logits`, and
/// swapping `[L, R] -> [R, L]` on `side_b1` before averaging when `swap_side`.
pub fn combine_tta_logits(
    tag_b0: &[f32],
    tag_b1: &[f32],
    side_b0: &[f32],
    side_b1: &[f32],
    flag_b0: &[f32],
    flag_b1: &[f32],
    swap_side: bool,
) -> (Vec<f32>, Vec<f32>, Vec<f32>) {
    let tag_avg: Vec<f32> = tag_b0
        .iter()
        .zip(tag_b1)
        .map(|(a, b)| 0.5 * (a + b))
        .collect();
    let flag_avg: Vec<f32> = flag_b0
        .iter()
        .zip(flag_b1)
        .map(|(a, b)| 0.5 * (a + b))
        .collect();
    let side_avg = if swap_side && side_b0.len() >= 2 && side_b1.len() >= 2 {
        vec![
            0.5 * (side_b0[0] + side_b1[1]),
            0.5 * (side_b0[1] + side_b1[0]),
        ]
    } else {
        side_b0
            .iter()
            .zip(side_b1)
            .map(|(a, b)| 0.5 * (a + b))
            .collect()
    };
    (tag_avg, side_avg, flag_avg)
}

pub fn softmax_temp(logits: &[f32], temperature: f32) -> Vec<f32> {
    if logits.is_empty()
        || !temperature.is_finite()
        || temperature <= 0.0
        || logits.iter().any(|v| !v.is_finite())
    {
        return vec![0.0; logits.len()];
    }
    let scaled: Vec<f32> = logits.iter().map(|v| v / temperature).collect();
    let max = scaled.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0f32;
    let mut out: Vec<f32> = scaled
        .iter()
        .map(|v| {
            let e = (v - max).exp();
            sum += e;
            e
        })
        .collect();
    if sum.is_finite() && sum > 0.0 {
        for v in &mut out {
            *v /= sum;
        }
    }
    out
}

pub fn sigmoid(x: f32) -> f32 {
    if x >= 0.0 {
        let z = (-x).exp();
        1.0 / (1.0 + z)
    } else {
        let z = x.exp();
        z / (1.0 + z)
    }
}

/// Decode averaged logits into a [`DealerTag`] with top-3 candidates, optional
/// physical side (`"L"` / `"R"`), and thresholded flags.
pub fn postprocess(
    tag_logits: &[f32],
    side_logits: &[f32],
    flag_logits: &[f32],
    cfg: &DealerConfig,
) -> Result<DealerTag, String> {
    if tag_logits.len() != cfg.tags.len() {
        return Err(format!(
            "tag_logits length {} != {} tags",
            tag_logits.len(),
            cfg.tags.len()
        ));
    }
    let probs = softmax_temp(tag_logits, cfg.outputs.tag_logits.temperature);
    let mut ranked: Vec<(usize, f32)> = probs.iter().copied().enumerate().collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1));
    let (top_idx, top_prob) = ranked[0];
    let top_tag = cfg.tags[top_idx].clone();
    let top3: Vec<DealerTagCandidate> = ranked
        .iter()
        .take(3)
        .map(|&(idx, prob)| DealerTagCandidate {
            tag: cfg.tags[idx].clone(),
            prob,
        })
        .collect();

    let (side, side_prob) = if cfg.needs_side(&top_tag) && side_logits.len() >= 2 {
        let side_probs = softmax_temp(&side_logits[..2], 1.0);
        let (idx, &p) = side_probs
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap();
        let label = cfg
            .outputs
            .side_logits
            .labels
            .get(idx)
            .cloned()
            .unwrap_or_else(|| if idx == 0 { "L" } else { "R" }.to_string());
        (Some(label), Some(p))
    } else {
        (None, None)
    };

    let flag_labels = if cfg.outputs.flag_logits.labels.is_empty() {
        cfg.flags.clone()
    } else {
        cfg.outputs.flag_logits.labels.clone()
    };
    let mut flags = DealerTagFlags::default();
    for (idx, name) in flag_labels.iter().enumerate() {
        let Some(&logit) = flag_logits.get(idx) else {
            continue;
        };
        let on = sigmoid(logit) >= cfg.flag_threshold(name);
        match name.as_str() {
            "plate_visible" => flags.plate_visible = on,
            "reflection" => flags.reflection = on,
            "people" => flags.people = on,
            _ => {}
        }
    }

    Ok(DealerTag {
        tag: top_tag,
        prob: top_prob,
        side,
        side_prob,
        flags,
        top3,
        confirmed: false,
    })
}

pub struct DealerTagger {
    session: Session,
    config: DealerConfig,
    pub device: &'static str,
}

impl DealerTagger {
    pub fn load(model: &Path, config: &Path, device: Device) -> Result<Self, String> {
        let text = std::fs::read_to_string(config).map_err(|e| e.to_string())?;
        let config = DealerConfig::parse(&text)?;
        let (session, device) = crate::detect::open_session(model, device)?;
        Ok(Self {
            session,
            config,
            device,
        })
    }

    pub fn config(&self) -> &DealerConfig {
        &self.config
    }

    pub fn is_gpu(&self) -> bool {
        self.device != "CPU"
    }

    /// Resolve the `dealer_tagger_tta` setting: `"on"` -> true, `"off"` -> false,
    /// `"auto"` -> true on GPU, false on CPU.
    pub fn resolve_tta(&self, setting: &str) -> bool {
        match conrod_core::settings::dealer_tagger_tta_word(setting) {
            conrod_core::settings::DEALER_TTA_ON => true,
            conrod_core::settings::DEALER_TTA_OFF => false,
            _ => self.is_gpu(),
        }
    }

    /// Run dealership shot-angle classification on one upright RGB frame.
    pub fn tag(&mut self, image: &Rgb, use_tta: bool) -> Result<DealerTag, String> {
        if image.width == 0 || image.height == 0 {
            return Err("cannot tag an empty image".into());
        }
        let tta = use_tta && self.config.tta.enabled;
        let (shape, data) = build_input(image, &self.config, tta);
        let tensor = Tensor::from_array((shape, data)).map_err(|e| e.to_string())?;
        let input_name = self.config.preprocess.input_name.clone();
        let outputs = self
            .session
            .run(ort::inputs![input_name.as_str() => tensor])
            .map_err(|e| e.to_string())?;

        let extract = |name: &str, fallback_idx: usize| -> Result<(Vec<i64>, Vec<f32>), String> {
            let from_ref = |value: &ort::value::Value| -> Result<(Vec<i64>, Vec<f32>), String> {
                let (s, raw) = value
                    .try_extract_tensor::<f32>()
                    .map_err(|e| e.to_string())?;
                Ok((s.iter().copied().collect(), raw.to_vec()))
            };
            if let Some(value) = outputs.get(name) {
                return from_ref(value);
            }
            if let Some(value) = outputs.values().nth(fallback_idx) {
                return from_ref(&value);
            }
            Err(format!("dealer tagger output '{name}' missing"))
        };

        let (_, tag_raw) = extract("tag_logits", 0)?;
        let (_, side_raw) = extract("side_logits", 1)?;
        let (_, flag_raw) = extract("flag_logits", 2)?;

        let n_tags = self.config.tags.len();
        let n_side = 2usize;
        let n_flags = self
            .config
            .outputs
            .flag_logits
            .labels
            .len()
            .max(FLAGS.len());
        if tta {
            if tag_raw.len() < n_tags * 2
                || side_raw.len() < n_side * 2
                || flag_raw.len() < n_flags * 2
            {
                return Err("dealer tagger TTA output truncated".into());
            }
            let (tag_l, side_l, flag_l) = combine_tta_logits(
                &tag_raw[..n_tags],
                &tag_raw[n_tags..n_tags * 2],
                &side_raw[..n_side],
                &side_raw[n_side..n_side * 2],
                &flag_raw[..n_flags],
                &flag_raw[n_flags..n_flags * 2],
                self.config.tta.side_logit_swap_on_flip,
            );
            postprocess(&tag_l, &side_l, &flag_l, &self.config)
        } else {
            if tag_raw.len() < n_tags || side_raw.len() < n_side || flag_raw.len() < n_flags {
                return Err("dealer tagger output truncated".into());
            }
            postprocess(
                &tag_raw[..n_tags],
                &side_raw[..n_side],
                &flag_raw[..n_flags],
                &self.config,
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_config() -> DealerConfig {
        let json = r#"{
          "preprocess": {
            "input_name": "pixel_values",
            "width": 512,
            "height": 512,
            "pad_rgb": [124, 116, 104],
            "rescale": 0.00392156862745098,
            "mean": [0.5, 0.5, 0.5],
            "std": [0.5, 0.5, 0.5]
          },
          "tta": {
            "enabled": true,
            "batch_size": 2,
            "side_logit_swap_on_flip": true
          },
          "outputs": {
            "tag_logits": { "index": 0, "temperature": 0.8109 },
            "side_logits": { "index": 1, "labels": ["L", "R"] },
            "flag_logits": {
              "index": 2,
              "labels": ["plate_visible", "reflection", "people"],
              "thresholds": { "plate_visible": 0.5, "reflection": 0.5, "people": 0.5 }
            }
          },
          "tags": ["ext_front", "ext_front34", "ext_side", "ext_rear34"],
          "side_required_tags": ["ext_front34", "ext_side", "ext_rear34"],
          "flags": ["plate_visible", "reflection", "people"],
          "side_role_mapping": {
            "default_hand": "RHD",
            "RHD": { "L": "Passenger", "R": "Driver" },
            "LHD": { "L": "Driver", "R": "Passenger" }
          },
          "tag_metadata": [
            {"id": "ext_front", "group": "exterior", "side_required": false, "xmp_keyword": "Dealer|Exterior|Front"},
            {"id": "ext_front34", "group": "exterior", "side_required": true, "xmp_keyword": "Dealer|Exterior|Front 3/4"},
            {"id": "ext_side", "group": "exterior", "side_required": true, "xmp_keyword": "Dealer|Exterior|Side"},
            {"id": "ext_rear34", "group": "exterior", "side_required": true, "xmp_keyword": "Dealer|Exterior|Rear 3/4"}
          ]
        }"#;
        DealerConfig::parse(json).unwrap()
    }

    #[test]
    fn parses_real_config_schema_and_rejects_bad_temp() {
        let cfg = sample_config();
        assert_eq!(cfg.preprocess.input_name, "pixel_values");
        assert_eq!(cfg.preprocess.pad_rgb, [124, 116, 104]);
        assert!((cfg.outputs.tag_logits.temperature - 0.8109).abs() < 1e-6);
        assert!(cfg.tta.side_logit_swap_on_flip);
        assert_eq!(
            cfg.xmp_keyword("ext_front34").as_deref(),
            Some("Dealer|Exterior|Front 3/4")
        );
        let bad = r#"{"preprocess":{},"outputs":{"tag_logits":{"temperature":0.0},"side_logits":{},"flag_logits":{}},"tags":["ext_front"]}"#;
        assert!(DealerConfig::parse(bad).is_err());
    }

    #[test]
    fn letterbox_centres_and_uses_exact_pad_colour() {
        // 1000x500 landscape -> resized 512x256, centred at (0, 128).
        let img = Rgb::new(1000, 500, [255u8, 0, 128].repeat(1000 * 500));
        let lb = letterbox_rgb(&img, 512, 512, DEFAULT_PAD_RGB);
        assert_eq!((lb.width, lb.height), (512, 512));
        // Top padding row (y = 0) and bottom padding row (y = 511) are pad_rgb.
        assert_eq!(&lb.data[0..3], &[124, 116, 104]);
        let bot = (511 * 512 + 256) * 3;
        assert_eq!(&lb.data[bot..bot + 3], &[124, 116, 104]);
        // Row 127 is pad, row 128 is inside resized image.
        let before = (127 * 512 + 256) * 3;
        let inside = (128 * 512 + 256) * 3;
        assert_eq!(&lb.data[before..before + 3], &[124, 116, 104]);
        assert_eq!(&lb.data[inside..inside + 3], &[255, 0, 128]);
    }

    #[test]
    fn normalization_maps_u8_to_minus_one_through_one() {
        let img = Rgb::new(2, 1, vec![0, 127, 255, 255, 0, 127]);
        let out = normalize_nchw(&img, 1.0 / 255.0, [0.5; 3], [0.5; 3]);
        // Plane size = 2: [R0, R1, G0, G1, B0, B1]
        assert!((out[0] - (-1.0)).abs() < 1e-6);
        assert!((out[1] - 1.0).abs() < 1e-6);
        assert!((out[2] - ((127.0 / 255.0 - 0.5) / 0.5)).abs() < 1e-6);
        assert!((out[3] - (-1.0)).abs() < 1e-6);
        assert!((out[4] - 1.0).abs() < 1e-6);
    }

    #[test]
    fn tta_stacks_hflip_and_swaps_side_logits() {
        let cfg = sample_config();
        let img = Rgb::new(4, 4, (0..48).map(|i| (i * 5) as u8).collect());
        let (shape, data) = build_input(&img, &cfg, true);
        assert_eq!(shape, [2, 3, 512, 512]);
        let single_len = 3 * 512 * 512;
        assert_eq!(data.len(), 2 * single_len);
        // Second batch item's top-left pixel equals first item's top-right pixel.
        assert!((data[single_len] - data[511]).abs() < 1e-6);

        let (tag_avg, side_avg, flag_avg) = combine_tta_logits(
            &[1.0, 3.0],
            &[3.0, 5.0],
            &[2.0, 0.0], // orig: L=2, R=0
            &[0.0, 4.0], // flipped: L=0, R=4 -> swapped to [4, 0]
            &[1.0, -1.0, 0.0],
            &[-1.0, 3.0, 2.0],
            true,
        );
        assert_eq!(tag_avg, vec![2.0, 4.0]);
        assert_eq!(side_avg, vec![3.0, 0.0]);
        assert_eq!(flag_avg, vec![0.0, 1.0, 1.0]);
    }

    #[test]
    fn postprocess_applies_temp_softmax_side_gate_and_flags() {
        let cfg = sample_config();
        let tag_logits = [0.2f32, 2.5, 0.5, 0.1];
        let side_logits = [-1.0f32, 2.0]; // R
        let flag_logits = [0.0f32, -0.1, 1.2]; // sigmoid(0)=0.5 -> true, -0.1 -> false, 1.2 -> true
        let res = postprocess(&tag_logits, &side_logits, &flag_logits, &cfg).unwrap();
        let expected_probs = softmax_temp(&tag_logits, 0.8109);
        assert_eq!(res.tag, "ext_front34");
        assert!((res.prob - expected_probs[1]).abs() < 1e-6);
        assert_eq!(res.side.as_deref(), Some("R"));
        assert_eq!(res.top3.len(), 3);
        assert_eq!(res.top3[0].tag, "ext_front34");
        assert_eq!(res.top3[1].tag, "ext_side");
        assert!(res.flags.plate_visible);
        assert!(!res.flags.reflection);
        assert!(res.flags.people);
        assert!(!res.confirmed);

        // Side is suppressed for tags outside side_required_tags.
        let front = postprocess(&[4.0, 0.0, 0.0, 0.0], &side_logits, &flag_logits, &cfg).unwrap();
        assert_eq!(front.tag, "ext_front");
        assert_eq!(front.side, None);
        assert_eq!(front.side_prob, None);
    }

    #[test]
    fn full_38_tag_config_matches_builtin_table() {
        let tags: Vec<&str> = conrod_core::dealer::TAG_META.iter().map(|m| m.id).collect();
        assert_eq!(tags.len(), 38);
        assert!(tags.contains(&"ext_front34"));
        assert!(tags.contains(&"oth_parts"));
    }
}
