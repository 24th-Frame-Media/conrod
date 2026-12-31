//! The size choice of the built-in models, in the photographer's words: Best
//! quality or Smaller and faster, or Automatic (picks what fits the card). One
//! setting, `model_size`, for the Spotter and the Decider.
//!
//! Port of `frontend/src/lib/modelSize.mjs`. The engine sends the facts in
//! `models_status.sizes`; every answer here is pure. No jargon on screen: never
//! a bit count, a file format or a precision name.

use serde_json::Value;

use crate::ai_card::{pack_size_words, vram_words};
use crate::i18n::t;
use crate::types::{ModelSizeModel, ModelSizeOption, Settings};

/// The setting's word for "pick what fits".
pub const SIZE_AUTO: &str = "auto";
/// Best first: the order a choice prefers them in, and the order they are listed.
pub const SIZES: [&str; 2] = ["best", "small"];

/// The setting's value: `best`, `small`, else `auto` (missing or unknown words
/// too).
pub fn size_choice(settings: Option<&Settings>) -> &'static str {
    let word = settings
        .and_then(|settings| settings.get("model_size"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_lowercase();
    SIZES
        .iter()
        .copied()
        .find(|size| *size == word)
        .unwrap_or(SIZE_AUTO)
}

/// The plain name of a choice.
pub fn size_name(size: Option<&str>) -> String {
    match size {
        Some("best") => t("Best quality", None, None),
        Some("small") => t("Smaller and faster", None, None),
        _ => t("Automatic", None, None),
    }
}

/// "Best quality (needs about 3.5 GB of video memory)": a size and what it asks
/// of the card.
pub fn size_label(size: Option<&str>, vram_bytes: Option<f64>) -> String {
    let name = size_name(size);
    let vram = vram_bytes.unwrap_or(0.0);
    if vram > 0.0 {
        return t(
            "{name} (needs about {size} of video memory)",
            Some(&[("name", name), ("size", vram_words(vram))]),
            None,
        );
    }
    name
}

/// One model's option for a size, from the engine's `sizes.<model>.options`.
pub fn size_option<'a>(
    model: Option<&'a ModelSizeModel>,
    size: &str,
) -> Option<&'a ModelSizeOption> {
    model?.options.iter().find(|option| option.size == size)
}

/// The size this card holds, Best first: `best`, `small`, or none when neither
/// fits. Unknown free memory (no card to ask) is Best, the same rule as the
/// engine.
pub fn recommend_size(
    free_bytes: Option<f64>,
    options: &[ModelSizeOption],
) -> Option<&'static str> {
    let free = match free_bytes {
        Some(free) if free.is_finite() => free,
        _ => return Some("best"),
    };
    for size in SIZES {
        if let Some(option) = options.iter().find(|option| option.size == size) {
            if option.vram_bytes as f64 <= free {
                return Some(size);
            }
        }
    }
    None
}

/// The biggest need among the models for one size, so one choice can be judged
/// for both ("needs about 4.3 GB" for Best when the Decider is the larger).
pub fn largest_need(models: &[Option<&ModelSizeModel>], size: &str) -> f64 {
    models.iter().fold(0.0, |most, model| {
        let option = size_option(*model, size);
        most.max(option.map_or(0.0, |option| option.vram_bytes as f64))
    })
}

/// The size to recommend for this card when one choice covers both models.
pub fn recommend_for_card(
    free_bytes: Option<f64>,
    models: &[Option<&ModelSizeModel>],
) -> Option<&'static str> {
    let options = SIZES
        .iter()
        .map(|size| ModelSizeOption {
            size: (*size).to_string(),
            vram_bytes: largest_need(models, size) as i64,
            ..ModelSizeOption::default()
        })
        .filter(|option| option.vram_bytes > 0)
        .collect::<Vec<_>>();
    if options.is_empty() {
        return None;
    }
    recommend_size(free_bytes, &options)
}

/// Which size a download fetches now: a fixed choice is that size, Automatic is
/// what fits (none when nothing fits: the "not enough video memory" state).
pub fn size_to_install(
    choice: &str,
    model: Option<&ModelSizeModel>,
    free_bytes: Option<f64>,
) -> Option<&'static str> {
    if let Some(size) = SIZES.iter().copied().find(|size| *size == choice) {
        return Some(size);
    }
    let options = model.map(|model| model.options.as_slice()).unwrap_or(&[]);
    recommend_size(free_bytes, options)
}

/// The install id the engine takes for one size (`install_models`).
pub fn size_row_id(model_id: &str, size: &str) -> String {
    format!("size:{model_id}:{size}")
}

/// The ids a Download of one size sends: none when it is already on this PC.
pub fn size_download_ids(model_id: &str, option: Option<&ModelSizeOption>) -> Vec<String> {
    let Some(option) = option else {
        return Vec::new();
    };
    if option.installed || !SIZES.contains(&option.size.as_str()) {
        return Vec::new();
    }
    vec![size_row_id(model_id, &option.size)]
}

/// What a download of this size fetches now: the other size may already have
/// put a shared file on this PC, so it is the missing bytes, never the whole
/// build again.
pub fn size_download_bytes(option: Option<&ModelSizeOption>) -> f64 {
    let Some(option) = option else {
        return 0.0;
    };
    // `types.rs` models `missing_bytes` as a plain count, so an absent one reads
    // as 0. A size that is not installed then falls back to its download size;
    // an installed one has nothing left to fetch.
    let bytes = if option.missing_bytes > 0 {
        option.missing_bytes
    } else if option.installed {
        0
    } else {
        option.download_bytes
    };
    bytes.max(0) as f64
}

/// What a download of this size costs now, in plain words.
pub fn size_download_words(option: Option<&ModelSizeOption>) -> String {
    let Some(option) = option else {
        return String::new();
    };
    if option.installed {
        return t("On this PC", None, None);
    }
    let bytes = size_download_bytes(Some(option));
    if bytes > 0.0 {
        return t(
            "About {size} download",
            Some(&[("size", pack_size_words(bytes))]),
            None,
        );
    }
    String::new()
}

/// One radio of the wizard or the Settings card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WizardSizeOption {
    pub size: &'static str,
    pub label: String,
    pub detail: String,
    pub ready: bool,
    pub recommended: bool,
    pub selected: bool,
}

fn known_free(free_bytes: Option<f64>) -> Option<f64> {
    free_bytes.filter(|free| free.is_finite())
}

/// The wizard's two choices for this card, with one recommendation. Below the
/// Best need only Smaller is ready, and Best reads as needing more video
/// memory. `models` are the engine's `sizes.spotter` and `sizes.decider`.
pub fn wizard_size_options(
    models: &[Option<&ModelSizeModel>],
    free_bytes: Option<f64>,
    choice: &str,
) -> Vec<WizardSizeOption> {
    let recommended = recommend_for_card(free_bytes, models);
    let known = known_free(free_bytes);
    let picked = wizard_size_choice(choice, models, free_bytes);
    SIZES
        .iter()
        .map(|&size| {
            let need = largest_need(models, size);
            let ready = known.is_none_or(|free| need <= free);
            let detail = if ready {
                if recommended == Some(size) && size == picked {
                    t("Recommended for your card", None, None)
                } else {
                    String::new()
                }
            } else {
                t(
                    "Needs more video memory than this card has free.",
                    None,
                    None,
                )
            };
            WizardSizeOption {
                size,
                label: size_label(Some(size), Some(need)),
                detail,
                ready,
                recommended: recommended == Some(size) && size == picked,
                selected: size == picked,
            }
        })
        .collect()
}

/// The radio the wizard preselects: the saved size when it still fits, else the
/// free-memory recommendation. Automatic is resolved to the concrete size, so
/// the recommendation always sits on the radio that is selected.
pub fn wizard_size_choice(
    choice: &str,
    models: &[Option<&ModelSizeModel>],
    free_bytes: Option<f64>,
) -> &'static str {
    let recommended = recommend_for_card(free_bytes, models);
    if let Some(size) = SIZES.iter().copied().find(|size| *size == choice) {
        match known_free(free_bytes) {
            Some(free) if largest_need(models, size) > free => {}
            _ => return size,
        }
    }
    recommended
        .or_else(|| SIZES.iter().copied().find(|size| *size == choice))
        .unwrap_or(SIZE_AUTO)
}

/// The Settings card's three choices in order: Automatic, Best quality, Smaller
/// and faster. Unlike the wizard, Automatic stays its own selected row: the
/// radio follows the saved word exactly, and the recommendation is a tag on the
/// concrete size Automatic would pick.
pub fn simple_size_options(
    models: &[Option<&ModelSizeModel>],
    free_bytes: Option<f64>,
    choice: &str,
) -> Vec<WizardSizeOption> {
    let recommended = recommend_for_card(free_bytes, models);
    let known = known_free(free_bytes);
    let auto = WizardSizeOption {
        size: SIZE_AUTO,
        label: size_name(Some(SIZE_AUTO)),
        detail: match recommended {
            Some(recommended) => t(
                "Picks what fits this card. Here: {name}.",
                Some(&[("name", size_name(Some(recommended)))]),
                None,
            ),
            None => t("Neither size fits this card right now.", None, None),
        },
        ready: true,
        recommended: false,
        selected: choice == SIZE_AUTO,
    };
    let mut options = vec![auto];
    options.extend(SIZES.iter().map(|&size| {
        let need = largest_need(models, size);
        let ready = known.is_none_or(|free| need <= free);
        WizardSizeOption {
            size,
            label: size_label(Some(size), Some(need)),
            detail: if recommended == Some(size) {
                t("Recommended for your card", None, None)
            } else if ready {
                String::new()
            } else {
                t(
                    "Needs more video memory than this card has free.",
                    None,
                    None,
                )
            },
            ready,
            recommended: recommended == Some(size),
            selected: choice == size,
        }
    }));
    options
}

/// The settings patch for a choice.
pub fn set_size(size: &str) -> Settings {
    let word = SIZES
        .iter()
        .copied()
        .find(|word| *word == size)
        .unwrap_or(SIZE_AUTO);
    Settings::from([("model_size".to_string(), Value::String(word.to_string()))])
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const GIB: f64 = 1073741824.0;

    fn settings(value: Value) -> Settings {
        match value {
            Value::Object(map) => map.into_iter().collect(),
            _ => Settings::default(),
        }
    }

    /// The engine's figures (crates/conrod-core/src/model_size.rs).
    fn facts(id: &str) -> [(&'static str, i64, f64); 2] {
        match id {
            "spotter" => [
                ("best", 2_653_822_304, 3.5 * GIB),
                ("small", 1_926_805_056, 2.75 * GIB),
            ],
            _ => [
                ("best", 2_984_435_328, 4.25 * GIB),
                ("small", 1_802_853_984, 3.3 * GIB),
            ],
        }
    }

    fn model(id: &str, installed: &[&str], active: Option<&str>, free: f64) -> ModelSizeModel {
        let options = facts(id)
            .iter()
            .map(|(size, download, vram)| ModelSizeOption {
                size: (*size).to_string(),
                installed: installed.contains(size),
                download_bytes: *download,
                missing_bytes: if installed.contains(size) {
                    0
                } else {
                    *download
                },
                vram_bytes: *vram as i64,
                fits: Some(*vram <= free),
                progress_id: format!("size:{id}:{size}"),
            })
            .collect::<Vec<_>>();
        let recommended = recommend_size(Some(free), &options).map(str::to_string);
        ModelSizeModel {
            id: id.to_string(),
            active: active.map(str::to_string),
            recommended,
            install: None,
            options,
        }
    }

    #[test]
    fn the_setting_reads_auto_unless_it_is_best_or_small() {
        assert_eq!(size_choice(None), SIZE_AUTO);
        assert_eq!(size_choice(Some(&settings(json!({})))), SIZE_AUTO);
        assert_eq!(
            size_choice(Some(&settings(json!({ "model_size": "best" })))),
            "best"
        );
        assert_eq!(
            size_choice(Some(&settings(json!({ "model_size": " SMALL " })))),
            "small"
        );
        assert_eq!(
            size_choice(Some(&settings(json!({ "model_size": "q4" })))),
            "auto",
            "an unknown word is automatic"
        );
        assert_eq!(set_size("small").get("model_size"), Some(&json!("small")));
        assert_eq!(set_size("huge").get("model_size"), Some(&json!("auto")));
    }

    #[test]
    fn each_size_says_what_it_needs_in_plain_words_rounded_up_to_one_decimal() {
        assert_eq!(size_name(Some("best")), "Best quality");
        assert_eq!(size_name(Some("small")), "Smaller and faster");
        assert_eq!(size_name(Some("auto")), "Automatic");
        assert_eq!(
            size_label(Some("best"), Some(3.5 * GIB)),
            "Best quality (needs about 3.5 GB of video memory)"
        );
        assert_eq!(
            size_label(Some("small"), Some(2.75 * GIB)),
            "Smaller and faster (needs about 2.8 GB of video memory)"
        );
        assert_eq!(
            size_label(Some("best"), Some(4.25 * GIB)),
            "Best quality (needs about 4.3 GB of video memory)"
        );
        assert_eq!(
            size_label(Some("small"), Some(3.3 * GIB)),
            "Smaller and faster (needs about 3.3 GB of video memory)"
        );
        assert_eq!(size_label(Some("small"), Some(0.0)), "Smaller and faster");
        // No jargon anywhere on screen.
        for text in [
            size_label(Some("best"), Some(GIB)),
            size_label(Some("small"), Some(GIB)),
            size_name(Some("auto")),
        ] {
            let lower = text.to_lowercase();
            for jargon in ["q4", "q8", "quant", "gguf"] {
                assert!(!lower.contains(jargon), "{text} names {jargon}");
            }
            assert!(!text.contains('\u{2014}'), "no em dashes");
        }
    }

    #[test]
    fn the_recommendation_follows_the_free_video_memory_best_first() {
        let spotter = model("spotter", &[], None, 12.0 * GIB);
        let decider = model("decider", &[], None, 12.0 * GIB);
        let spotter_options = spotter.options.as_slice();
        let decider_options = decider.options.as_slice();
        for (free, want) in [
            (12.0, Some("best")),
            (6.0, Some("best")),
            (4.0, Some("best")),
            (3.4, Some("small")),
            (2.9, Some("small")),
            (2.0, None),
        ] {
            assert_eq!(
                recommend_size(Some(free * GIB), spotter_options),
                want,
                "spotter at {free} GiB"
            );
        }
        for (free, want) in [
            (12.0, Some("best")),
            (6.0, Some("best")),
            (4.0, Some("small")),
            (3.4, Some("small")),
            (2.9, None),
            (2.0, None),
        ] {
            assert_eq!(
                recommend_size(Some(free * GIB), decider_options),
                want,
                "decider at {free} GiB"
            );
        }
        assert_eq!(
            recommend_size(None, decider_options),
            Some("best"),
            "no card to ask: Best, as the engine does"
        );
        // One choice for both: judged by the larger need.
        let both = [Some(&spotter), Some(&decider)];
        assert_eq!(largest_need(&both, "best"), 4.25 * GIB);
        assert_eq!(recommend_for_card(Some(4.0 * GIB), &both), Some("small"));
        assert_eq!(recommend_for_card(Some(8.0 * GIB), &both), Some("best"));
        assert_eq!(recommend_for_card(Some(3.0 * GIB), &both), None);
        assert_eq!(recommend_for_card(Some(4.0 * GIB), &[]), None);
    }

    #[test]
    fn a_download_fetches_the_chosen_size_or_what_fits_when_automatic() {
        let decider = model("decider", &[], None, 12.0 * GIB);
        assert_eq!(
            size_to_install("small", Some(&decider), Some(12.0 * GIB)),
            Some("small")
        );
        assert_eq!(
            size_to_install("best", Some(&decider), Some(2.0 * GIB)),
            Some("best"),
            "a fixed choice is that size"
        );
        assert_eq!(
            size_to_install("auto", Some(&decider), Some(3.5 * GIB)),
            Some("small")
        );
        assert_eq!(
            size_to_install("auto", Some(&decider), Some(2.0 * GIB)),
            None,
            "nothing fits"
        );
        assert_eq!(size_row_id("spotter", "small"), "size:spotter:small");
        let spotter = model("spotter", &[], None, 12.0 * GIB);
        assert_eq!(
            size_download_ids("spotter", size_option(Some(&spotter), "small")),
            vec!["size:spotter:small".to_string()]
        );
        let installed = model("spotter", &["small"], Some("small"), 12.0 * GIB);
        assert_eq!(
            size_download_ids("spotter", size_option(Some(&installed), "small")),
            Vec::<String>::new(),
            "already on this PC"
        );
        assert_eq!(size_download_ids("spotter", None), Vec::<String>::new());
        // The Spotter's Smaller download skips the projector Best already put on
        // disk.
        let mut shared = size_option(Some(&spotter), "small").unwrap().clone();
        shared.missing_bytes = 1_107_410_272;
        assert_eq!(size_download_words(Some(&shared)), "About 1.1 GB download");
        assert_eq!(
            size_download_words(size_option(Some(&installed), "small")),
            "On this PC"
        );
    }

    #[test]
    fn one_download_size_per_card_and_it_is_what_that_choice_will_really_fetch() {
        let spotter = model("spotter", &[], None, 12.0 * GIB);
        let decider = model("decider", &[], None, 12.0 * GIB);
        assert_eq!(
            size_download_bytes(size_option(Some(&spotter), "best")),
            2_653_822_304.0
        );
        assert_eq!(
            size_download_bytes(size_option(Some(&spotter), "small")),
            1_926_805_056.0
        );
        assert_eq!(
            size_download_bytes(size_option(Some(&decider), "best")),
            2_984_435_328.0
        );
        assert_eq!(
            size_download_bytes(size_option(Some(&decider), "small")),
            1_802_853_984.0
        );
        assert_eq!(
            size_download_bytes(size_option(
                Some(&model("spotter", &["best"], None, 12.0 * GIB)),
                "best"
            )),
            0.0,
            "already on this PC"
        );
    }

    #[test]
    fn the_wizard_preselects_the_size_for_this_card_and_marks_that_same_radio() {
        let spotter = model("spotter", &[], None, 12.0 * GIB);
        let decider = model("decider", &[], None, 12.0 * GIB);
        let both = [Some(&spotter), Some(&decider)];
        let roomy = wizard_size_options(&both, Some(8.0 * GIB), "auto");
        assert_eq!(
            roomy.iter().map(|option| option.size).collect::<Vec<_>>(),
            ["best", "small"],
            "Automatic is resolved, not a third radio"
        );
        let best = roomy.iter().find(|option| option.size == "best").unwrap();
        assert!(best.selected);
        assert!(best.recommended);
        assert_eq!(
            best.detail, "Recommended for your card",
            "the recommendation is on the selected radio"
        );
        assert_eq!(
            best.label,
            "Best quality (needs about 4.3 GB of video memory)"
        );
        assert!(roomy.iter().all(|option| option.ready));
        assert_eq!(wizard_size_choice("auto", &both, Some(8.0 * GIB)), "best");

        let small = wizard_size_options(&both, Some(3.6 * GIB), "auto");
        let small_best = small.iter().find(|option| option.size == "best").unwrap();
        assert!(!small_best.ready, "only Smaller is offered as ready");
        assert_eq!(
            small_best.detail,
            "Needs more video memory than this card has free."
        );
        let smaller = small.iter().find(|option| option.size == "small").unwrap();
        assert!(smaller.ready);
        assert!(smaller.recommended);
        assert!(
            smaller.selected,
            "too small for Best: Smaller is preselected"
        );
        assert_eq!(
            smaller.label,
            "Smaller and faster (needs about 3.3 GB of video memory)"
        );
        assert_eq!(wizard_size_choice("auto", &both, Some(3.6 * GIB)), "small");
        assert_eq!(
            wizard_size_choice("best", &both, Some(3.6 * GIB)),
            "small",
            "a saved Best that cannot run gives way to Smaller"
        );

        // A saved Smaller on a roomy card is kept, and no recommendation sits on
        // the other radio: the marked radio is always the selected one.
        let saved = wizard_size_options(&both, Some(8.0 * GIB), "small");
        assert_eq!(
            saved.iter().find(|option| option.selected).unwrap().size,
            "small"
        );
        assert!(
            saved.iter().all(|option| !option.recommended),
            "no recommendation on an unselected radio"
        );

        // No card to ask: everything is offered, Best preselected and
        // recommended.
        let unknown = wizard_size_options(&both, None, "auto");
        assert!(unknown.iter().all(|option| option.ready));
        assert_eq!(
            unknown
                .iter()
                .find(|option| option.recommended)
                .unwrap()
                .size,
            "best"
        );
        assert_eq!(
            unknown.iter().find(|option| option.selected).unwrap().size,
            "best"
        );
    }

    #[test]
    fn the_settings_card_keeps_automatic_as_its_own_row_and_tags_the_size_it_picks() {
        let spotter = model("spotter", &[], None, 12.0 * GIB);
        let decider = model("decider", &[], None, 12.0 * GIB);
        let both = [Some(&spotter), Some(&decider)];
        let auto = simple_size_options(&both, Some(8.0 * GIB), "auto");
        assert_eq!(
            auto.iter().map(|option| option.size).collect::<Vec<_>>(),
            ["auto", "best", "small"]
        );
        assert!(auto[0].selected, "Automatic follows the saved word");
        assert_eq!(
            auto[0].detail,
            "Picks what fits this card. Here: Best quality."
        );
        assert_eq!(auto[0].label, "Automatic");
        assert_eq!(
            auto[1].label,
            "Best quality (needs about 4.3 GB of video memory)"
        );
        assert_eq!(
            auto[2].label,
            "Smaller and faster (needs about 3.3 GB of video memory)"
        );
        assert!(
            auto[1].recommended,
            "the tag stays on the size Automatic picks"
        );
        assert!(!auto[1].selected);

        let saved = simple_size_options(&both, Some(8.0 * GIB), "small");
        assert_eq!(
            saved.iter().find(|option| option.selected).unwrap().size,
            "small"
        );
        assert_eq!(
            saved.iter().find(|option| option.recommended).unwrap().size,
            "best",
            "the recommendation stays on the concrete size"
        );

        let tight = simple_size_options(&both, Some(3.6 * GIB), "auto");
        assert!(tight[0].selected);
        assert!(
            !tight
                .iter()
                .find(|option| option.size == "best")
                .unwrap()
                .ready
        );
        assert!(
            tight
                .iter()
                .find(|option| option.size == "small")
                .unwrap()
                .recommended
        );
    }
}
