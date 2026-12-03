//! What makes a keeper at each kind of shoot: the moment vocabulary, what a
//! judge read off a frame, and how a clearly visible moment lifts the frame's
//! rank among its burst.
//!
//! The vocabulary is data, one short list per preset (6-12 tags at most), each
//! tag with a plain question for the judge and a weight for the lift. A moment
//! is a tie-break among equally sharp frames: it never rescues a frame the
//! sharpness gate rejected and never lowers a sharp one (see [`counts_for_rank`]).

use crate::profile::ShootPreset;
use serde::{Deserialize, Serialize};

/// One thing worth keeping a frame for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Moment {
    /// Stored tag, `snake_case`.
    pub key: &'static str,
    /// Plain name for the UI ("First kiss").
    pub label: &'static str,
    /// The question put to the judge, written for a photograph.
    pub ask: &'static str,
    /// How much a clearly visible moment lifts the frame, 0..=1.
    pub weight: f64,
}

/// The moments worth judging at this kind of shoot, from the generated v4 table. Empty:
/// nothing to judge.
pub fn vocabulary(preset: ShootPreset) -> &'static [Moment] {
    crate::vocab_v4::vocabulary(preset)
}

/// Words the vision model used to tag vehicles before the vocabulary, kept
/// readable: `VehicleAnalysis.action` still holds them.
/// A motorcycle adds the rider's knee, elbow and foot.
pub const LEGACY_ACTION_TAGS: [&str; 11] = [
    "airborne",
    "dust",
    "tyre_smoke",
    "spray",
    "flames",
    "sparks",
    "contact",
    "wheel_lift",
    "knee_down",
    "elbow_down",
    "foot_down",
];

/// One tag a judge reported, with its probability.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MomentReading {
    pub tag: String,
    /// P(the moment is visible). A model that only names tags has no real
    /// probability: `calibrated` is false and `p` is a fixed stand-in.
    pub p: f64,
    #[serde(default)]
    pub calibrated: bool,
}

/// What a judge made of one frame; stored on the frame as JSON.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MomentVerdict {
    /// "vlm" or "decider".
    #[serde(default)]
    pub backend: String,
    #[serde(default)]
    pub readings: Vec<MomentReading>,
    /// How strong the best moment is, 0..=1 (the decider's expected level), when judged.
    #[serde(default)]
    pub strength: Option<f64>,
    /// P(this frame is the peak of its burst), set only on the one frame a
    /// burst-peak judgement picked clearly.
    #[serde(default)]
    pub peak: Option<f64>,
}

/// Readings below this are not shown at all.
pub const MAYBE_FLOOR: f64 = 0.5;
/// The default bar a moment must clear before it can affect ranking.
pub const DEFAULT_THRESHOLD: f64 = 0.85;

impl MomentVerdict {
    pub fn from_json(text: &str) -> MomentVerdict {
        serde_json::from_str(text).unwrap_or_default()
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    /// Readings sure enough to show as moments and to rank on.
    pub fn confident(&self, threshold: f64) -> Vec<&MomentReading> {
        self.readings.iter().filter(|r| r.p >= threshold).collect()
    }

    /// Readings shown as "maybe": plausible, but never affecting ranking.
    pub fn maybe(&self, threshold: f64) -> Vec<&MomentReading> {
        self.readings
            .iter()
            .filter(|r| r.p >= MAYBE_FLOOR && r.p < threshold)
            .collect()
    }
}

/// The moment that lifts a frame, and by how much.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Lift {
    pub tag: String,
    pub label: String,
    /// 0..=1: the tag's weight times the judged strength.
    pub amount: f64,
}

/// The strongest confident moment of the frame, or none. `vocab` carries the
/// weights; a tag outside it (an old album, another preset) lifts nothing.
pub fn lift(verdict: &MomentVerdict, vocab: &[Moment], threshold: f64) -> Option<Lift> {
    verdict
        .confident(threshold)
        .into_iter()
        .filter_map(|r| {
            let moment = vocab.iter().find(|v| v.key == r.tag)?;
            let amount = moment.weight * verdict.strength.unwrap_or(1.0).clamp(0.0, 1.0);
            Some(Lift {
                tag: moment.key.to_string(),
                label: moment.label.to_string(),
                amount,
            })
        })
        .max_by(|a, b| a.amount.total_cmp(&b.amount))
}

/// Ranking buckets of a lift: 0 (none) to 4. Coarse on purpose, so near-equal
/// moments tie and the next key (size, framing) still decides.
pub fn bucket(amount: f64) -> i64 {
    (amount.clamp(0.0, 1.0) * 4.0).round() as i64
}

/// Whether a frame's moment may count toward its rank. A moment only ever
/// breaks ties among frames the sharpness gate accepted: it never rescues a
/// frame that gate rejected (blurred, or culled by any rule), and with
/// ranking off it counts for nothing.
pub fn counts_for_rank(rank_on: bool, passes_sharpness_gate: bool, culled: bool) -> bool {
    rank_on && passes_sharpness_gate && !culled
}

/// The preset's moments when the album judges them, else none.
pub fn active(preset: ShootPreset, detect: bool) -> &'static [Moment] {
    if detect {
        vocabulary(preset)
    } else {
        &[]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(readings: &[(&str, f64)], strength: Option<f64>) -> MomentVerdict {
        MomentVerdict {
            backend: "decider".into(),
            readings: readings
                .iter()
                .map(|(t, p)| MomentReading {
                    tag: (*t).into(),
                    p: *p,
                    calibrated: true,
                })
                .collect(),
            strength,
            peak: None,
        }
    }

    #[test]
    fn every_preset_has_a_short_vocabulary_or_none_on_purpose() {
        for preset in ShootPreset::ALL {
            let v = vocabulary(preset);
            // v4 vocabularies run to 22 questions; the cap catches a generator
            // mistake, not a large but intended preset.
            assert!(v.len() <= 24, "{preset:?} has {} moments", v.len());
            let mut keys: Vec<_> = v.iter().map(|m| m.key).collect();
            keys.sort_unstable();
            keys.dedup();
            assert_eq!(keys.len(), v.len(), "{preset:?} repeats a tag");
            for moment in v {
                assert!(
                    !moment.label.is_empty() && moment.ask.ends_with('?'),
                    "{}",
                    moment.key
                );
                assert!(
                    (0.0..=1.0).contains(&moment.weight) && moment.weight > 0.0,
                    "{}",
                    moment.key
                );
                assert!(
                    moment
                        .key
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c == '_'),
                    "{}",
                    moment.key
                );
            }
        }
        use ShootPreset::*;
        for none in [PropertyListing, PropertyReport, AutoDealer] {
            assert!(vocabulary(none).is_empty(), "{none:?}");
        }
        for some in ShootPreset::ALL {
            if !matches!(some, PropertyListing | PropertyReport | AutoDealer) {
                assert!(vocabulary(some).len() >= 2, "{some:?}");
            }
        }
    }

    #[test]
    fn no_vehicle_words_leak_into_presets_without_vehicles() {
        let vehicle = [
            "tyre", "tyres", "wheel", "wheels", "kerb", "vehicle", "vehicles", "car", "cars",
            "exhaust", "racing", "pit",
        ];
        for preset in ShootPreset::ALL {
            let lanes = crate::profile::Lanes::defaults(preset);
            if lanes.vehicles {
                continue;
            }
            for moment in vocabulary(preset) {
                let text = format!("{} {}", moment.key, moment.ask).to_lowercase();
                for word in text.split(|c: char| !c.is_ascii_alphabetic()) {
                    assert!(
                        !vehicle.contains(&word),
                        "{preset:?} {}: '{word}'",
                        moment.key
                    );
                }
            }
        }
        // The reverse: a car shoot does ask about its own effects.
        let track: Vec<_> = vocabulary(ShootPreset::MotorsportTrack)
            .iter()
            .map(|m| m.key)
            .collect();
        assert!(track.contains(&"tyre_smoke") && track.contains(&"wheel_lift"));
        assert!(track.contains(&"knee_down"), "a track day has bikes on it");
        let wedding: Vec<_> = vocabulary(ShootPreset::Wedding)
            .iter()
            .map(|m| m.key)
            .collect();
        for tag in [
            "first_kiss",
            "ring_exchange",
            "vows",
            "first_dance",
            "confetti",
            "bouquet_toss",
        ] {
            assert!(wedding.contains(&tag), "{tag}");
        }
    }

    #[test]
    fn only_clearly_confident_moments_count_and_the_rest_are_maybes() {
        let v = verdict(
            &[("first_kiss", 0.95), ("confetti", 0.7), ("vows", 0.2)],
            None,
        );
        assert_eq!(v.confident(0.85).len(), 1);
        assert_eq!(v.maybe(0.85).len(), 1);
        assert_eq!(v.maybe(0.85)[0].tag, "confetti");
        // A lower bar promotes the maybe; a higher one demotes the kiss.
        assert_eq!(v.confident(0.6).len(), 2);
        assert_eq!(v.confident(0.99).len(), 0);
    }

    #[test]
    fn the_lift_is_the_strongest_confident_tag_scaled_by_strength() {
        let vocab = vocabulary(ShootPreset::Wedding);
        let v = verdict(&[("confetti", 0.9), ("first_kiss", 0.9)], Some(1.0));
        let l = lift(&v, vocab, 0.85).unwrap();
        assert_eq!(l.tag, "first_kiss");
        assert_eq!(l.label, "First kiss");
        assert!((l.amount - 1.0).abs() < 1e-9);
        // A weak moment (the judge's own strength) lifts less.
        let weak = verdict(&[("first_kiss", 0.9)], Some(0.25));
        assert!((lift(&weak, vocab, 0.85).unwrap().amount - 0.25).abs() < 1e-9);
        // Below the bar, or outside the vocabulary: nothing.
        assert!(lift(&verdict(&[("first_kiss", 0.8)], None), vocab, 0.85).is_none());
        assert!(lift(&verdict(&[("tyre_smoke", 0.99)], None), vocab, 0.85).is_none());
        assert!(lift(&MomentVerdict::default(), vocab, 0.85).is_none());
    }

    #[test]
    fn a_moment_counts_for_rank_only_on_a_sharp_unculled_frame_with_ranking_on() {
        assert!(counts_for_rank(true, true, false));
        assert!(!counts_for_rank(false, true, false), "ranking off: no lift");
        assert!(
            !counts_for_rank(true, false, false),
            "no rescue past the sharpness gate"
        );
        assert!(
            !counts_for_rank(true, true, true),
            "no rescue of a culled frame"
        );
    }

    #[test]
    fn buckets_are_coarse_and_bounded() {
        assert_eq!(bucket(0.0), 0);
        assert_eq!(bucket(1.0), 4);
        assert_eq!(bucket(7.0), 4);
        assert_eq!(bucket(-1.0), 0);
        assert_eq!(bucket(0.6), bucket(0.62), "near-equal moments tie");
    }

    #[test]
    fn a_verdict_round_trips_and_a_broken_one_is_empty() {
        let v = verdict(&[("jump", 0.9)], Some(0.5));
        assert_eq!(MomentVerdict::from_json(&v.to_json()), v);
        assert_eq!(
            MomentVerdict::from_json("not json"),
            MomentVerdict::default()
        );
    }

    #[test]
    fn legacy_action_tags_are_still_a_known_set() {
        assert_eq!(LEGACY_ACTION_TAGS.len(), 11);
        assert!(LEGACY_ACTION_TAGS.contains(&"tyre_smoke"));
        assert!(LEGACY_ACTION_TAGS.contains(&"knee_down"));
    }
}
