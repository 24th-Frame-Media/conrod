//! The size choice of the built-in models, in the photographer's words: Best
//! quality or Smaller and faster, or Automatic (picks what fits the card). One
//! setting, `model_size`, for the Spotter and the Decider.
//!
//! Port of `frontend/src/lib/modelSize.mjs`. The engine sends the facts in
//! `models_status.sizes`; every answer here is pure. No jargon on screen: never
//! a bit count, a file format or a precision name.

use serde_json::{json, Value};

use crate::ai_card::{needs_line, pack_size_words, vram_words};
use crate::i18n::t;
use crate::types::{InstallInfo, ModelSizeModel, ModelSizeOption, Settings};

/// The setting's word for "pick what fits".
pub const SIZE_AUTO: &str = "auto";
/// Best first: the order a choice prefers them in, and the order they are listed.
pub const SIZES: [&str; 2] = ["best", "small"];
/// The two models the choice applies to, by the engine's ids.
pub const SIZED_MODELS: [&str; 2] = ["spotter", "decider"];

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

/// One size's card line: the download that will really be fetched, then what
/// the card needs. One figure per card, from the engine's own missing bytes.
pub fn size_needs_words(option: Option<&ModelSizeOption>) -> String {
    let Some(option) = option else {
        return String::new();
    };
    let row = json!({
        "total_bytes": size_download_bytes(Some(option)),
        "vramBytes": option.vram_bytes as f64,
    });
    needs_line("", Some(&row), false)
}

/// Whether any download is running or waiting: the card's shared busy rule.
pub fn sizes_busy(install: Option<&InstallInfo>, queue: &[String]) -> bool {
    install.is_some_and(|install| install.error.as_deref().is_none_or(str::is_empty))
        || !queue.is_empty()
}

/// One size row's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SizeActions {
    pub download: bool,
    pub retry: bool,
    pub use_: bool,
    pub disabled: bool,
}

/// One size of one model, as the card shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct SizeRow {
    pub size: Option<String>,
    pub label: String,
    pub download: String,
    pub selected: bool,
    pub recommended: bool,
    pub in_use: bool,
    pub pct: Option<i64>,
    pub error: Option<String>,
    pub state: &'static str,
    pub actions: SizeActions,
}

/// The optional inputs of [`size_row`], with the JS defaults.
#[derive(Debug, Clone, Copy, Default)]
pub struct SizeRowOptions<'a> {
    /// The saved choice; `None` is Automatic.
    pub choice: Option<&'a str>,
    pub install: Option<&'a InstallInfo>,
    pub queue: &'a [String],
    pub recommended: Option<&'a str>,
    /// The model's own switch; `None` means the JS default, on.
    pub active: Option<bool>,
}

/// One size of one model, as the card shows it. `state` is one of in-use,
/// installed, downloading, failed, missing, too-big; the buttons are Download
/// (or Try again), Use, and nothing while it downloads. A download is disabled
/// while any install runs, and when the card cannot hold the size.
pub fn size_row(
    model: Option<&ModelSizeModel>,
    option: Option<&ModelSizeOption>,
    options: SizeRowOptions<'_>,
) -> SizeRow {
    let size = option.map(|option| option.size.clone());
    let id = option.map(|option| {
        if option.progress_id.is_empty() {
            size_row_id(
                model.map(|model| model.id.as_str()).unwrap_or(""),
                &option.size,
            )
        } else {
            option.progress_id.clone()
        }
    });
    let busy = sizes_busy(options.install, options.queue);
    let active = options.active.unwrap_or(true);
    let choice = options.choice.unwrap_or(SIZE_AUTO);
    let in_use = active
        && option.is_some_and(|option| option.installed)
        && model.is_some_and(|model| model.active.as_deref() == size.as_deref());
    let mut row = SizeRow {
        size: size.clone(),
        label: size_label(
            size.as_deref(),
            option.map(|option| option.vram_bytes as f64),
        ),
        download: size_download_words(option),
        selected: size.as_deref() == Some(choice),
        recommended: options
            .recommended
            .is_some_and(|recommended| size.as_deref() == Some(recommended)),
        in_use,
        pct: None,
        error: None,
        state: "missing",
        actions: SizeActions::default(),
    };
    let Some(option) = option else {
        return row;
    };
    if let Some(install) = options
        .install
        .filter(|install| Some(install.id.as_str()) == id.as_deref())
    {
        if let Some(error) = install.error.as_deref().filter(|error| !error.is_empty()) {
            row.state = "failed";
            row.error = Some(error.to_string());
            row.actions = SizeActions {
                retry: true,
                disabled: busy,
                ..SizeActions::default()
            };
            return row;
        }
        row.state = "downloading";
        let total = install.total;
        row.pct = (total > 0).then(|| {
            ((install.done as f64 / total as f64) * 100.0)
                .round()
                .clamp(0.0, 100.0) as i64
        });
        return row;
    }
    if id
        .as_deref()
        .is_some_and(|id| options.queue.iter().any(|queued| queued == id))
    {
        row.state = "queued";
        return row;
    }
    if option.installed {
        row.state = if in_use { "in-use" } else { "installed" };
        row.actions = SizeActions {
            use_: active && !in_use && size.as_deref() != Some(choice),
            ..SizeActions::default()
        };
        return row;
    }
    if option.fits == Some(false) {
        row.state = "too-big";
        return row;
    }
    row.state = "missing";
    row.actions = SizeActions {
        download: true,
        disabled: busy,
        ..SizeActions::default()
    };
    row
}

/// The plain word for a size row's state.
pub fn size_state_word(row: Option<&SizeRow>) -> String {
    let Some(row) = row else {
        return t("Not downloaded", None, None);
    };
    match row.state {
        "in-use" => t("In use", None, None),
        "installed" => t("On this PC", None, None),
        "downloading" => match row.pct {
            Some(pct) => t(
                "Downloading {pct}%",
                Some(&[("pct", pct.to_string())]),
                None,
            ),
            None => t("Downloading", None, None),
        },
        "queued" => t("Queued", None, None),
        "failed" => t("Download failed", None, None),
        "too-big" => t("Needs more video memory", None, None),
        _ => t("Not downloaded", None, None),
    }
}

/// The "Remove the other size" button's parts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OtherSize {
    pub size: &'static str,
    pub label: String,
    pub hint: String,
    pub disabled: bool,
}

/// The size the "Remove the other size" button frees: only when both sizes are
/// on this PC, and never the one in use. Nothing is removed without it.
pub fn other_size_to_remove(
    model: Option<&ModelSizeModel>,
    install: Option<&InstallInfo>,
    queue: &[String],
) -> Option<OtherSize> {
    let model = model?;
    let installed = model
        .options
        .iter()
        .filter(|option| option.installed)
        .count();
    let active = model
        .active
        .as_deref()
        .filter(|active| SIZES.contains(active))?;
    if installed < 2 {
        return None;
    }
    let size = SIZES.iter().copied().find(|size| *size != active)?;
    let option = model.options.iter().find(|option| option.size == size);
    let freed = option.map_or(0, |option| option.download_bytes);
    Some(OtherSize {
        size,
        label: t("Remove the other size", None, None),
        hint: t(
            "Frees about {size} of disk space. {name} stays.",
            Some(&[
                ("size", pack_size_words(freed as f64)),
                ("name", size_name(Some(active))),
            ]),
            None,
        ),
        disabled: sizes_busy(install, queue),
    })
}

/// The Automatic row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoRow {
    pub size: &'static str,
    pub label: String,
    pub detail: String,
    pub selected: bool,
}

/// The Automatic row: what it picks on this card, in plain words.
pub fn auto_row(
    model: Option<&ModelSizeModel>,
    choice: Option<&str>,
    free_bytes: Option<f64>,
) -> AutoRow {
    let choice = choice.unwrap_or(SIZE_AUTO);
    let pick = model
        .and_then(|model| model.active.as_deref())
        .filter(|active| SIZES.contains(active))
        .or_else(|| size_to_install(SIZE_AUTO, model, free_bytes));
    let detail = match pick {
        Some(pick) => t(
            "Picks what fits this card. Here: {name}.",
            Some(&[("name", size_name(Some(pick)))]),
            None,
        ),
        None => t("Neither size fits this card right now.", None, None),
    };
    AutoRow {
        size: SIZE_AUTO,
        label: size_name(Some(SIZE_AUTO)),
        detail,
        selected: choice == SIZE_AUTO,
    }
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
        // The card line carries one download figure, the missing files for that
        // choice, with the Spotter's shared projector counted once.
        assert_eq!(
            size_needs_words(size_option(Some(&spotter), "best")),
            "About 2.7 GB download · needs about 3.5 GB of video memory"
        );
        assert_eq!(
            size_needs_words(size_option(Some(&spotter), "small")),
            "About 1.9 GB download · needs about 2.8 GB of video memory"
        );
        assert_eq!(
            size_needs_words(size_option(Some(&decider), "best")),
            "About 3.0 GB download · needs about 4.3 GB of video memory"
        );
        assert_eq!(
            size_needs_words(size_option(Some(&decider), "small")),
            "About 1.8 GB download · needs about 3.3 GB of video memory"
        );
        let mut shared = size_option(Some(&spotter), "small").unwrap().clone();
        shared.missing_bytes = 1_107_410_272;
        assert!(
            size_needs_words(Some(&shared)).starts_with("About 1.1 GB download · "),
            "the projector is not fetched twice"
        );
        assert_eq!(
            size_download_bytes(size_option(
                Some(&model("spotter", &["best"], None, 12.0 * GIB)),
                "best"
            )),
            0.0,
            "already on this PC"
        );
        assert_eq!(size_needs_words(None), "");
    }

    #[test]
    fn each_size_row_says_its_state_and_offers_one_download_or_use_button() {
        let both = model("spotter", &["best", "small"], Some("best"), 12.0 * GIB);
        let in_use = size_row(
            Some(&both),
            size_option(Some(&both), "best"),
            SizeRowOptions::default(),
        );
        assert_eq!(in_use.state, "in-use");
        assert_eq!(size_state_word(Some(&in_use)), "In use");
        assert_eq!(in_use.actions, SizeActions::default());
        let other = size_row(
            Some(&both),
            size_option(Some(&both), "small"),
            SizeRowOptions::default(),
        );
        assert_eq!(other.state, "installed");
        assert_eq!(size_state_word(Some(&other)), "On this PC");
        assert!(other.actions.use_, "Use picks it");
        let chosen = size_row(
            Some(&both),
            size_option(Some(&both), "small"),
            SizeRowOptions {
                choice: Some("small"),
                ..SizeRowOptions::default()
            },
        );
        assert!(!chosen.actions.use_, "already chosen");
        assert!(chosen.selected);

        let fresh = model("decider", &[], None, 3.5 * GIB);
        let best = size_row(
            Some(&fresh),
            size_option(Some(&fresh), "best"),
            SizeRowOptions {
                recommended: fresh.recommended.as_deref(),
                ..SizeRowOptions::default()
            },
        );
        assert_eq!(best.state, "too-big", "Best does not fit this card");
        assert_eq!(size_state_word(Some(&best)), "Needs more video memory");
        assert!(!best.actions.download);
        let small = size_row(
            Some(&fresh),
            size_option(Some(&fresh), "small"),
            SizeRowOptions {
                recommended: fresh.recommended.as_deref(),
                ..SizeRowOptions::default()
            },
        );
        assert_eq!(small.state, "missing");
        assert!(small.recommended);
        assert!(small.actions.download);
        assert_eq!(small.download, "About 1.8 GB download");
    }

    #[test]
    fn downloads_are_disabled_while_any_install_runs_and_a_size_shows_its_own_progress() {
        let fresh = model("decider", &[], None, 12.0 * GIB);
        let other = InstallInfo {
            id: "pack:people".into(),
            done: 10,
            total: 100,
            error: None,
        };
        assert!(sizes_busy(Some(&other), &[]));
        assert!(
            !sizes_busy(
                Some(&InstallInfo {
                    error: Some("disk full".into()),
                    ..other.clone()
                }),
                &[]
            ),
            "a failure is not busy"
        );
        assert!(sizes_busy(None, &["pack:vehicles".to_string()]));
        let blocked = size_row(
            Some(&fresh),
            size_option(Some(&fresh), "small"),
            SizeRowOptions {
                install: Some(&other),
                ..SizeRowOptions::default()
            },
        );
        assert!(blocked.actions.download);
        assert!(blocked.actions.disabled);
        let mine = InstallInfo {
            id: "size:decider:small".into(),
            done: 450,
            total: 900,
            error: None,
        };
        let running = size_row(
            Some(&fresh),
            size_option(Some(&fresh), "small"),
            SizeRowOptions {
                install: Some(&mine),
                ..SizeRowOptions::default()
            },
        );
        assert_eq!(running.state, "downloading");
        assert_eq!(running.pct, Some(50));
        assert_eq!(size_state_word(Some(&running)), "Downloading 50%");
        assert!(!running.actions.download);
        let failed = size_row(
            Some(&fresh),
            size_option(Some(&fresh), "small"),
            SizeRowOptions {
                install: Some(&InstallInfo {
                    error: Some("Not enough disk space.".into()),
                    ..mine
                }),
                ..SizeRowOptions::default()
            },
        );
        assert_eq!(failed.state, "failed");
        assert!(failed.actions.retry);
        assert!(!failed.actions.disabled);
        let queued = size_row(
            Some(&fresh),
            size_option(Some(&fresh), "small"),
            SizeRowOptions {
                queue: &["size:decider:small".to_string()],
                ..SizeRowOptions::default()
            },
        );
        assert_eq!(queued.state, "queued");
    }

    #[test]
    fn remove_the_other_size_only_appears_with_both_sizes_on_this_pc_never_for_the_one_in_use() {
        let one = model("spotter", &["best"], Some("best"), 12.0 * GIB);
        assert_eq!(other_size_to_remove(Some(&one), None, &[]), None);
        let both = model("spotter", &["best", "small"], Some("best"), 12.0 * GIB);
        let remove = other_size_to_remove(Some(&both), None, &[]).unwrap();
        assert_eq!(remove.size, "small");
        assert_eq!(remove.label, "Remove the other size");
        assert!(
            remove
                .hint
                .contains("Frees about 1.9 GB of disk space. Best quality stays."),
            "{}",
            remove.hint
        );
        assert!(!remove.disabled);
        assert!(
            other_size_to_remove(
                Some(&both),
                Some(&InstallInfo {
                    id: "x".into(),
                    done: 1,
                    total: 2,
                    error: None
                }),
                &[]
            )
            .unwrap()
            .disabled
        );
        let small = model("decider", &["best", "small"], Some("small"), 12.0 * GIB);
        assert_eq!(
            other_size_to_remove(Some(&small), None, &[]).unwrap().size,
            "best"
        );
        assert_eq!(
            other_size_to_remove(
                Some(&ModelSizeModel {
                    active: None,
                    ..both
                }),
                None,
                &[]
            ),
            None
        );
    }

    #[test]
    fn automatic_says_what_it_picks_on_this_card() {
        let fresh = model("decider", &[], None, 3.5 * GIB);
        assert_eq!(
            auto_row(Some(&fresh), None, Some(3.5 * GIB)).detail,
            "Picks what fits this card. Here: Smaller and faster."
        );
        let installed = model("decider", &["best"], Some("best"), 3.5 * GIB);
        assert_eq!(
            auto_row(Some(&installed), None, Some(3.5 * GIB)).detail,
            "Picks what fits this card. Here: Best quality."
        );
        assert!(auto_row(Some(&fresh), None, Some(2.0 * GIB))
            .detail
            .contains("Neither size fits"));
        assert!(auto_row(Some(&fresh), Some("auto"), None).selected);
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

    /// The original test reads `SetupWizard.tsx` and pins the shared lines:
    /// the React card must use the same font of truth while both UIs exist.
    #[test]
    fn the_setup_wizard_draws_one_download_size_one_hint_per_model_and_no_second_skip() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../frontend/src/components/SetupWizard.tsx"
        );
        let wizard = std::fs::read_to_string(path).expect("the React setup wizard is in the tree");
        let has = |pattern: &str| {
            regex::Regex::new(pattern)
                .expect("a valid pattern")
                .is_match(&wizard)
        };
        assert!(
            has(r"needsLine\('conrod-spotter-2b'"),
            "the reader card uses the shared line"
        );
        assert!(
            has(r"needsLine\('conrod-decider-local'"),
            "the judge card uses the shared line"
        );
        assert!(
            !has(r"Download the built-in reader \(\{size\}\)"),
            "no second, contradicting size in the heading"
        );
        assert!(!has(r"Download the moment judge \(\{size\}\)"));
        assert!(
            !has(r"One download that picks up where it left off\. It carries on after setup\."),
            "no identical hint for both models"
        );
        assert!(has(
            r"Reads the subject: make, model, plate, race number, colour and caption\. One download"
        ));
        assert!(has(
            r"Judges which frames are the moment, and the shoot type\. One download"
        ));
        assert!(
            !has(r#"className="ghost" onClick=\{skip\}"#),
            "the bottom-left duplicate Skip setup is gone"
        );
    }

    #[test]
    fn an_installed_size_with_the_model_switched_off_is_not_in_use() {
        let decider = model("decider", &["best"], Some("best"), 12.0 * GIB);
        let off = size_row(
            Some(&decider),
            size_option(Some(&decider), "best"),
            SizeRowOptions {
                active: Some(false),
                ..SizeRowOptions::default()
            },
        );
        assert_eq!(off.state, "installed");
        assert!(!off.in_use);
        assert!(
            !off.actions.use_,
            "picking a size does not switch the model on"
        );
        let on = size_row(
            Some(&decider),
            size_option(Some(&decider), "best"),
            SizeRowOptions {
                active: Some(true),
                ..SizeRowOptions::default()
            },
        );
        assert_eq!(on.state, "in-use");
    }
}
