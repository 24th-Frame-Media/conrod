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

/// The moments ranking accepts at this kind of shoot. A meet album holds both
/// cars and bikes, so its frames are judged with either meet vocabulary; this
/// is their union. Every other preset ranks on its own. Never use it to build a
/// request: the judge is asked [`vocabulary`], the list and order it was
/// trained on.
pub fn ranking_vocabulary(preset: ShootPreset) -> &'static [Moment] {
    crate::vocab_v4::ranking_vocabulary(preset)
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
/// weights; a tag it lacks falls back to a v3 alias so an already-judged frame
/// keeps its lift, and any other tag lifts nothing.
pub fn lift(verdict: &MomentVerdict, vocab: &[Moment], threshold: f64) -> Option<Lift> {
    verdict
        .confident(threshold)
        .into_iter()
        .filter_map(|r| {
            let moment = vocab
                .iter()
                .find(|v| v.key == r.tag)
                .or_else(|| crate::vocab_v4::legacy_moment(&r.tag))?;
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

/// The preset's moments when the album judges them, else none. What ranking
/// sees: a meet album ranks on the union of both meet vocabularies.
pub fn active(preset: ShootPreset, detect: bool) -> &'static [Moment] {
    if detect {
        ranking_vocabulary(preset)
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
    fn a_meet_ranks_on_the_union_of_both_meet_vocabularies() {
        let cars = vocabulary(ShootPreset::MotorsportMeet);
        let bikes = vocabulary(ShootPreset::MotorsportBikeMeet);
        let union = ranking_vocabulary(ShootPreset::MotorsportMeet);
        assert_eq!(
            ranking_vocabulary(ShootPreset::MotorsportBikeMeet),
            union,
            "both meets rank on the same union"
        );
        // Every key of both lists appears exactly once, and every entry is one
        // of theirs, in the stated order: car entries first, then the bike-meet
        // keys the car list does not already carry.
        for moment in cars.iter().chain(bikes) {
            let seen = union.iter().filter(|m| m.key == moment.key).count();
            assert_eq!(seen, 1, "{} appears {seen} times", moment.key);
        }
        let car_keys: Vec<_> = cars.iter().map(|m| m.key).collect();
        let mut want = car_keys.clone();
        want.extend(
            bikes
                .iter()
                .map(|m| m.key)
                .filter(|key| !car_keys.contains(key)),
        );
        let got: Vec<_> = union.iter().map(|m| m.key).collect();
        assert_eq!(got, want);
        assert_eq!(union.len(), 11, "7 car-meet entries + 4 bike-only keys");
        // A shared key keeps the car-meet entry, which is the same in both.
        assert_eq!(&union[..cars.len()], cars, "car entries come first, whole");
    }

    #[test]
    fn the_car_meet_vocabulary_keeps_its_trained_json_order() {
        let keys: Vec<_> = vocabulary(ShootPreset::MotorsportMeet)
            .iter()
            .map(|m| m.key)
            .collect();
        assert_eq!(
            keys,
            [
                "owner_with_car",
                "badge_detail",
                "engine_bay",
                "interior",
                "wheel_detail",
                "night_headlights",
                "driver_wave",
            ],
            "the request asks the car-meet questions in the generated order"
        );
        // The ranking union starts with that slice unchanged.
        assert_eq!(
            &ranking_vocabulary(ShootPreset::MotorsportMeet)[..keys.len()],
            vocabulary(ShootPreset::MotorsportMeet)
        );
        // And the bike entry the frame was judged with is not in the request.
        assert!(!keys.contains(&"bike_detail"));
    }

    #[test]
    fn a_bike_detail_lifts_a_frame_in_a_car_meet() {
        let lanes = crate::profile::Lanes::defaults(ShootPreset::MotorsportMeet);
        let v = verdict(&[("bike_detail", 0.95)], Some(1.0));
        let l = lift(&v, lanes.moments(), lanes.moments_threshold)
            .expect("a bike tag stored in a car-meet album still lifts");
        assert_eq!(l.tag, "bike_detail");
        assert!(l.amount > 0.0);
    }

    #[test]
    fn stored_v3_tags_still_lift_where_v4_moved_them() {
        // A mixed album no longer asks `golden_hour`, but an old verdict on it
        // still carries the tag: it lifts with its v3 label and weight.
        let mix = crate::profile::Lanes::defaults(ShootPreset::Mix);
        assert!(!mix.moments().iter().any(|m| m.key == "golden_hour"));
        let v = verdict(&[("golden_hour", 0.95)], Some(1.0));
        let l = lift(&v, mix.moments(), mix.moments_threshold)
            .expect("a v3 tag stored in a mixed album still lifts");
        assert_eq!(l.tag, "golden_hour");
        assert_eq!(l.label, "Golden hour");
        assert!((l.amount - 0.6).abs() < 1e-9);

        // The same fallback covers the other two tags v4 moved.
        let portrait = crate::profile::Lanes::defaults(ShootPreset::Portrait);
        let l = lift(
            &verdict(&[("everyone_looking", 0.95)], Some(1.0)),
            portrait.moments(),
            portrait.moments_threshold,
        )
        .expect("a v3 group tag stored in a portrait album still lifts");
        assert_eq!(l.label, "Everyone looking");
        assert!((l.amount - 0.8).abs() < 1e-9);
        let l = lift(
            &verdict(&[("dramatic_light", 0.95)], Some(1.0)),
            mix.moments(),
            mix.moments_threshold,
        )
        .expect("dramatic light still lifts");
        assert!((l.amount - 0.7).abs() < 1e-9);
    }

    #[test]
    fn the_vocabulary_tag_beats_the_legacy_alias() {
        // A vocab entry for the same key wins, even with another label/weight:
        // the alias is only a fallback for tags the vocabulary lacks.
        let custom = [Moment {
            key: "golden_hour",
            label: "Custom light",
            ask: "Custom?",
            weight: 0.1,
        }];
        let l = lift(
            &verdict(&[("golden_hour", 0.95)], Some(1.0)),
            &custom,
            0.85,
        )
        .expect("the vocabulary entry lifts");
        assert_eq!(l.label, "Custom light");
        assert!((l.amount - 0.1).abs() < 1e-9);
    }

    #[test]
    fn the_legacy_alias_stays_out_of_the_request_vocabulary() {
        // The v4 lists the judge is asked are unchanged by the alias.
        let mix: Vec<_> = vocabulary(ShootPreset::Mix).iter().map(|m| m.key).collect();
        assert_eq!(
            mix,
            [
                "airborne",
                "tyre_smoke",
                "flames",
                "laughter",
                "celebration",
                "crowd_reaction",
            ]
        );
        let portrait: Vec<_> = vocabulary(ShootPreset::Portrait)
            .iter()
            .map(|m| m.key)
            .collect();
        assert_eq!(
            portrait,
            ["genuine_smile", "laughter", "eye_contact", "candid"]
        );
        for key in ["golden_hour", "dramatic_light", "everyone_looking"] {
            assert!(!mix.contains(&key) && !portrait.contains(&key), "{key}");
            assert!(crate::vocab_v4::legacy_moment(key).is_some(), "{key}");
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
