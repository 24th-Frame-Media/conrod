//! The 20-feature logistic selector, stretch vote, and reader decode.
//! Feature order and the reader-confidence quirk (spec section 4, trap 2)
//! are fitted constants: do not "fix" them without a refit.

use super::{Candidate, DetSrc, ReaderKind};
use std::collections::HashMap;

/// Feature names in table order; the embedded selector JSON must match.
pub(super) const FEATS: [&str; 20] = [
    "has_text",
    "conf",
    "det_conf",
    "src_ours",
    "reader_ours",
    "agree",
    "pattern",
    "all_digits",
    "n_chars",
    "votes",
    "rel_h",
    "rel_w",
    "log_aspect",
    "rank",
    "conf_x_agree",
    "conf_x_ours",
    "conf_rank",
    "is_max_vote",
    "votes_frac",
    "s_agree",
];

const PATTERN_CHARSET: &str = "0123456789ABCDEFGHIJKLMNOPRSTVX";

/// PARSeq ids 1..=94 map to this string in order; id 0 is `[E]`.
const READER_CHARSET: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";

pub(super) const READER_POSITIONS: usize = 26;
pub(super) const READER_CLASSES: usize = 95;

/// Uppercase, keep ASCII letters and digits only.
pub fn normalise(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

fn pattern_ok(norm: &str) -> f64 {
    let len = norm.len();
    if !(1..=4).contains(&len) || !norm.bytes().any(|b| b.is_ascii_digit()) {
        return 0.0;
    }
    if norm.bytes().any(|b| !PATTERN_CHARSET.contains(b as char)) {
        return 0.0;
    }
    f64::from(norm.bytes().filter(|b| b.is_ascii_alphabetic()).count() <= 2)
}

#[derive(Debug, Clone)]
pub(super) struct Selector {
    w: [f32; 20],
    mu: [f32; 20],
    sd: [f32; 20],
    b: f64,
}

fn array20(v: &serde_json::Value, key: &str) -> Result<[f32; 20], String> {
    let arr = v
        .get(key)
        .and_then(|x| x.as_array())
        .ok_or_else(|| format!("selector JSON: '{key}' is not an array"))?;
    if arr.len() != 20 {
        return Err(format!(
            "selector JSON: '{key}' has {} entries, want 20",
            arr.len()
        ));
    }
    let mut out = [0f32; 20];
    for (i, x) in arr.iter().enumerate() {
        out[i] = x
            .as_f64()
            .ok_or_else(|| format!("selector JSON: '{key}[{i}]' is not a number"))?
            as f32;
    }
    Ok(out)
}

impl Selector {
    pub(super) fn parse(text: &str) -> Result<Selector, String> {
        let v: serde_json::Value =
            serde_json::from_str(text).map_err(|e| format!("selector JSON: {e}"))?;
        let feats: Vec<&str> = v
            .get("feats")
            .and_then(|x| x.as_array())
            .ok_or_else(|| "selector JSON: 'feats' is not an array".to_string())?
            .iter()
            .filter_map(|x| x.as_str())
            .collect();
        if feats != FEATS {
            return Err("selector JSON: feats do not match the feature table order".into());
        }
        Ok(Selector {
            w: array20(&v, "w")?,
            mu: array20(&v, "mu")?,
            sd: array20(&v, "sd")?,
            b: v.get("b")
                .and_then(|x| x.as_f64())
                .ok_or_else(|| "selector JSON: 'b' is not a number".to_string())?,
        })
    }

    /// Logistic score for one candidate's 20 features.
    pub(super) fn probability(&self, features: &[f32; 20]) -> f64 {
        let mut z = self.b;
        for i in 0..20 {
            let x = (f64::from(features[i]) - f64::from(self.mu[i])) / f64::from(self.sd[i]);
            z += x * f64::from(self.w[i]);
        }
        1.0 / (1.0 + (-z.clamp(-30.0, 30.0)).exp())
    }
}

/// The 20 features per candidate (spec section 7), as float32 rows.
/// Empty-norm candidates count toward `n` (conf_rank, votes_frac).
pub(super) fn features(cands: &[Candidate]) -> Vec<[f32; 20]> {
    let n = cands.len();
    let mut votes: HashMap<&str, usize> = HashMap::new();
    for c in cands {
        if !c.norm.is_empty() {
            *votes.entry(&c.norm).or_insert(0) += 1;
        }
    }
    let max_vote = votes.values().copied().max().unwrap_or(0);
    let mut by_conf: Vec<usize> = (0..n).collect();
    by_conf.sort_by(|&a, &b| cands[b].conf.total_cmp(&cands[a].conf));
    let mut conf_rank = vec![0f64; n];
    for (pos, &idx) in by_conf.iter().enumerate() {
        conf_rank[idx] = pos as f64 / (n.saturating_sub(1).max(1) as f64);
    }
    cands
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let norm = &c.norm;
            let has = !norm.is_empty();
            let agree = has
                && cands
                    .iter()
                    .any(|o| o.bid == c.bid && o.reader != c.reader && o.norm == *norm);
            let w = c.rel_w.max(1e-3);
            let h = c.rel_h.max(1e-3);
            let reader_ours = c.reader == ReaderKind::Ours;
            let vote = if has {
                votes.get(norm.as_str()).copied().unwrap_or(0)
            } else {
                0
            };
            let raw: [f64; 20] = [
                f64::from(has),
                c.conf,
                if c.det_src == DetSrc::Ours {
                    c.det_conf
                } else {
                    0.0
                },
                f64::from(c.det_src == DetSrc::Ours),
                f64::from(reader_ours),
                f64::from(agree),
                pattern_ok(norm),
                f64::from(has && norm.bytes().all(|b| b.is_ascii_digit())),
                norm.len().min(8) as f64 / 8.0,
                if has {
                    (1.0 + (vote as f64 - 1.0).max(0.0)).ln()
                } else {
                    0.0
                },
                h,
                w,
                (w / h).ln(),
                c.det_rank.min(5) as f64 / 5.0,
                c.conf * f64::from(agree),
                c.conf * f64::from(reader_ours),
                conf_rank[i],
                f64::from(has && vote == max_vote && max_vote > 1),
                if has {
                    vote as f64 / (n.max(1) as f64)
                } else {
                    0.0
                },
                c.s_agree,
            ];
            let mut row = [0f32; 20];
            for (j, v) in raw.iter().enumerate() {
                row[j] = *v as f32;
            }
            row
        })
        .collect()
}

/// Aggregate the three stretch reads of one box.
/// Winner by summed conf, ties to the string seen first; `text` is the
/// winner's first raw text, `conf` the mean of its confs, `s_agree` its
/// share of *all* reads (empty ones included in the denominator).
pub(super) fn vote(reads: &[(String, f64)]) -> (String, f64, f64) {
    struct Agg {
        norm: String,
        weight: f64,
        confs: Vec<f64>,
        first_text: String,
    }
    let mut agg: Vec<Agg> = Vec::new();
    for (text, conf) in reads {
        let norm = normalise(text);
        if norm.is_empty() {
            continue;
        }
        match agg.iter_mut().find(|a| a.norm == norm) {
            Some(a) => {
                a.weight += conf;
                a.confs.push(*conf);
            }
            None => agg.push(Agg {
                norm,
                weight: *conf,
                confs: vec![*conf],
                first_text: text.clone(),
            }),
        }
    }
    if agg.is_empty() {
        return (String::new(), 0.0, 0.0);
    }
    // Strict-greater scan: ties keep the string seen first (Rust's max_by
    // would keep the last).
    let mut best = &agg[0];
    for a in &agg[1..] {
        if a.weight > best.weight {
            best = a;
        }
    }
    let conf = best.confs.iter().sum::<f64>() / best.confs.len() as f64;
    (
        best.first_text.clone(),
        conf,
        best.confs.len() as f64 / reads.len() as f64,
    )
}

/// Greedy decode of `[26, 95]` logits. Confidence replicates the reference
/// `exp(max_logit) * softmax_max` (see module doc) -- not a probability.
pub(super) fn decode_logits(logits: &[f32]) -> (String, f64) {
    debug_assert_eq!(READER_CHARSET.len(), 94);
    let mut text = String::new();
    let mut sum = 0.0f64;
    let mut count = 0usize;
    for pos in 0..READER_POSITIONS {
        let row = &logits[pos * READER_CLASSES..(pos + 1) * READER_CLASSES];
        let mut best_id = 0usize;
        let mut best = f32::NEG_INFINITY;
        for (id, &v) in row.iter().enumerate() {
            if v > best {
                best = v;
                best_id = id;
            }
        }
        if best_id == 0 {
            break;
        }
        let mut denom = 0.0f32;
        for &v in row {
            denom += (v - best).exp();
        }
        let lp = best - denom.ln();
        sum += f64::from(lp.exp());
        count += 1;
        text.push(READER_CHARSET[best_id - 1] as char);
    }
    let conf = if count > 0 { sum / count as f64 } else { 0.0 };
    (text, conf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::roundel::{Candidate, DetSrc, ReaderKind};

    fn cand(
        bid: usize,
        det_src: DetSrc,
        det_conf: f64,
        det_rank: usize,
        rel_w: f64,
        rel_h: f64,
        reader: ReaderKind,
        norm: &str,
        conf: f64,
        s_agree: f64,
    ) -> Candidate {
        Candidate {
            bid,
            det_src,
            det_conf,
            det_rank,
            rel_w,
            rel_h,
            reader,
            text: norm.to_string(),
            norm: norm.to_string(),
            conf,
            s_agree,
            features: [0.0; 20],
            p: 0.0,
        }
    }

    #[test]
    fn features_match_python_reference() {
        let cands = vec![
            cand(
                0,
                DetSrc::Ours,
                0.82,
                0,
                0.040,
                0.055,
                ReaderKind::Ours,
                "T30",
                2_500_000.0,
                1.0,
            ),
            cand(
                0,
                DetSrc::Ours,
                0.82,
                0,
                0.040,
                0.055,
                ReaderKind::Pp,
                "T30",
                0.91,
                1.0,
            ),
            cand(
                1,
                DetSrc::Pp,
                0.5,
                3,
                0.0005,
                0.20,
                ReaderKind::Pp,
                "",
                12_345.0,
                1.0,
            ),
            cand(
                2,
                DetSrc::Ours,
                0.05,
                9,
                0.5,
                0.25,
                ReaderKind::Ours,
                "1961T",
                999.0,
                2.0 / 3.0,
            ),
            cand(
                3,
                DetSrc::Ours,
                0.33,
                5,
                0.1,
                0.1,
                ReaderKind::Ours,
                "Q7",
                2_500_000.0,
                0.0,
            ),
        ];
        let want: [[f64; 20]; 5] = [
            [
                1.0,
                2500000.0,
                0.8199999928474426,
                1.0,
                1.0,
                1.0,
                1.0,
                0.0,
                0.375,
                0.6931471824645996,
                0.054999999701976776,
                0.03999999910593033,
                -0.31845372915267944,
                0.0,
                2500000.0,
                2500000.0,
                0.0,
                1.0,
                0.4000000059604645,
                1.0,
            ],
            [
                1.0,
                0.9100000262260437,
                0.8199999928474426,
                1.0,
                0.0,
                1.0,
                1.0,
                0.0,
                0.375,
                0.6931471824645996,
                0.054999999701976776,
                0.03999999910593033,
                -0.31845372915267944,
                0.0,
                0.9100000262260437,
                0.0,
                1.0,
                1.0,
                0.4000000059604645,
                1.0,
            ],
            [
                0.0,
                12345.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.0,
                0.20000000298023224,
                0.0010000000474974513,
                -5.2983174324035645,
                0.6000000238418579,
                0.0,
                0.0,
                0.5,
                0.0,
                0.0,
                1.0,
            ],
            [
                1.0,
                999.0,
                0.05000000074505806,
                1.0,
                1.0,
                0.0,
                0.0,
                0.0,
                0.625,
                0.0,
                0.25,
                0.5,
                0.6931471824645996,
                1.0,
                0.0,
                999.0,
                0.75,
                0.0,
                0.20000000298023224,
                0.6666666865348816,
            ],
            [
                1.0,
                2500000.0,
                0.33000001311302185,
                1.0,
                1.0,
                0.0,
                0.0,
                0.0,
                0.25,
                0.0,
                0.10000000149011612,
                0.10000000149011612,
                0.0,
                1.0,
                0.0,
                2500000.0,
                0.25,
                0.0,
                0.20000000298023224,
                0.0,
            ],
        ];
        let got = features(&cands);
        for (row_got, row_want) in got.iter().zip(&want) {
            for (j, (&g, &w)) in row_got.iter().zip(row_want).enumerate() {
                let tol = 1e-3f64.max(w.abs() * 1e-5);
                assert!(
                    (f64::from(g) - w).abs() <= tol,
                    "feature {j} ({FEATS:?}): got {g}, want {w}"
                );
            }
        }
    }

    #[test]
    fn vote_ties_keep_first_seen() {
        let reads = vec![
            ("12".to_string(), 10.0),
            ("34".to_string(), 10.0),
            ("12".to_string(), 0.0),
        ];
        let (text, conf, agree) = vote(&reads);
        assert_eq!(text, "12");
        assert_eq!(conf, 5.0);
        assert!((agree - 2.0 / 3.0).abs() < 1e-12);
    }

    #[test]
    fn vote_keeps_first_raw_text_and_counts_empty_reads() {
        let reads = vec![
            ("a-1".to_string(), 5.0),
            ("A1".to_string(), 100.0),
            ("99".to_string(), 50.0),
        ];
        let (text, conf, agree) = vote(&reads);
        assert_eq!(text, "a-1", "first raw text of the winning norm");
        assert_eq!(conf, 52.5);
        assert!((agree - 2.0 / 3.0).abs() < 1e-12);

        let reads = vec![
            (String::new(), 0.0),
            ("9".to_string(), 7.0),
            ("!".to_string(), 3.0),
        ];
        let (text, conf, agree) = vote(&reads);
        assert_eq!(text, "9");
        assert_eq!(conf, 7.0);
        assert!((agree - 1.0 / 3.0).abs() < 1e-12, "empty reads still count");

        let reads = vec![(String::new(), 0.0); 3];
        assert_eq!(vote(&reads), (String::new(), 0.0, 0.0));
    }

    #[test]
    fn decode_matches_reference() {
        let mut logits = vec![0.0f32; READER_POSITIONS * READER_CLASSES];
        logits[2] = 1.0; // position 0, id of '1'
        logits[95 + 3] = 2.0; // position 1, id of '2'
        logits[2 * 95] = 5.0; // position 2 ends the string (id 0)
        logits[3 * 95 + 10] = 9.0; // never reached
        let (text, conf) = decode_logits(&logits);
        assert_eq!(text, "12");
        assert!((conf - 0.3074495904147625).abs() < 1e-6, "conf {conf}");

        let empty = vec![0.0f32; READER_POSITIONS * READER_CLASSES];
        assert_eq!(decode_logits(&empty), (String::new(), 0.0));
    }

    #[test]
    fn normalise_keeps_ascii_alnum_uppercase() {
        assert_eq!(normalise("t30! x"), "T30X");
        assert_eq!(normalise(""), "");
        assert_eq!(normalise("!!!"), "");
    }
}
