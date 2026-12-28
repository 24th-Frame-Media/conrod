//! The vehicle classifier: an ONNX backbone embedding plus a linear head,
//! answering one crop with a make/model class (and a generation for the
//! classes that have one) or nothing when the calibrated confidence is
//! below the head's abstain threshold.
//!
//! A tower/head pair supplies both halves: `backbone.onnx` + `head.json`
//! for the unified classifier, or the older DINOv2 tower/head pair. The
//! head records its input `width`/`height` (or the older square `edge`,
//! default 224) and whether crops are squashed or letterboxed; the embedding
//! width comes from the head weights. Rust and Python preprocessing must
//! stay identical (LANCZOS, ImageNet mean/std, unit-norm embedding).

use crate::detect::Device;
use crate::imageops::{Filter, Rgb};
use ort::ep;
use ort::session::Session;
use ort::value::Tensor;
use serde_json::Value;
use std::path::Path;

/// The tower input edge a head gets when it names no size at all.
pub const EDGE: usize = 224;
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const STD: [f32; 3] = [0.229, 0.224, 0.225];

/// One class in the head: the stable id, what to show, and the taxonomy facts
/// the UI can use. A VMMRdb class has no generation; a taxonomy class does.
#[derive(Debug, Clone, PartialEq)]
pub struct Class {
    pub id: String,
    pub kind: String,
    pub make: String,
    pub model: String,
    pub generation: Option<String>,
    pub display: String,
    pub source: String,
}

/// What the classifier answered about one crop.
#[derive(Debug, Clone, PartialEq)]
pub struct Prediction {
    pub class_id: String,
    pub kind: String,
    pub make: String,
    pub model: String,
    pub generation: Option<String>,
    pub label: String,
    /// Temperature-scaled top probability, 0..1.
    pub confidence: f32,
    /// The class's own top probability before calibration, for diagnostics.
    pub raw_confidence: f32,
}

/// How a crop is fitted to the tower's square input. A head trained on
/// squashed crops (the road head) must be fed squashes; a head trained on
/// letterboxed crops must see the same padding at inference, or a side-on race
/// car arrives three times wider than anything it learned on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Fit {
    #[default]
    Squash,
    Letterbox,
}

/// The linear head itself. Kept separate from the ONNX session so parsing and
/// the arithmetic are testable without a model file.
pub struct Head {
    pub classes: Vec<Class>,
    pub weights: Vec<Vec<f32>>,
    pub bias: Vec<f32>,
    pub temperature: f32,
    pub threshold: f32,
    pub fit: Fit,
    /// The tower input this head was fitted for. Older heads only carried a
    /// square `edge`; the trainer now writes a real width and height so a wide
    /// crop reaches the tower without being squashed into a square.
    pub width: usize,
    pub height: usize,
    /// Per-domain calibration: a race album and a road album want different
    /// abstain points for the same weights. Each entry is (temperature,
    /// threshold) keyed by domain, fitted on that domain's own val split.
    pub domains: Vec<(String, f32, f32)>,
    /// Optional two-level head: a make logit added to each class's own logit,
    /// so a new model competes inside its make instead of against every class.
    pub hierarchy: Option<Hierarchy>,
}

/// The make level of a hierarchical head. `class_make[i]` names the make a
/// class belongs to, so logits are `make_logit[class_make[i]] + class_logit[i]`,
/// which is exactly p(make) · p(model | make) after the softmax.
#[derive(Debug, Clone)]
pub struct Hierarchy {
    pub makes: Vec<String>,
    pub weights: Vec<Vec<f32>>,
    pub bias: Vec<f32>,
    pub class_make: Vec<usize>,
}

/// Scale a crop to fit inside `width` x `height` without distorting it, and
/// centre it on a neutral grey field. The padding colour is the one the
/// training pipeline uses.
fn fit_letterbox(image: &Rgb, width: usize, height: usize) -> Rgb {
    let (w, h) = (image.width, image.height);
    if width == 0 || height == 0 || w == 0 || h == 0 {
        return Rgb::new(width, height, vec![114u8; width * height * 3]);
    }
    let scale = (width as f32 / w as f32).min(height as f32 / h as f32);
    let nw = ((w as f32 * scale).round() as usize).clamp(1, width);
    let nh = ((h as f32 * scale).round() as usize).clamp(1, height);
    let scaled = image.resize(nw, nh, Filter::Lanczos);
    let (ox, oy) = ((width - nw) / 2, (height - nh) / 2);
    let mut out = Rgb::new(width, height, vec![114u8; width * height * 3]);
    for y in 0..nh {
        let src = y * nw * 3;
        let dst = ((y + oy) * width + ox) * 3;
        out.data[dst..dst + nw * 3].copy_from_slice(&scaled.data[src..src + nw * 3]);
    }
    out
}

impl Head {
    pub fn parse(text: &str) -> Result<Head, String> {
        let doc: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let classes: Vec<Class> = doc["classes"]
            .as_array()
            .ok_or("vehicle head has no classes")?
            .iter()
            .map(|row| Class {
                id: row["id"].as_str().unwrap_or_default().to_string(),
                kind: row["kind"].as_str().unwrap_or("car").to_string(),
                make: row["make"].as_str().unwrap_or_default().to_string(),
                model: row["model"].as_str().unwrap_or_default().to_string(),
                generation: row["generation"].as_str().map(str::to_owned),
                display: row["display"].as_str().unwrap_or_default().to_string(),
                source: row["source"].as_str().unwrap_or("taxonomy").to_string(),
            })
            .collect();
        if classes.is_empty() {
            return Err("vehicle head is empty".into());
        }
        let list = |key: &str| -> Result<Vec<Vec<f32>>, String> {
            doc[key]
                .as_array()
                .ok_or_else(|| format!("vehicle head has no {key}"))?
                .iter()
                .map(|row| {
                    row.as_array()
                        .ok_or_else(|| format!("{key} has a non-list row"))?
                        .iter()
                        .map(|v| {
                            v.as_f64()
                                .map(|x| x as f32)
                                .ok_or_else(|| format!("{key} holds a non-number"))
                        })
                        .collect()
                })
                .collect()
        };
        let weights = list("weights")?;
        let bias: Vec<f32> = doc["bias"]
            .as_array()
            .ok_or("vehicle head has no bias")?
            .iter()
            .map(|v| v.as_f64().unwrap_or(f64::NAN) as f32)
            .collect();
        if weights.len() != classes.len() || bias.len() != classes.len() {
            return Err(format!(
                "vehicle head is {} classes but weights/bias are {}/{}",
                classes.len(),
                weights.len(),
                bias.len()
            ));
        }
        let dim = weights[0].len();
        if dim == 0
            || weights
                .iter()
                .any(|row| row.len() != dim || row.iter().any(|w| !w.is_finite()))
            || bias.iter().any(|b| !b.is_finite())
        {
            return Err("vehicle head weights or bias are invalid".into());
        }
        let fit = match doc["preprocess"]["geometry"].as_str() {
            Some("letterbox") => Fit::Letterbox,
            _ => Fit::Squash,
        };
        // The old trainer wrote only a square `edge`; the new one adds a real
        // width and height (DINOv2 is patch-14, so they need not be equal).
        // Each axis falls back to the old key, then to the historic 224, so an
        // old head keeps exactly the input it always had.
        let size = |key: &str| {
            doc["preprocess"][key]
                .as_u64()
                .filter(|&v| v > 0)
                .map(|v| v as usize)
        };
        let edge = size("edge").unwrap_or(EDGE);
        let width = size("width").unwrap_or(edge);
        let height = size("height").unwrap_or(edge);
        let temperature = doc["temperature"].as_f64().unwrap_or(1.0) as f32;
        let threshold = doc["threshold"].as_f64().unwrap_or(0.5) as f32;
        if !temperature.is_finite() || temperature <= 0.0 {
            return Err("vehicle head has an invalid temperature".into());
        }
        if !threshold.is_finite() || !(0.0..=1.0).contains(&threshold) {
            return Err("vehicle head has an invalid threshold".into());
        }
        let hierarchy = match doc["hierarchy"].as_object() {
            Some(h) if !h.is_empty() => {
                let makes: Vec<String> = h["makes"]
                    .as_array()
                    .ok_or("hierarchy has no makes")?
                    .iter()
                    .map(|m| m.as_str().unwrap_or_default().to_string())
                    .collect();
                let weights: Vec<Vec<f32>> = h["weights"]
                    .as_array()
                    .ok_or("hierarchy has no weights")?
                    .iter()
                    .map(|row| {
                        row.as_array()
                            .map(|r| {
                                r.iter()
                                    .filter_map(|v| v.as_f64())
                                    .map(|v| v as f32)
                                    .collect()
                            })
                            .unwrap_or_default()
                    })
                    .collect();
                let bias: Vec<f32> = h["bias"]
                    .as_array()
                    .map(|b| {
                        b.iter()
                            .filter_map(|v| v.as_f64())
                            .map(|v| v as f32)
                            .collect()
                    })
                    .unwrap_or_else(|| vec![0.0; makes.len()]);
                let class_make: Vec<usize> = h["class_make"]
                    .as_array()
                    .ok_or("hierarchy has no class_make")?
                    .iter()
                    .map(|v| v.as_u64().unwrap_or(0) as usize)
                    .collect();
                if makes.is_empty() || class_make.len() != classes.len() {
                    return Err("hierarchy does not cover the classes".into());
                }
                Some(Hierarchy {
                    makes,
                    weights,
                    bias,
                    class_make,
                })
            }
            _ => None,
        };
        let mut domains = Vec::new();
        if let Some(map) = doc["domains"].as_object() {
            for (name, entry) in map {
                let t = entry["temperature"].as_f64().unwrap_or(temperature as f64) as f32;
                let th = entry["threshold"].as_f64().unwrap_or(threshold as f64) as f32;
                if t.is_finite() && t > 0.0 && th.is_finite() && (0.0..=1.0).contains(&th) {
                    domains.push((name.clone(), t, th));
                }
            }
        }
        Ok(Head {
            classes,
            weights,
            bias,
            temperature,
            threshold,
            fit,
            width,
            height,
            domains,
            hierarchy,
        })
    }

    /// The calibration to use for a domain ("motorsport", "meet", "road"), or
    /// the head's own numbers when that domain was never fitted.
    pub fn calibration(&self, domain: &str) -> (f32, f32) {
        self.domains
            .iter()
            .find(|(name, _, _)| name == domain)
            .map_or((self.temperature, self.threshold), |(_, t, th)| (*t, *th))
    }

    /// The tower input this head was fitted for, in pixels.
    pub fn input_size(&self) -> (usize, usize) {
        (self.width, self.height)
    }

    /// Fit one crop to this head's input box, before normalisation.
    fn fit_image(&self, image: &Rgb) -> Rgb {
        match self.fit {
            Fit::Squash => image.resize(self.width, self.height, Filter::Lanczos),
            Fit::Letterbox => fit_letterbox(image, self.width, self.height),
        }
    }

    /// One crop as the tower's input: NCHW floats at this head's own size.
    fn input(&self, image: &Rgb) -> ([usize; 4], Vec<f32>) {
        let fitted = self.fit_image(image);
        let plane = self.width * self.height;
        let mut data = vec![0f32; 3 * plane];
        for (i, px) in fitted.data.as_chunks::<3>().0.iter().enumerate() {
            for c in 0..3 {
                data[c * plane + i] = (f32::from(px[c]) / 255.0 - MEAN[c]) / STD[c];
            }
        }
        ([1, 3, self.height, self.width], data)
    }

    /// The top class for one embedding, or `None` when the calibrated answer is
    /// below the abstain threshold.
    pub fn classify(&self, embedding: &[f32]) -> Option<Prediction> {
        self.classify_in(embedding, "")
    }

    pub fn classify_in(&self, embedding: &[f32], domain: &str) -> Option<Prediction> {
        let dim = self.weights.first().map(Vec::len).unwrap_or(0);
        if embedding.len() != dim || dim == 0 || embedding.iter().any(|x| !x.is_finite()) {
            return None;
        }
        // A hierarchical head adds the make's logit to each of its models'
        // logits: one make decision, then a model decision inside that make.
        let make_logits: Option<Vec<f32>> = self.hierarchy.as_ref().map(|h| {
            h.weights
                .iter()
                .enumerate()
                .map(|(i, row)| {
                    let mut z = h.bias.get(i).copied().unwrap_or(0.0);
                    for (w, x) in row.iter().zip(embedding) {
                        z += w * x;
                    }
                    z
                })
                .collect()
        });
        let mut logits = Vec::with_capacity(self.classes.len());
        for (i, (row, bias)) in self.weights.iter().zip(&self.bias).enumerate() {
            let mut z = *bias;
            for (w, x) in row.iter().zip(embedding) {
                z += w * x;
            }
            if let (Some(h), Some(makes)) = (self.hierarchy.as_ref(), make_logits.as_ref()) {
                z += makes
                    .get(h.class_make.get(i).copied().unwrap_or(0))
                    .copied()
                    .unwrap_or(0.0);
            }
            if !z.is_finite() {
                return None;
            }
            logits.push(z);
        }
        let (temperature, threshold) = self.calibration(domain);
        let raw = softmax(&logits, 1.0);
        let calibrated = softmax(&logits, temperature);
        let (top, &raw_conf) = raw.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        let (top_cal, &confidence) = calibrated
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))?;
        if !raw_conf.is_finite()
            || !confidence.is_finite()
            || top != top_cal
            || confidence < threshold
        {
            return None;
        }
        let class = self.classes.get(top)?;
        Some(Prediction {
            class_id: class.id.clone(),
            kind: class.kind.clone(),
            make: class.make.clone(),
            model: class.model.clone(),
            generation: class.generation.clone(),
            label: class.display.clone(),
            confidence,
            raw_confidence: raw_conf,
        })
    }
}

fn softmax(logits: &[f32], temperature: f32) -> Vec<f32> {
    if logits.is_empty()
        || !temperature.is_finite()
        || temperature <= 0.0
        || logits.iter().any(|z| !z.is_finite())
    {
        return vec![0.0; logits.len()];
    }
    let max = logits.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    let mut sum = 0.0f32;
    let mut out: Vec<f32> = logits
        .iter()
        .map(|&z| {
            let e = ((z - max) / temperature).exp();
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

/// A prototype index: one or more example embeddings per class, answered by
/// cosine similarity. It is how the long tail grows without retraining: ten
/// photos of a rare car become ten vectors, and the trained head is untouched.
/// The JSON is `{"temperature", "threshold", "classes": [...], "vectors":
/// [{"class": i, "embedding": [...]}]}` in the same class shape as a head.
#[derive(Debug, Clone)]
pub struct Prototypes {
    classes: Vec<Class>,
    vectors: Vec<(usize, Vec<f32>)>,
    temperature: f32,
    threshold: f32,
    /// The cosine a crop must reach before the index may answer at all. Without
    /// it a one-class index would answer every crop with confidence 1.0, since
    /// a softmax over a single class is always certain.
    min_similarity: f32,
}

impl Prototypes {
    pub fn parse(text: &str) -> Result<Prototypes, String> {
        let doc: Value = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let classes: Vec<Class> = doc["classes"]
            .as_array()
            .ok_or("prototypes have no classes")?
            .iter()
            .map(|row| Class {
                id: row["id"].as_str().unwrap_or_default().to_string(),
                kind: row["kind"].as_str().unwrap_or("car").to_string(),
                make: row["make"].as_str().unwrap_or_default().to_string(),
                model: row["model"].as_str().unwrap_or_default().to_string(),
                generation: row["generation"].as_str().map(str::to_owned),
                display: row["display"].as_str().unwrap_or_default().to_string(),
                source: row["source"].as_str().unwrap_or("prototype").to_string(),
            })
            .collect();
        if classes.is_empty() {
            return Err("prototypes are empty".into());
        }
        let mut vectors = Vec::new();
        for row in doc["vectors"]
            .as_array()
            .ok_or("prototypes have no vectors")?
        {
            let class = row["class"].as_u64().ok_or("prototype without a class")? as usize;
            if class >= classes.len() {
                return Err("prototype class is out of range".into());
            }
            let values: Vec<f32> = row["embedding"]
                .as_array()
                .ok_or("prototype without an embedding")?
                .iter()
                .filter_map(|v| v.as_f64())
                .map(|v| v as f32)
                .collect();
            let unit = unit(&values);
            if unit.is_empty() {
                continue;
            }
            vectors.push((class, unit));
        }
        if vectors.is_empty() {
            return Err("prototypes have no usable vectors".into());
        }
        let temperature = doc["temperature"].as_f64().unwrap_or(0.05) as f32;
        let threshold = doc["threshold"].as_f64().unwrap_or(0.7) as f32;
        let min_similarity = doc["min_similarity"].as_f64().unwrap_or(0.5) as f32;
        if !temperature.is_finite()
            || temperature <= 0.0
            || !threshold.is_finite()
            || !(0.0..=1.0).contains(&threshold)
            || !min_similarity.is_finite()
        {
            return Err("prototypes have invalid calibration parameters".into());
        }
        Ok(Prototypes {
            classes,
            vectors,
            temperature,
            threshold,
            min_similarity,
        })
    }

    pub fn len(&self) -> usize {
        self.classes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.classes.is_empty()
    }

    /// Add a class from a handful of example embeddings. Returns its index.
    /// Nothing is retrained: this is the whole point of the index.
    pub fn add(&mut self, class: Class, examples: &[Vec<f32>]) -> usize {
        let index = self.classes.len();
        self.classes.push(class);
        for example in examples {
            let unit = unit(example);
            if !unit.is_empty() {
                self.vectors.push((index, unit));
            }
        }
        index
    }

    /// The best class by cosine similarity, or `None` when the calibrated
    /// answer is below the index's own abstain threshold.
    pub fn classify(&self, embedding: &[f32]) -> Option<Prediction> {
        let query = unit(embedding);
        if query.is_empty() {
            return None;
        }
        let mut best = vec![f32::NEG_INFINITY; self.classes.len()];
        for (class, vector) in &self.vectors {
            if vector.len() != query.len() {
                continue;
            }
            let dot: f32 = vector.iter().zip(&query).map(|(a, b)| a * b).sum();
            if dot.is_finite() && dot > best[*class] {
                best[*class] = dot;
            }
        }
        let scores: Vec<f32> = best
            .iter()
            .map(|v| if v.is_finite() { *v } else { 0.0 })
            .collect();
        let raw = softmax(&scores, 1.0);
        let calibrated = softmax(&scores, self.temperature);
        let (top, &raw_conf) = raw.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))?;
        let (top_cal, &confidence) = calibrated
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))?;
        if best.get(top).copied().unwrap_or(0.0) < self.min_similarity {
            return None;
        }
        if !raw_conf.is_finite()
            || !confidence.is_finite()
            || top != top_cal
            || confidence < self.threshold
        {
            return None;
        }
        let class = self.classes.get(top)?;
        Some(Prediction {
            class_id: class.id.clone(),
            kind: class.kind.clone(),
            make: class.make.clone(),
            model: class.model.clone(),
            generation: class.generation.clone(),
            label: class.display.clone(),
            confidence,
            raw_confidence: raw_conf,
        })
    }
}

/// A unit-length copy of a vector, or an empty vector when it carries no signal.
fn unit(values: &[f32]) -> Vec<f32> {
    let norm = values.iter().map(|v| v * v).sum::<f32>().sqrt();
    if !norm.is_finite() || norm <= 0.0 {
        return Vec::new();
    }
    values.iter().map(|v| v / norm).collect()
}

pub struct VehicleClassifier {
    session: Session,
    head: Head,
    prototypes: Option<Prototypes>,
    domain: String,
    pub device: &'static str,
}

impl VehicleClassifier {
    pub fn load(tower: &Path, head: &Path, device: Device) -> Result<VehicleClassifier, String> {
        let text = std::fs::read_to_string(head).map_err(|e| e.to_string())?;
        let head = Head::parse(&text)?;
        let open = |gpu: bool| -> Result<Session, String> {
            let builder = Session::builder().map_err(|e| e.to_string())?;
            if gpu {
                return crate::detect::open_gpu_session(builder, tower);
            }
            // The identify stage runs a few vision workers; 4 threads each
            // keeps one crop near 200 ms without starving the other lanes.
            let builder = builder
                .with_intra_threads(4)
                .map_err(|e| e.to_string())?
                .with_execution_providers([ep::CPU::default().build()]);
            builder
                .map_err(|e| e.to_string())?
                .commit_from_file(tower)
                .map_err(|e| e.to_string())
        };
        match device {
            Device::Cpu => Ok(VehicleClassifier {
                session: open(false)?,
                head,
                prototypes: None,
                domain: String::new(),
                device: "CPU",
            }),
            Device::DirectMl => Ok(VehicleClassifier {
                session: open(true)?,
                head,
                prototypes: None,
                domain: String::new(),
                device: crate::detect::GPU_EP_NAME,
            }),
            Device::Auto => {
                let gpu = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| open(true)));
                match gpu {
                    Ok(Ok(session)) => Ok(VehicleClassifier {
                        session,
                        head,
                        prototypes: None,
                        domain: String::new(),
                        device: crate::detect::GPU_EP_NAME,
                    }),
                    Ok(Err(_)) | Err(_) => Ok(VehicleClassifier {
                        session: open(false)?,
                        head,
                        prototypes: None,
                        domain: String::new(),
                        device: "CPU",
                    }),
                }
            }
        }
    }

    pub fn head(&self) -> &Head {
        &self.head
    }

    /// Load the prototype index beside the head. Absent means "off", never an
    /// error; a broken file is reported so the scan still runs.
    pub fn attach_prototypes(&mut self, path: &Path) -> Result<(), String> {
        let text = std::fs::read_to_string(path).map_err(|e| e.to_string())?;
        self.prototypes = Some(Prototypes::parse(&text)?);
        Ok(())
    }

    pub fn prototypes(&self) -> Option<&Prototypes> {
        self.prototypes.as_ref()
    }

    /// Say which domain this album belongs to ("motorsport", "meet", "road") so
    /// the head uses that domain's calibration.
    pub fn set_domain(&mut self, domain: &str) {
        self.domain.clear();
        self.domain.push_str(domain);
    }

    /// One crop, one answer, or `None` when the head abstains. An ONNX failure
    /// is an `Err`; callers treat it as "no classifier answer", never a scan
    /// error.
    pub fn classify(&mut self, image: &Rgb) -> Result<Option<Prediction>, String> {
        if image.width == 0 || image.height == 0 {
            return Ok(None);
        }
        let embedding = self.embed(image)?;
        let head = self.head.classify_in(&embedding, &self.domain);
        let proto = self
            .prototypes
            .as_ref()
            .and_then(|index| index.classify(&embedding));
        // Whichever is surer wins; a prototype answer is a real answer, not a
        // fallback the head can outvote with a weaker class.
        Ok(match (head, proto) {
            (Some(a), Some(b)) => Some(if b.confidence > a.confidence { b } else { a }),
            (a, b) => a.or(b),
        })
    }

    fn embed(&mut self, image: &Rgb) -> Result<Vec<f32>, String> {
        let (shape, data) = self.head.input(image);
        let tensor = Tensor::from_array((shape, data)).map_err(|e| e.to_string())?;
        let outputs = self
            .session
            .run(ort::inputs![tensor])
            .map_err(|e| e.to_string())?;
        crate::similarity::extract_cls_embedding(&outputs)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn head_json(n: usize, dim: usize) -> String {
        let classes: Vec<Value> = (0..n)
            .map(|i| {
                serde_json::json!({
                    "id": format!("c{i}"), "kind": "car", "make": "Ford",
                    "model": format!("M{i}"), "generation": null,
                    "display": format!("Ford M{i}"), "source": "vmmr"
                })
            })
            .collect();
        let weights: Vec<Vec<f32>> = (0..n)
            .map(|i| {
                let mut row = vec![0.0; dim];
                row[i % dim] = 1.0;
                row
            })
            .collect();
        serde_json::json!({
            "temperature": 1.0, "threshold": 0.6,
            "classes": classes, "weights": weights, "bias": vec![0.0; n]
        })
        .to_string()
    }

    /// A small non-uniform crop: a flat image would hide a wrong resize.
    fn synthetic_image() -> Rgb {
        let (w, h) = (60, 20);
        let mut data = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                data.push((x * 4) as u8);
                data.push((y * 11) as u8);
                data.push(((x + y) * 2) as u8);
            }
        }
        Rgb::new(w, h, data)
    }

    /// The 224 square squash every old head used, kept here as the reference
    /// the new code must reproduce byte for byte.
    fn legacy_squash(image: &Rgb) -> Rgb {
        image.resize(EDGE, EDGE, Filter::Lanczos)
    }

    #[test]
    fn a_hierarchical_head_lets_the_make_outvote_a_strong_model_logit() {
        // Two makes, two models each. The flat class logits favour class 2
        // (make 0) over class 3 (make 1); the make level prefers make 1, so the
        // hierarchical head answers class 3 where the flat one answers class 2.
        let doc = serde_json::json!({
            "temperature": 0.5, "threshold": 0.4,
            "classes": [
                {"id":"a0","kind":"car","make":"Ford","model":"Falcon","generation":null,"display":"Ford Falcon","source":"app"},
                {"id":"a1","kind":"car","make":"Ford","model":"Falcon X","generation":null,"display":"Ford Falcon X","source":"app"},
                {"id":"a2","kind":"car","make":"Ford","model":"Mustang","generation":null,"display":"Ford Mustang","source":"app"},
                {"id":"b3","kind":"car","make":"Holden","model":"Commodore VK","generation":null,"display":"Holden Commodore VK","source":"app"}
            ],
            "weights": [
                [0.5,0.0,0.0,0.0], [0.4,0.0,0.0,0.0],
                [1.2,0.0,0.0,0.0], [0.9,0.0,0.0,0.0]
            ],
            "bias": [0.0,0.0,0.0,0.0],
            "hierarchy": {
                "makes": ["ford","holden"],
                "weights": [[0.0,0.0,0.0,0.0],[1.0,0.0,0.0,0.0]],
                "bias": [0.0,0.0],
                "class_make": [0,0,0,1]
            }
        });
        let head = Head::parse(&doc.to_string()).unwrap();
        assert!(head.hierarchy.is_some());
        let mut e = vec![1.0f32, 0.0, 0.0, 0.0];
        e = unit(&e);
        let p = head.classify_in(&e, "").expect("an answer");
        assert_eq!(p.class_id, "b3", "the make level decides between the makes");

        // Without the hierarchy the tie falls to the shared class logit, which
        // is the dilution this exists to stop.
        let mut flat = serde_json::from_value::<Value>(doc).unwrap();
        flat["hierarchy"] = serde_json::json!({});
        let flat = Head::parse(&flat.to_string()).unwrap();
        let p = flat.classify_in(&e, "").expect("an answer");
        assert_eq!(
            p.class_id, "a2",
            "a flat head can only use the class logits"
        );
    }

    #[test]
    fn a_domain_calibration_overrides_the_head_defaults() {
        let json: Value = serde_json::from_str(&head_json(2, 4)).unwrap();
        let mut doc = json.clone();
        doc["domains"] = serde_json::json!({
            "motorsport": {"temperature": 0.5, "threshold": 0.9},
            "meet": {"temperature": 0.7, "threshold": 0.5}
        });
        let head = Head::parse(&doc.to_string()).unwrap();
        assert_eq!(head.calibration("motorsport"), (0.5, 0.9));
        assert_eq!(head.calibration("meet"), (0.7, 0.5));
        assert_eq!(
            head.calibration("road"),
            (1.0, 0.6),
            "unfitted domain keeps the head default"
        );
        // The same embedding answers in one domain and abstains in another:
        // that is the point of calibrating a race album differently.
        let mut e = vec![0.0f32; 4];
        e[0] = 1.0;
        assert!(head.classify_in(&e, "meet").is_some());
        assert!(head.classify_in(&e, "motorsport").is_none());
    }

    #[test]
    fn a_prototype_index_answers_and_takes_a_new_class_at_runtime() {
        let doc = serde_json::json!({
            "temperature": 0.05, "threshold": 0.7,
            "classes": [
                {"id":"p1","kind":"car","make":"Ford","model":"Falcon","generation":null,
                 "display":"Ford Falcon","source":"app"},
                {"id":"p2","kind":"car","make":"Holden","model":"Commodore","generation":null,
                 "display":"Holden Commodore","source":"app"}
            ],
            "vectors": [
                {"class":0,"embedding":[1.0,0.0,0.0,0.0]},
                {"class":1,"embedding":[0.0,1.0,0.0,0.0]}
            ]
        });
        let mut index = Prototypes::parse(&doc.to_string()).unwrap();
        assert_eq!(index.len(), 2);
        let falcon = index.classify(&[0.9, 0.1, 0.0, 0.0]).expect("a Falcon");
        assert_eq!(falcon.class_id, "p1");
        assert_eq!(falcon.make, "Ford");

        // Ten photos of a rare car become prototypes; nothing is retrained and
        // the very next crop answers with the new class.
        index.add(
            Class {
                id: "p3".into(),
                kind: "car".into(),
                make: "Nissan".into(),
                model: "Silvia".into(),
                generation: None,
                display: "Nissan Silvia".into(),
                source: "app".into(),
            },
            &[vec![0.0, 0.0, 1.0, 0.0], vec![0.0, 0.05, 0.99, 0.0]],
        );
        assert_eq!(index.len(), 3);
        let silvia = index.classify(&[0.0, 0.0, 1.0, 0.05]).expect("a Silvia");
        assert_eq!(silvia.class_id, "p3");
        // Nothing near any prototype abstains instead of picking the nearest,
        // even when there is a single class (a one-class softmax is certain).
        assert!(index.classify(&[0.0, 0.0, 0.0, 1.0]).is_none());
        let mut solo = Prototypes::parse(&doc.to_string()).unwrap();
        solo.classes.truncate(1);
        solo.vectors.retain(|(c, _)| *c == 0);
        assert!(
            solo.classify(&[0.0, 0.0, 0.0, 1.0]).is_none(),
            "the cosine floor holds"
        );
        assert!(solo.classify(&[1.0, 0.0, 0.0, 0.0]).is_some());
    }

    #[test]
    fn a_letterbox_fit_pads_a_wide_crop_instead_of_stretching_it() {
        // A 3:1 crop must keep the car's proportions and gain grey bars, which
        // is what a race crop looks like after the tower's own 224 square.
        let wide = Rgb::new(60, 20, vec![200u8; 60 * 20 * 3]);
        let fit = fit_letterbox(&wide, 32, 32);
        assert_eq!((fit.width, fit.height), (32, 32));
        let at = |x: usize, y: usize| &fit.data[(y * 32 + x) * 3..(y * 32 + x) * 3 + 3];
        assert_eq!(
            at(16, 16),
            &[200, 200, 200],
            "the crop fills the middle band"
        );
        assert_eq!(at(16, 1), &[114, 114, 114], "the top bar is padding");
        assert_eq!(at(16, 30), &[114, 114, 114], "the bottom bar is padding");
        // The head's own default keeps the road head's squash.
        let squash = Head::parse(&head_json(2, 4)).unwrap();
        assert_eq!(squash.fit, Fit::Squash);
        let json: Value = serde_json::from_str(&head_json(2, 4)).unwrap();
        let mut doc = json.clone();
        doc["preprocess"] = serde_json::json!({ "geometry": "letterbox" });
        assert_eq!(Head::parse(&doc.to_string()).unwrap().fit, Fit::Letterbox);
    }

    #[test]
    fn an_old_head_keeps_the_224_square_input() {
        let mut doc: Value = serde_json::from_str(&head_json(2, 4)).unwrap();
        doc["preprocess"] = serde_json::json!({
            "edge": 224, "resize": "lanczos",
            "mean": [0.485, 0.456, 0.406], "std": [0.229, 0.224, 0.225],
            "normalise": true
        });
        let head = Head::parse(&doc.to_string()).unwrap();
        assert_eq!(head.fit, Fit::Squash);
        assert_eq!(head.input_size(), (224, 224));
        let image = synthetic_image();
        assert_eq!(
            head.fit_image(&image).data,
            legacy_squash(&image).data,
            "an old head's pixels are unchanged"
        );
        let (shape, planes) = head.input(&image);
        assert_eq!(shape, [1, 3, 224, 224]);
        assert_eq!(planes.len(), 3 * 224 * 224);
        // No preprocess block at all is the same 224 square.
        let bare = Head::parse(&head_json(2, 4)).unwrap();
        assert_eq!(bare.input_size(), (224, 224));
    }

    #[test]
    fn a_head_without_width_and_height_falls_back_to_edge() {
        let mut doc: Value = serde_json::from_str(&head_json(2, 4)).unwrap();
        doc["preprocess"] = serde_json::json!({ "edge": 448 });
        assert_eq!(
            Head::parse(&doc.to_string()).unwrap().input_size(),
            (448, 448)
        );
        // One axis named, the other still follows the old key.
        doc["preprocess"] = serde_json::json!({ "edge": 224, "width": 448 });
        assert_eq!(
            Head::parse(&doc.to_string()).unwrap().input_size(),
            (448, 224)
        );
    }

    #[test]
    fn a_wide_letterbox_head_pads_to_its_own_width_and_height() {
        let mut doc: Value = serde_json::from_str(&head_json(2, 4)).unwrap();
        // New keys the Rust side does not read must not upset the parse.
        doc["tower_base"] = serde_json::json!("facebook/dinov2-base");
        doc["preprocess"] = serde_json::json!({
            "edge": 224, "width": 448, "height": 224, "resize": "lanczos",
            "geometry": "letterbox",
            "mean": [0.485, 0.456, 0.406], "std": [0.229, 0.224, 0.225],
            "normalise": true
        });
        let head = Head::parse(&doc.to_string()).unwrap();
        assert_eq!(head.input_size(), (448, 224));
        assert_eq!(head.fit, Fit::Letterbox);
        let image = synthetic_image(); // 60x20
        let fitted = head.fit_image(&image);
        assert_eq!((fitted.width, fitted.height), (448, 224));
        let at = |x: usize, y: usize| &fitted.data[(y * 448 + x) * 3..(y * 448 + x) * 3 + 3];
        // scale = min(448/60, 224/20): full width, 149 rows, 37 rows on top.
        assert_eq!(at(10, 0), &[114, 114, 114], "top bar is padding");
        assert_eq!(at(10, 36), &[114, 114, 114], "last padded row");
        assert_ne!(at(10, 37), &[114, 114, 114], "content starts here");
        assert_eq!(at(10, 223), &[114, 114, 114], "bottom bar is padding");
        assert_ne!(at(0, 112), &[114, 114, 114], "content spans the full width");
        let (shape, planes) = head.input(&image);
        assert_eq!(shape, [1, 3, 224, 448]);
        assert_eq!(planes.len(), 3 * 224 * 448);
    }

    #[test]
    fn a_wide_squash_head_stretches_to_its_own_shape() {
        let mut doc: Value = serde_json::from_str(&head_json(2, 4)).unwrap();
        doc["preprocess"] =
            serde_json::json!({ "width": 448, "height": 224, "geometry": "squash" });
        let head = Head::parse(&doc.to_string()).unwrap();
        assert_eq!(head.fit, Fit::Squash);
        let image = synthetic_image();
        assert_eq!(
            head.fit_image(&image).data,
            image.resize(448, 224, Filter::Lanczos).data
        );
        let (shape, planes) = head.input(&image);
        assert_eq!(shape, [1, 3, 224, 448]);
        assert_eq!(planes.len(), 3 * 224 * 448);
    }

    #[test]
    fn a_head_parses_and_abstains_below_its_threshold() {
        let head = Head::parse(&head_json(2, 4)).unwrap();
        assert_eq!(head.classes.len(), 2);
        let mut e = vec![0.0; 4];
        e[0] = 1.0;
        let p = head.classify(&e).expect("one class should win");
        assert_eq!(p.class_id, "c0");
        assert!(p.confidence > 0.5);
        // A flat embedding is a coin toss: below 0.5, so no answer.
        assert!(head.classify(&[0.0; 4]).is_none());
    }

    #[test]
    fn a_head_with_mismatched_rows_is_refused() {
        let mut doc: Value = serde_json::from_str(&head_json(2, 4)).unwrap();
        doc["weights"][1] = serde_json::json!([1.0, 2.0]);
        assert!(Head::parse(&doc.to_string()).is_err());
        doc["bias"] = serde_json::json!([0.0]);
        assert!(Head::parse(&doc.to_string()).is_err());
    }

    #[test]
    fn temperature_softens_or_sharpens_the_same_logits() {
        let warm = softmax(&[2.0, 0.0], 2.0);
        let cold = softmax(&[2.0, 0.0], 0.5);
        assert!(cold[0] > warm[0]);
        assert!((warm.iter().sum::<f32>() - 1.0).abs() < 1e-6);
    }

    // Parity test (#59): local fixtures only, never in the repo. The dir
    // holds backbone.onnx, head.json, reference.json (array of {"width",
    // "height","rgb","embedding","logits","top1"}; rgb = raw interleaved
    // RGB in the same dir; logits = flat dot+bias). Run:
    //   CONROD_VEHICLE_PARITY=<dir> cargo test -p conrod-vision \
    //     vehicle_parity -- --ignored --nocapture
    // CONROD_VEHICLE_GPU=1 selects the GPU provider strictly (no fallback).
    fn cosine(a: &[f32], b: &[f32]) -> Option<f64> {
        if a.is_empty() || a.len() != b.len() {
            return None;
        }
        let (mut d, mut x, mut y) = (0f64, 0f64, 0f64);
        for (p, q) in a.iter().zip(b) {
            if !p.is_finite() || !q.is_finite() {
                return None;
            }
            d += f64::from(*p) * f64::from(*q);
            x += f64::from(*p) * f64::from(*p);
            y += f64::from(*q) * f64::from(*q);
        }
        (x > 0.0 && y > 0.0).then(|| d / (x.sqrt() * y.sqrt()))
    }

    fn floats(row: &Value, key: &str) -> Vec<f32> {
        row[key]
            .as_array()
            .expect(key)
            .iter()
            .map(|v| v.as_f64().expect(key) as f32)
            .collect()
    }

    #[test]
    #[ignore = "requires local vehicle parity fixtures"]
    fn vehicle_parity_python() {
        let dir = std::path::PathBuf::from(
            std::env::var_os("CONROD_VEHICLE_PARITY").expect("set CONROD_VEHICLE_PARITY=<dir>"),
        );
        let gpu = std::env::var("CONROD_VEHICLE_GPU").is_ok_and(|v| v == "1");
        let (tower, head, reference) = (
            dir.join("backbone.onnx"),
            dir.join("head.json"),
            dir.join("reference.json"),
        );
        for path in [&tower, &head, &reference] {
            assert!(path.is_file(), "missing fixture: {}", path.display());
        }
        let text = std::fs::read_to_string(&reference).expect("read reference.json");
        let doc: Value = serde_json::from_str(&text).expect("parse reference.json");
        let rows = doc.as_array().expect("reference.json must be an array");
        assert!(!rows.is_empty(), "reference.json is empty");
        let mut cases = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let (w, h) = (
                row["width"].as_u64().expect("width") as usize,
                row["height"].as_u64().expect("height") as usize,
            );
            let name = row["rgb"].as_str().expect("rgb");
            assert_eq!(
                std::path::Path::new(name).components().count(),
                1,
                "case {i}: rgb must be a plain filename"
            );
            let bytes = std::fs::read(dir.join(name)).expect("read rgb");
            assert_eq!(bytes.len(), w * h * 3, "case {i}: rgb size");
            cases.push((
                format!("[{i}] {name}"),
                Rgb::new(w, h, bytes),
                floats(row, "embedding"),
                floats(row, "logits"),
                row["top1"].as_str().expect("top1").to_owned(),
            ));
        }
        let mut classifier = VehicleClassifier::load(
            &tower,
            &head,
            if gpu { Device::DirectMl } else { Device::Cpu },
        )
        .expect("load vehicle classifier (strict device, no fallback)");
        assert_eq!(
            classifier.device == "CPU",
            !gpu,
            "device must not fall back"
        );
        assert!(
            classifier.prototypes().is_none(),
            "parity attaches no prototypes"
        );
        let (domains, classes, dim) = {
            let head = classifier.head();
            let mut names = vec![String::new()];
            names.extend(head.domains.iter().map(|(n, _, _)| n.clone()));
            (
                names,
                head.classes
                    .iter()
                    .map(|c| c.id.clone())
                    .collect::<Vec<_>>(),
                head.weights[0].len(),
            )
        };
        let argmax = |v: &[f32]| {
            v.iter()
                .enumerate()
                .max_by(|a, b| a.1.total_cmp(b.1))
                .map(|(i, _)| i)
        };
        assert_eq!((classes.len(), dim), (1301, 768));
        for (label, _, emb, logits, top1) in &cases {
            assert_eq!(emb.len(), dim, "{label}: embedding length");
            assert_eq!(logits.len(), classes.len(), "{label}: logits length");
            assert_eq!(
                classes[argmax(logits).expect("logits")],
                *top1,
                "{label}: reference top1"
            );
        }
        classifier.embed(&cases[0].1).expect("warmup embed");
        for (label, image, emb_ref, logits_ref, top1) in &cases {
            let emb = classifier.embed(image).expect("embed");
            let head = classifier.head();
            let logits: Vec<f32> = head
                .weights
                .iter()
                .zip(&head.bias)
                .map(|(w, b)| b + w.iter().zip(&emb).map(|(p, q)| p * q).sum::<f32>())
                .collect();
            let ec = cosine(&emb, emb_ref).expect("embedding cosine");
            let lc = cosine(&logits, logits_ref).expect("logits cosine");
            assert!(
                ec >= 0.9999 && lc >= 0.9999,
                "{label}: embedding cosine {ec:.6}, logits cosine {lc:.6}"
            );
            assert_eq!(
                classes[argmax(&logits).expect("logits")],
                *top1,
                "{label}: rust top1"
            );
            let mut default_expected = false;
            for domain in &domains {
                let (temp, thresh) = head.calibration(domain);
                let conf = softmax(logits_ref, temp)
                    .iter()
                    .copied()
                    .fold(f32::NEG_INFINITY, f32::max);
                let expected = conf >= thresh;
                if domain.is_empty() {
                    default_expected = expected;
                }
                match (expected, head.classify_in(&emb, domain)) {
                    (true, Some(p)) => assert_eq!(p.class_id, *top1, "{label} domain {domain:?}"),
                    (true, None) => panic!("{label} domain {domain:?}: abstained, ref conf {conf:.6} >= {thresh:.6}"),
                    (false, Some(p)) => panic!("{label} domain {domain:?}: answered {:?}, ref conf {conf:.6} < {thresh:.6}", p.class_id),
                    (false, None) => {}
                }
            }
            let started = std::time::Instant::now();
            let pred = classifier.classify(image).expect("classify");
            let ms = started.elapsed().as_secs_f64() * 1000.0;
            eprintln!("{label} {}x{} embedding_cos={ec:.6} logits_cos={lc:.6} top1={top1} classify={ms:.1}ms answer={:?}", image.width, image.height, pred.as_ref().map(|p| &p.class_id));
            match (default_expected, &pred) {
                (true, Some(p)) => assert_eq!(p.class_id, *top1, "{label}: classify"),
                (true, None) => panic!("{label}: classify abstained, want {top1}"),
                (false, Some(p)) => panic!(
                    "{label}: classify answered {:?}, want abstention",
                    p.class_id
                ),
                (false, None) => {}
            }
        }
    }
}
