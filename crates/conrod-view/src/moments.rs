//! What a judge saw in a frame, split the way ranking splits it: a moment that
//! reaches the album's threshold is sure and may lift the frame; below it, down
//! to 0.5, it is only a "maybe".
//!
//! Port of `frontend/src/lib/moments.mjs`. The stored verdict is the engine's
//! JSON on the image; the vocabulary is `conrod_core`'s policy table, so the
//! words and weights are the ones the engine ranks with.

use conrod_core::moments::Moment;
use serde_json::Value;

use crate::i18n::t;

pub const DEFAULT_THRESHOLD: f64 = 0.85;
pub const MAYBE_FLOOR: f64 = 0.5;

/// One tag a judge reported.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub tag: String,
    pub p: f64,
    pub calibrated: bool,
}

/// The stored verdict, or an empty one for anything unreadable.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Verdict {
    pub backend: String,
    pub readings: Vec<Reading>,
    pub strength: Option<f64>,
    pub peak: Option<f64>,
}

/// A moment with the words a chip shows.
#[derive(Debug, Clone, PartialEq)]
pub struct MomentItem {
    pub tag: String,
    pub label: String,
    pub p: f64,
    pub calibrated: bool,
}

/// Sure moments, maybes, and the peak flag of one frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Moments {
    pub sure: Vec<MomentItem>,
    pub maybe: Vec<MomentItem>,
    pub peak: bool,
    pub backend: String,
}

/// The stored verdict, or an empty one for anything unreadable.
pub fn parse_verdict(stored: Option<&str>) -> Verdict {
    let Some(stored) = stored.filter(|stored| !stored.is_empty()) else {
        return Verdict::default();
    };
    let Ok(Value::Object(value)) = serde_json::from_str::<Value>(stored) else {
        return Verdict::default();
    };
    let readings = match value.get("readings") {
        Some(Value::Array(readings)) => readings
            .iter()
            .filter_map(|reading| {
                let reading = reading.as_object()?;
                let tag = reading.get("tag")?.as_str()?.to_string();
                let p = reading.get("p")?.as_f64()?;
                if !p.is_finite() {
                    return None;
                }
                Some(Reading {
                    tag,
                    p,
                    calibrated: reading
                        .get("calibrated")
                        .is_some_and(|calibrated| calibrated.as_bool().unwrap_or(false)),
                })
            })
            .collect(),
        _ => Vec::new(),
    };
    Verdict {
        backend: value
            .get("backend")
            .map(|backend| backend.as_str().unwrap_or_default().to_string())
            .unwrap_or_default(),
        readings,
        strength: value
            .get("strength")
            .and_then(Value::as_f64)
            .filter(|strength| strength.is_finite()),
        peak: value
            .get("peak")
            .and_then(Value::as_f64)
            .filter(|peak| peak.is_finite()),
    }
}

/// A threshold the engine would accept: 0.5 to 1, else the default.
pub fn threshold_of(value: Option<f64>) -> f64 {
    match value {
        Some(value) if value.is_finite() && (MAYBE_FLOOR..=1.0).contains(&value) => value,
        _ => DEFAULT_THRESHOLD,
    }
}

/// The tag's plain name: the preset's label when it has one, else the tag made
/// readable.
pub fn label_of(tag: &str, vocabulary: &[Moment]) -> String {
    if let Some(known) = vocabulary.iter().find(|moment| moment.key == tag) {
        return known.label.to_string();
    }
    let words = tag.replace('_', " ");
    let mut chars = words.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => words,
    }
}

/// Sure moments, maybes, and the peak flag of one frame.
pub fn moments_of(stored: Option<&str>, vocabulary: &[Moment], threshold: Option<f64>) -> Moments {
    let verdict = parse_verdict(stored);
    let bar = threshold_of(threshold);
    let mut readings = verdict.readings.clone();
    readings.sort_by(|a, b| b.p.total_cmp(&a.p));
    let shape = |reading: &Reading| MomentItem {
        tag: reading.tag.clone(),
        label: label_of(&reading.tag, vocabulary),
        p: reading.p,
        calibrated: reading.calibrated,
    };
    Moments {
        sure: readings
            .iter()
            .filter(|reading| reading.p >= bar)
            .map(shape)
            .collect(),
        maybe: readings
            .iter()
            .filter(|reading| reading.p >= MAYBE_FLOOR && reading.p < bar)
            .map(shape)
            .collect(),
        peak: verdict.peak.is_some(),
        backend: verdict.backend,
    }
}

/// Why a frame ranks higher, in the photographer's words, or `""` when no
/// moment raises it.
pub fn lift_note(
    stored: Option<&str>,
    vocabulary: &[Moment],
    threshold: Option<f64>,
    rank_on: bool,
) -> String {
    if !rank_on {
        return String::new();
    }
    let moments = moments_of(stored, vocabulary, threshold);
    let weight_of = |tag: &str| {
        vocabulary
            .iter()
            .find(|moment| moment.key == tag)
            .map(|moment| moment.weight)
            .unwrap_or(0.0)
    };
    let counted: Vec<&MomentItem> = moments
        .sure
        .iter()
        .filter(|moment| vocabulary.iter().any(|known| known.key == moment.tag))
        .collect();
    // An unknown tag has no weight to compare, so the sure list's own order
    // (highest p first) decides.
    let pool: Vec<&MomentItem> = if counted.is_empty() {
        moments.sure.iter().collect()
    } else {
        counted
    };
    let best = pool.iter().copied().reduce(|best, moment| {
        if weight_of(&moment.tag) > weight_of(&best.tag) {
            moment
        } else {
            best
        }
    });
    let mut bits: Vec<String> = Vec::new();
    if let Some(best) = best {
        bits.push(t(&best.label, None, None).to_lowercase());
    }
    if moments.peak {
        bits.push(t("peak of the burst", None, None));
    }
    if bits.is_empty() {
        String::new()
    } else {
        t(
            "This makes the frame a stronger pick: {reasons}",
            Some(&[("reasons", bits.join(", "))]),
            None,
        )
    }
}

/// One frame's confident tags, for the facet list.
pub fn sure_tags(stored: Option<&str>, threshold: f64) -> Vec<String> {
    moments_of(stored, &[], Some(threshold))
        .sure
        .into_iter()
        .map(|moment| moment.tag)
        .collect()
}

/// One line for a tooltip or chip: "First kiss 96%" and, when the judge is only
/// a vision model, "(unverified)".
pub fn describe(moment: &MomentItem) -> String {
    t(
        "{moment} {percent}%{unverified}",
        Some(&[
            ("moment", t(&moment.label, None, None)),
            ("percent", format!("{}", (moment.p * 100.0).round() as i64)),
            (
                "unverified",
                if moment.calibrated {
                    String::new()
                } else {
                    format!(" {}", t("(unverified)", None, None))
                },
            ),
        ]),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_core::moments::vocabulary;
    use conrod_core::profile::ShootPreset;

    fn wedding() -> &'static [Moment] {
        vocabulary(ShootPreset::Wedding)
    }

    fn stored() -> &'static str {
        "{\"backend\":\"decider\",\"strength\":0.9,\"peak\":0.8,\"readings\":[\
         {\"tag\":\"first_kiss\",\"p\":0.97,\"calibrated\":true},\
         {\"tag\":\"confetti\",\"p\":0.7,\"calibrated\":true},\
         {\"tag\":\"vows\",\"p\":0.2,\"calibrated\":true}]}"
    }

    #[test]
    fn sure_moments_clear_the_threshold_maybes_sit_between_0_5_and_it_the_rest_are_hidden() {
        let m = moments_of(Some(stored()), wedding(), Some(0.85));
        assert_eq!(
            m.sure.iter().map(|x| x.tag.as_str()).collect::<Vec<_>>(),
            vec!["first_kiss"]
        );
        assert_eq!(
            m.maybe.iter().map(|x| x.tag.as_str()).collect::<Vec<_>>(),
            vec!["confetti"]
        );
        assert!(m.peak);
        assert_eq!(m.sure[0].label, "First kiss");
        assert_eq!(
            moments_of(Some(stored()), wedding(), Some(0.6))
                .sure
                .iter()
                .map(|x| x.tag.as_str())
                .collect::<Vec<_>>(),
            vec!["first_kiss", "confetti"]
        );
        assert!(moments_of(Some(stored()), wedding(), Some(0.99))
            .sure
            .is_empty());
        assert_eq!(
            sure_tags(Some(stored()), DEFAULT_THRESHOLD),
            vec!["first_kiss"]
        );
    }

    #[test]
    fn a_broken_or_missing_verdict_is_empty_never_an_error() {
        for bad in [
            None,
            Some(""),
            Some("nope"),
            Some("[]"),
            Some("{\"readings\":\"x\"}"),
        ] {
            let m = moments_of(bad, wedding(), None);
            assert!(m.sure.is_empty() && m.maybe.is_empty() && !m.peak);
        }
        let parsed = parse_verdict(Some(
            "{\"readings\":[{\"tag\":3,\"p\":1},{\"tag\":\"a\",\"p\":\"x\"}]}",
        ));
        assert_eq!(parsed.readings.len(), 0);
    }

    #[test]
    fn thresholds_the_engine_would_refuse_fall_back_to_the_default() {
        assert_eq!(threshold_of(Some(0.9)), 0.9);
        for bad in [Some(0.2), Some(1.5), Some(f64::NAN), None] {
            assert_eq!(threshold_of(bad), 0.85);
        }
    }

    #[test]
    fn the_lift_is_explained_and_only_with_ranking_on() {
        assert_eq!(
            lift_note(Some(stored()), wedding(), Some(0.85), true),
            "This makes the frame a stronger pick: first kiss, peak of the burst"
        );
        assert_eq!(lift_note(Some(stored()), wedding(), Some(0.85), false), "");
        assert_eq!(
            lift_note(
                Some("{\"readings\":[{\"tag\":\"confetti\",\"p\":0.7}]}"),
                wedding(),
                Some(0.85),
                true
            ),
            ""
        );
        // A confident tag outside the request list still lifts, named from its tag.
        assert_eq!(
            lift_note(
                Some("{\"readings\":[{\"tag\":\"tyre_smoke\",\"p\":0.99}]}"),
                wedding(),
                Some(0.85),
                true
            ),
            "This makes the frame a stronger pick: tyre smoke"
        );
        // The strongest tag is the one named.
        assert_eq!(
            lift_note(
                Some("{\"readings\":[{\"tag\":\"confetti\",\"p\":0.95},{\"tag\":\"first_kiss\",\"p\":0.95}]}"),
                wedding(),
                Some(0.85),
                true
            ),
            "This makes the frame a stronger pick: first kiss"
        );
    }

    #[test]
    fn a_meet_album_explains_a_lift_by_the_other_vehicle_vocabulary() {
        let car_meet = vocabulary(ShootPreset::MotorsportMeet);
        let bike_meet = vocabulary(ShootPreset::MotorsportBikeMeet);
        assert!(
            !car_meet.iter().any(|moment| moment.key == "bike_detail"),
            "the car meet asks car questions"
        );
        let bike = bike_meet
            .iter()
            .find(|moment| moment.key == "bike_detail")
            .expect("the bike meet asks bike questions");
        let car_frame = "{\"readings\":[{\"tag\":\"bike_detail\",\"p\":0.93,\"calibrated\":true}]}";
        assert_eq!(
            lift_note(Some(car_frame), car_meet, Some(0.85), true),
            format!(
                "This makes the frame a stronger pick: {}",
                bike.label.to_lowercase()
            )
        );
        // A tag the request list knows is still preferred, even below an unknown one.
        let mixed = "{\"readings\":[{\"tag\":\"bike_detail\",\"p\":0.99},{\"tag\":\"engine_bay\",\"p\":0.9}]}";
        let engine = car_meet
            .iter()
            .find(|moment| moment.key == "engine_bay")
            .expect("the car meet asks for an engine bay");
        assert_eq!(
            lift_note(Some(mixed), car_meet, Some(0.85), true),
            format!(
                "This makes the frame a stronger pick: {}",
                engine.label.to_lowercase()
            )
        );
    }

    #[test]
    fn an_unverified_vision_model_reading_says_so() {
        assert_eq!(
            describe(&MomentItem {
                tag: "x".into(),
                label: "Flames".into(),
                p: 0.9,
                calibrated: false,
            }),
            "Flames 90% (unverified)"
        );
        assert_eq!(
            describe(&MomentItem {
                tag: "x".into(),
                label: "Flames".into(),
                p: 0.96,
                calibrated: true,
            }),
            "Flames 96%"
        );
        assert_eq!(label_of("wheel_lift", &[]), "Wheel lift");
    }
}
