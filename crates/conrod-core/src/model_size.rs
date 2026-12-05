//! Two sizes of each built-in model: Best quality and Smaller and faster.
//!
//! The Spotter and the Decider each ship a full build and a smaller 4-bit
//! build of the same version. The photographer picks one setting,
//! `model_size`: `auto` (the default), `best` or `small`. It is kept per model
//! here (a [`ModelSize`] for each [`SizedModel`]) so the two can be split
//! later without touching the callers.
//!
//! Everything in this module is pure: the variant tables and the two choices,
//! which size to install and which installed size to load. Disk truth and the
//! process-wide setting live in [`crate::models`].

use crate::models;

const GIB: u64 = 1 << 30;

/// The settings value that lets the free video memory decide.
pub const SIZE_AUTO: &str = "auto";

/// One size of a built-in model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ModelSize {
    /// The full build: best quality.
    Best,
    /// The 4-bit build: less video memory, about the same accuracy.
    Small,
}

impl ModelSize {
    /// Best first: the order a choice prefers them in.
    pub const ALL: [ModelSize; 2] = [ModelSize::Best, ModelSize::Small];

    /// The stable word in settings and on the wire (never shown).
    pub fn word(self) -> &'static str {
        match self {
            ModelSize::Best => "best",
            ModelSize::Small => "small",
        }
    }

    /// `best` or `small`, any case and spacing; anything else is `None`.
    pub fn parse(word: &str) -> Option<ModelSize> {
        match word.trim().to_ascii_lowercase().as_str() {
            "best" => Some(ModelSize::Best),
            "small" => Some(ModelSize::Small),
            _ => None,
        }
    }

    /// The other size.
    pub fn other(self) -> ModelSize {
        match self {
            ModelSize::Best => ModelSize::Small,
            ModelSize::Small => ModelSize::Best,
        }
    }
}

/// The photographer's setting: let the card decide, or one fixed size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SizeChoice {
    #[default]
    Auto,
    Fixed(ModelSize),
}

impl SizeChoice {
    /// The setting's value. A missing, empty or unknown word is `auto`, so an
    /// old or hand-edited settings file keeps working.
    pub fn parse(word: &str) -> SizeChoice {
        ModelSize::parse(word).map_or(SizeChoice::Auto, SizeChoice::Fixed)
    }

    pub fn word(self) -> &'static str {
        match self {
            SizeChoice::Auto => SIZE_AUTO,
            SizeChoice::Fixed(size) => size.word(),
        }
    }
}

/// A built-in model that comes in two sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SizedModel {
    Spotter,
    Decider,
}

/// The files and the costs of one size of one model.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Variant {
    pub model: SizedModel,
    pub size: ModelSize,
    /// Manifest ids (file names) of the weights and the vision projector.
    pub weights: &'static str,
    pub mmproj: &'static str,
    /// The pointer file's roles for the two files (see [`models::ROLES`]).
    /// Each size has its own, so an update to one never replaces the other.
    pub weights_role: &'static str,
    pub mmproj_role: &'static str,
    /// Download sizes of the two files, from `scripts/assets.json`.
    pub weights_bytes: u64,
    pub mmproj_bytes: u64,
    /// The video memory reserved for it: the measured footprint plus a
    /// quarter of a GiB.
    pub vram_bytes: u64,
}

impl Variant {
    pub fn files(&self) -> [&'static str; 2] {
        [self.weights, self.mmproj]
    }

    /// The whole download when neither file is on this PC.
    pub fn download_bytes(&self) -> u64 {
        self.weights_bytes + self.mmproj_bytes
    }

    /// The files still to fetch: the ones `present` does not find. The
    /// Spotter's two sizes share one projector, so a PC with one size only
    /// downloads the other size's weights.
    pub fn missing(&self, present: impl Fn(&str) -> bool) -> Vec<&'static str> {
        self.files().into_iter().filter(|f| !present(f)).collect()
    }

    /// The bytes [`Variant::missing`] would download.
    pub fn missing_bytes(&self, present: impl Fn(&str) -> bool) -> u64 {
        let mut total = 0;
        if !present(self.weights) {
            total += self.weights_bytes;
        }
        if !present(self.mmproj) {
            total += self.mmproj_bytes;
        }
        total
    }
}

/// The Spotter: Best is 3.22 GiB measured, Smaller 2.52 GiB and 22 percent
/// faster per crop. Both use the same F16 projector.
pub static SPOTTER_VARIANTS: [Variant; 2] = [
    Variant {
        model: SizedModel::Spotter,
        size: ModelSize::Best,
        weights: models::SPOTTER,
        mmproj: models::SPOTTER_MMPROJ,
        weights_role: "spotter",
        mmproj_role: "spotter-mmproj",
        weights_bytes: 1_834_427_520,
        mmproj_bytes: 819_394_784,
        vram_bytes: 35 * GIB / 10,
    },
    Variant {
        model: SizedModel::Spotter,
        size: ModelSize::Small,
        weights: models::SPOTTER_SMALL,
        mmproj: models::SPOTTER_MMPROJ,
        weights_role: "spotter-small",
        mmproj_role: "spotter-small-mmproj",
        weights_bytes: 1_107_410_272,
        mmproj_bytes: 819_394_784,
        vram_bytes: 275 * GIB / 100,
    },
];

/// The Decider: Best is 3.98 GiB measured, Smaller 3.04 GiB with the same
/// accuracy and speed. Smaller has its own 8-bit projector.
pub static DECIDER_VARIANTS: [Variant; 2] = [
    Variant {
        model: SizedModel::Decider,
        size: ModelSize::Best,
        weights: models::DECIDER_2B,
        mmproj: models::DECIDER_2B_MMPROJ,
        weights_role: "decider",
        mmproj_role: "decider-mmproj",
        weights_bytes: 2_165_040_512,
        mmproj_bytes: 819_394_816,
        vram_bytes: 4 * GIB + GIB / 4,
    },
    Variant {
        model: SizedModel::Decider,
        size: ModelSize::Small,
        weights: models::DECIDER_SMALL,
        mmproj: models::DECIDER_SMALL_MMPROJ,
        weights_role: "decider-small",
        mmproj_role: "decider-small-mmproj",
        weights_bytes: 1_357_800_832,
        mmproj_bytes: 445_053_152,
        vram_bytes: 33 * GIB / 10,
    },
];

impl SizedModel {
    pub const ALL: [SizedModel; 2] = [SizedModel::Spotter, SizedModel::Decider];

    /// The stable id (`spotter`, `decider`), the same as the update tracker's.
    pub fn id(self) -> &'static str {
        match self {
            SizedModel::Spotter => "spotter",
            SizedModel::Decider => "decider",
        }
    }

    pub fn parse(id: &str) -> Option<SizedModel> {
        SizedModel::ALL
            .into_iter()
            .find(|model| model.id().eq_ignore_ascii_case(id.trim()))
    }

    /// Both sizes, Best first.
    pub fn variants(self) -> &'static [Variant; 2] {
        match self {
            SizedModel::Spotter => &SPOTTER_VARIANTS,
            SizedModel::Decider => &DECIDER_VARIANTS,
        }
    }

    pub fn variant(self, size: ModelSize) -> &'static Variant {
        let [best, small] = self.variants();
        match size {
            ModelSize::Best => best,
            ModelSize::Small => small,
        }
    }

    /// The model whose Best weights are `weights` (a reader pack's file).
    pub fn for_best_weights(weights: &str) -> Option<SizedModel> {
        SizedModel::ALL
            .into_iter()
            .find(|model| model.variant(ModelSize::Best).weights == weights)
    }
}

/// Every variant of every sized model.
pub fn all_variants() -> impl Iterator<Item = &'static Variant> {
    SPOTTER_VARIANTS.iter().chain(DECIDER_VARIANTS.iter())
}

/// The variant whose weights file is `name`.
pub fn variant_for_weights(name: &str) -> Option<&'static Variant> {
    all_variants().find(|variant| variant.weights == name)
}

/// Whether `name` is a file only a Smaller build uses (never a Best one).
pub fn small_only(name: &str) -> bool {
    let uses = |size: ModelSize| {
        all_variants()
            .filter(|variant| variant.size == size)
            .any(|variant| variant.files().contains(&name))
    };
    uses(ModelSize::Small) && !uses(ModelSize::Best)
}

/// Whether a pointer role belongs to a Smaller build.
pub fn small_role(role: &str) -> bool {
    all_variants()
        .filter(|variant| variant.size == ModelSize::Small)
        .any(|variant| variant.weights_role == role || variant.mmproj_role == role)
}

/// Which size to install when the photographer asks for the model. A fixed
/// choice is that size. `auto` is Best when it fits the free video memory,
/// else Smaller when that fits, else `None` (the "not enough video memory"
/// state). Unknown free memory (no card could be asked) installs Best, as
/// before sizes existed.
pub fn install_choice(
    model: SizedModel,
    choice: SizeChoice,
    free: Option<u64>,
) -> Option<ModelSize> {
    match choice {
        SizeChoice::Fixed(size) => Some(size),
        SizeChoice::Auto => match free {
            None => Some(ModelSize::Best),
            Some(free) => ModelSize::ALL
                .into_iter()
                .find(|size| model.variant(*size).vram_bytes <= free),
        },
    }
}

/// Which installed size to load. A fixed choice loads that size when it is
/// installed, else the other one (a reader that works beats none). `auto`
/// with one size installed loads it: an installed Best is never swapped for
/// Smaller behind the photographer's back. With both installed, `auto` loads
/// Best when it fits the free memory (or the memory is unknown), else
/// Smaller. Nothing installed is `None`.
pub fn load_choice(
    model: SizedModel,
    choice: SizeChoice,
    installed: impl Fn(ModelSize) -> bool,
    free: Option<u64>,
) -> Option<ModelSize> {
    let best = installed(ModelSize::Best);
    let small = installed(ModelSize::Small);
    match choice {
        SizeChoice::Fixed(size) => {
            let (wanted, other) = match size {
                ModelSize::Best => (best, small),
                ModelSize::Small => (small, best),
            };
            if wanted {
                Some(size)
            } else if other {
                Some(size.other())
            } else {
                None
            }
        }
        SizeChoice::Auto => match (best, small) {
            (true, true) => {
                let need = model.variant(ModelSize::Best).vram_bytes;
                let fits = free.is_none_or(|free| need <= free);
                Some(if fits {
                    ModelSize::Best
                } else {
                    ModelSize::Small
                })
            }
            (true, false) => Some(ModelSize::Best),
            (false, true) => Some(ModelSize::Small),
            (false, false) => None,
        },
    }
}

/// The size a status line talks about: the one that would load, else the one
/// a download would fetch, else Smaller (the smallest need, for the "not
/// enough video memory" line).
pub fn effective(
    model: SizedModel,
    choice: SizeChoice,
    installed: impl Fn(ModelSize) -> bool,
    free: Option<u64>,
) -> ModelSize {
    load_choice(model, choice, installed, free)
        .or_else(|| install_choice(model, choice, free))
        .unwrap_or(ModelSize::Small)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gib(value: f64) -> Option<u64> {
        Some((value * GIB as f64) as u64)
    }

    #[test]
    fn the_size_words_round_trip_and_an_unknown_setting_is_auto() {
        for size in ModelSize::ALL {
            assert_eq!(ModelSize::parse(size.word()), Some(size));
            assert_eq!(SizeChoice::parse(size.word()), SizeChoice::Fixed(size));
            assert_eq!(size.other().other(), size);
        }
        assert_eq!(ModelSize::parse(" BEST "), Some(ModelSize::Best));
        for word in ["", "auto", "AUTO", "q4", "medium", "smaller"] {
            assert_eq!(SizeChoice::parse(word), SizeChoice::Auto, "{word}");
        }
        assert_eq!(SizeChoice::default(), SizeChoice::Auto);
        assert_eq!(SizeChoice::Auto.word(), "auto");
        assert_eq!(SizeChoice::Fixed(ModelSize::Small).word(), "small");
        assert_eq!(SizedModel::parse("Decider"), Some(SizedModel::Decider));
        assert_eq!(SizedModel::parse("vision"), None);
    }

    #[test]
    fn each_variant_names_its_own_files_and_the_spotter_shares_its_projector() {
        let best = SizedModel::Spotter.variant(ModelSize::Best);
        let small = SizedModel::Spotter.variant(ModelSize::Small);
        assert_eq!(best.files(), [models::SPOTTER, models::SPOTTER_MMPROJ]);
        assert_eq!(
            small.files(),
            [models::SPOTTER_SMALL, models::SPOTTER_MMPROJ]
        );
        assert_eq!(best.mmproj, small.mmproj, "one projector for both sizes");
        assert_ne!(best.mmproj_role, small.mmproj_role, "own roles");
        let best = SizedModel::Decider.variant(ModelSize::Best);
        let small = SizedModel::Decider.variant(ModelSize::Small);
        assert_eq!(
            best.files(),
            [models::DECIDER_2B, models::DECIDER_2B_MMPROJ]
        );
        assert_eq!(
            small.files(),
            [models::DECIDER_SMALL, models::DECIDER_SMALL_MMPROJ]
        );
        assert_eq!(small.download_bytes(), 1_802_853_984);
        for variant in all_variants() {
            assert_eq!(variant.model.variant(variant.size), variant);
            assert_eq!(variant_for_weights(variant.weights), Some(variant));
            assert!(variant.vram_bytes > variant.download_bytes() / 2);
        }
        // Smaller always needs less memory and a smaller download.
        for model in SizedModel::ALL {
            let [best, small] = model.variants();
            assert!(small.vram_bytes < best.vram_bytes);
            assert!(small.download_bytes() < best.download_bytes());
        }
        assert!(small_only(models::SPOTTER_SMALL));
        assert!(small_only(models::DECIDER_SMALL_MMPROJ));
        assert!(!small_only(models::SPOTTER_MMPROJ), "shared with Best");
        assert!(!small_only(models::DECIDER_2B));
        assert!(small_role("spotter-small-mmproj"));
        assert!(!small_role("spotter-mmproj"));
        assert_eq!(
            SizedModel::for_best_weights(models::SPOTTER),
            Some(SizedModel::Spotter)
        );
        assert_eq!(SizedModel::for_best_weights(models::SPOTTER_SMALL), None);
    }

    #[test]
    fn a_pc_with_one_size_downloads_only_what_the_other_size_lacks() {
        let small = SizedModel::Spotter.variant(ModelSize::Small);
        let have_best = |name: &str| [models::SPOTTER, models::SPOTTER_MMPROJ].contains(&name);
        assert_eq!(small.missing(have_best), vec![models::SPOTTER_SMALL]);
        assert_eq!(small.missing_bytes(have_best), 1_107_410_272);
        let nothing = |_: &str| false;
        assert_eq!(small.missing(nothing).len(), 2);
        assert_eq!(small.missing_bytes(nothing), small.download_bytes());
        // The Decider's Smaller build has its own projector: both files.
        let decider = SizedModel::Decider.variant(ModelSize::Small);
        let best_files = [models::DECIDER_2B, models::DECIDER_2B_MMPROJ];
        let have_best = |name: &str| best_files.contains(&name);
        assert_eq!(decider.missing(have_best).len(), 2);
    }

    #[test]
    fn auto_installs_what_fits_the_free_video_memory() {
        let pick = |model, free| install_choice(model, SizeChoice::Auto, free);
        use ModelSize::{Best, Small};
        use SizedModel::{Decider, Spotter};
        // Spotter: Best needs 3.5 GiB, Smaller 2.75 GiB.
        assert_eq!(pick(Spotter, gib(12.0)), Some(Best));
        assert_eq!(pick(Spotter, gib(6.0)), Some(Best));
        assert_eq!(pick(Spotter, gib(4.0)), Some(Best));
        assert_eq!(pick(Spotter, gib(3.4)), Some(Small));
        assert_eq!(pick(Spotter, gib(2.9)), Some(Small));
        assert_eq!(pick(Spotter, gib(2.0)), None);
        // Decider: Best needs 4.25 GiB, Smaller 3.3 GiB.
        assert_eq!(pick(Decider, gib(12.0)), Some(Best));
        assert_eq!(pick(Decider, gib(6.0)), Some(Best));
        assert_eq!(pick(Decider, gib(4.0)), Some(Small));
        assert_eq!(pick(Decider, gib(3.4)), Some(Small));
        assert_eq!(pick(Decider, gib(2.9)), None);
        assert_eq!(pick(Decider, gib(2.0)), None);
        // No card to ask: Best, as before sizes existed.
        assert_eq!(pick(Decider, None), Some(Best));
        // A fixed choice is that size, whatever the card says.
        let fixed = SizeChoice::Fixed(Small);
        assert_eq!(install_choice(Decider, fixed, gib(12.0)), Some(Small));
        let fixed = SizeChoice::Fixed(Best);
        assert_eq!(install_choice(Decider, fixed, gib(2.0)), Some(Best));
    }

    #[test]
    fn an_installed_best_is_kept_and_both_installed_prefer_the_one_that_fits() {
        use ModelSize::{Best, Small};
        let model = SizedModel::Decider;
        let only_best = |s: ModelSize| s == Best;
        let only_small = |s: ModelSize| s == Small;
        let both = |_: ModelSize| true;
        let none = |_: ModelSize| false;
        let auto = SizeChoice::Auto;
        // One size installed: that one, even when it does not fit.
        assert_eq!(load_choice(model, auto, only_best, gib(3.4)), Some(Best));
        assert_eq!(load_choice(model, auto, only_small, gib(9.0)), Some(Small));
        // Both: Best when it fits (or nobody can tell), else Smaller.
        for (free, want) in [
            (gib(12.0), Best),
            (gib(6.0), Best),
            (gib(4.0), Small),
            (gib(3.4), Small),
            (gib(2.9), Small),
            (gib(2.0), Small),
            (None, Best),
        ] {
            let got = load_choice(model, auto, both, free);
            assert_eq!(got, Some(want), "{free:?}");
        }
        assert_eq!(load_choice(model, auto, none, gib(12.0)), None);
        // A fixed choice wins when it is installed, else the other one loads.
        let small = SizeChoice::Fixed(Small);
        assert_eq!(load_choice(model, small, both, gib(12.0)), Some(Small));
        assert_eq!(load_choice(model, small, only_best, gib(12.0)), Some(Best));
        let best = SizeChoice::Fixed(Best);
        assert_eq!(load_choice(model, best, both, gib(2.0)), Some(Best));
        assert_eq!(load_choice(model, best, none, gib(2.0)), None);
        // The status size: loaded, else the install pick, else Smaller.
        assert_eq!(effective(model, auto, none, gib(6.0)), Best);
        assert_eq!(effective(model, auto, none, gib(3.4)), Small);
        assert_eq!(effective(model, auto, none, gib(2.0)), Small);
        assert_eq!(effective(model, auto, only_best, gib(2.0)), Best);
    }
}
