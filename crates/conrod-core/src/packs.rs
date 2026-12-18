//! Reader packs: which trained vision model reads an album's subjects.
//!
//! A pack is one GGUF and its projector, with the metadata Conrod needs to
//! choose it, describe it and fetch it. The file sizes and hashes are not here:
//! they come from `scripts/assets.json`, which pins every file and carries the
//! pack id as a join key. This table owns the *selection*: what each reader
//! reads and which of the forty shoot presets it is best for.
//!
//! The table has all seven entries from day one so selection, fallback and the
//! tests are complete even while only `vehicles` and `stock` are published.

use crate::profile::ShootPreset;
use crate::settings::Settings;

/// The settings value that means "let the album's shoot type decide".
pub const PACK_AUTO: &str = "auto";

const GIB: u64 = 1 << 30;

/// One trained reader and what it is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VisionPack {
    /// Stable key in settings, rows, logs and filenames. Never shown.
    pub id: &'static str,
    /// The only name the photographer sees.
    pub name: &'static str,
    /// Subject nouns for the card and the review line.
    pub reads: &'static [&'static str],
    /// The shoot presets this reader is best for.
    pub presets: &'static [ShootPreset],
    /// Manifest id of the GGUF weights.
    pub weights: &'static str,
    /// Manifest id of the vision projector.
    pub mmproj: &'static str,
    /// The measured serve footprint, for the fit check.
    pub vram_bytes: u64,
    /// Prompt files the reader may use, compiled into the binary.
    pub prompts: &'static [&'static str],
    /// Licence shown on the card and written beside the files.
    pub licence: &'static str,
    /// Where the files came from.
    pub source: &'static str,
    /// Bumped when the files change.
    pub version: &'static str,
    /// Whether the manifest has pinned files for it.
    pub published: bool,
}

impl VisionPack {
    /// Whether this is the built-in model that makes the fallback honest,
    /// rather than a reader the photographer chooses.
    pub fn is_stock(&self) -> bool {
        self.id == "stock"
    }
}

const VEHICLE_PROMPTS: &[&str] = &[
    "car.txt",
    "bike.txt",
    "heavy_vehicle.txt",
    "cyclist.txt",
    "train.txt",
    "ship.txt",
    "aircraft.txt",
    "player.txt",
    "general.txt",
];

const VEHICLE_PRESETS: &[ShootPreset] = &[
    ShootPreset::Motorsport,
    ShootPreset::MotorsportTrack,
    ShootPreset::MotorsportRally,
    ShootPreset::MotorsportBikeRoad,
    ShootPreset::MotorsportBikeDirt,
    ShootPreset::MotorsportDrift,
    ShootPreset::MotorsportDrag,
    ShootPreset::MotorsportBurnouts,
    ShootPreset::MotorsportBikeStunt,
    ShootPreset::HeavyVehicle,
    ShootPreset::MotorsportMeet,
    ShootPreset::MotorsportBikeMeet,
    ShootPreset::AutoDealer,
];

const PEOPLE_PRESETS: &[ShootPreset] = &[
    ShootPreset::Portrait,
    ShootPreset::PortraitGroup,
    ShootPreset::PortraitCouple,
    ShootPreset::PortraitPets,
    ShootPreset::Event,
    ShootPreset::EventShows,
    ShootPreset::EventParties,
    ShootPreset::Wedding,
    ShootPreset::Concert,
];

const SPORT_PRESETS: &[ShootPreset] = &[
    ShootPreset::SportField,
    ShootPreset::SportCourt,
    ShootPreset::SportCycling,
    ShootPreset::SportAction,
    ShootPreset::SportRodeo,
    ShootPreset::SportEquestrian,
];

const WILDLIFE_PRESETS: &[ShootPreset] =
    &[ShootPreset::WildlifeBirds, ShootPreset::WildlifeMammals];

const ARCHITECTURE_PRESETS: &[ShootPreset] =
    &[ShootPreset::PropertyListing, ShootPreset::PropertyReport];

const GENERAL_PRESETS: &[ShootPreset] = &[
    ShootPreset::Mix,
    ShootPreset::Street,
    ShootPreset::Landscape,
    ShootPreset::NatureMacro,
    ShootPreset::Astro,
    ShootPreset::Rail,
    ShootPreset::Maritime,
    ShootPreset::Aviation,
];

/// Cars and bikes: the v4 spotter that ships today.
pub const VEHICLES: VisionPack = VisionPack {
    id: "vehicles",
    name: "Cars and bikes",
    reads: &["cars", "motorcycles", "trucks", "buses"],
    presets: VEHICLE_PRESETS,
    weights: crate::models::SPOTTER,
    mmproj: crate::models::SPOTTER_MMPROJ,
    vram_bytes: 35 * GIB / 10,
    prompts: VEHICLE_PROMPTS,
    licence: "Apache-2.0",
    source: "https://huggingface.co/kapsikkum/conrod-spotter-2b",
    version: "v4",
    published: true,
};

pub const PEOPLE: VisionPack = VisionPack {
    id: "people",
    name: "People",
    reads: &["people", "faces", "expressions", "pets"],
    presets: PEOPLE_PRESETS,
    weights: "conrod-people-2b-v1-q8_0.gguf",
    mmproj: "mmproj-conrod-people-2b-v1-f16.gguf",
    vram_bytes: 35 * GIB / 10,
    prompts: &["general.txt"],
    licence: "Apache-2.0",
    source: "https://huggingface.co/kapsikkum/conrod-people-2b",
    version: "v1",
    published: false,
};

pub const SPORT: VisionPack = VisionPack {
    id: "sport",
    name: "Sport",
    reads: &["athletes", "ball", "horse and rider"],
    presets: SPORT_PRESETS,
    weights: "conrod-sport-2b-v1-q8_0.gguf",
    mmproj: "mmproj-conrod-sport-2b-v1-f16.gguf",
    vram_bytes: 35 * GIB / 10,
    prompts: &["general.txt"],
    licence: "Apache-2.0",
    source: "https://huggingface.co/kapsikkum/conrod-sport-2b",
    version: "v1",
    published: false,
};

pub const WILDLIFE: VisionPack = VisionPack {
    id: "wildlife",
    name: "Wildlife",
    reads: &["birds", "mammals"],
    presets: WILDLIFE_PRESETS,
    weights: "conrod-wildlife-2b-v1-q8_0.gguf",
    mmproj: "mmproj-conrod-wildlife-2b-v1-f16.gguf",
    vram_bytes: 35 * GIB / 10,
    prompts: &["general.txt"],
    licence: "Apache-2.0",
    source: "https://huggingface.co/kapsikkum/conrod-wildlife-2b",
    version: "v1",
    published: false,
};

pub const ARCHITECTURE: VisionPack = VisionPack {
    id: "architecture",
    name: "Buildings",
    reads: &["rooms", "exteriors", "defects"],
    presets: ARCHITECTURE_PRESETS,
    weights: "conrod-architecture-2b-v1-q8_0.gguf",
    mmproj: "mmproj-conrod-architecture-2b-v1-f16.gguf",
    vram_bytes: 35 * GIB / 10,
    prompts: &["general.txt"],
    licence: "Apache-2.0",
    source: "https://huggingface.co/kapsikkum/conrod-architecture-2b",
    version: "v1",
    published: false,
};

pub const GENERAL: VisionPack = VisionPack {
    id: "general",
    name: "General reader",
    reads: &["anything"],
    presets: GENERAL_PRESETS,
    weights: "conrod-general-2b-v1-q8_0.gguf",
    mmproj: "mmproj-conrod-general-2b-v1-f16.gguf",
    vram_bytes: 35 * GIB / 10,
    prompts: &["general.txt"],
    licence: "Apache-2.0",
    source: "https://huggingface.co/kapsikkum/conrod-general-2b",
    version: "v1",
    published: false,
};

/// The existing Qwen3-VL-8B pair: the safety net, never a photographer's pick.
pub const STOCK: VisionPack = VisionPack {
    id: "stock",
    name: "Built-in general model",
    reads: &["anything"],
    presets: &[],
    weights: crate::models::VISION,
    mmproj: crate::models::VISION_MMPROJ,
    vram_bytes: 6 * GIB,
    prompts: &["general.txt"],
    licence: "Apache-2.0",
    source: "https://huggingface.co/Qwen/Qwen3-VL-8B-Instruct-GGUF",
    version: "v1",
    published: true,
};

/// Every reader, specific first and the stock fallback last.
pub static PACKS: [VisionPack; 7] = [
    VEHICLES,
    PEOPLE,
    SPORT,
    WILDLIFE,
    ARCHITECTURE,
    GENERAL,
    STOCK,
];

/// The pack with this id, if the table knows it.
pub fn pack_for_id(id: &str) -> Option<&'static VisionPack> {
    let id = id.trim();
    PACKS.iter().find(|pack| pack.id.eq_ignore_ascii_case(id))
}

/// The reader a shoot preset wants. Never `None`: [`ShootPreset::Auto`] and
/// [`ShootPreset::Mix`] both resolve to the general reader.
pub fn pack_for_preset(preset: ShootPreset) -> &'static VisionPack {
    PACKS
        .iter()
        .find(|pack| pack.presets.contains(&preset))
        .unwrap_or_else(|| pack_for_id("general").expect("the general pack is in the table"))
}

/// Why a particular reader is the one that will read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChoiceReason {
    /// The shoot type's own reader is installed.
    Wanted,
    /// The category reader is missing; the general reader is reading instead.
    GeneralReader,
    /// The category reader is missing; the built-in model is reading instead.
    Stock,
    /// Nothing local can read; an online helper is enabled and allowed.
    Online,
    /// Nothing can read.
    Off,
    /// The photographer chose this reader in Settings.
    Override,
    /// The photographer's chosen reader is missing; a fallback is reading.
    OverrideMissing,
}

impl ChoiceReason {
    /// The stable word (never shown to a photographer).
    pub fn word(self) -> &'static str {
        match self {
            ChoiceReason::Wanted => "wanted",
            ChoiceReason::GeneralReader => "general",
            ChoiceReason::Stock => "stock",
            ChoiceReason::Online => "online",
            ChoiceReason::Off => "off",
            ChoiceReason::Override => "override",
            ChoiceReason::OverrideMissing => "override_missing",
        }
    }
}

/// What will read, why, and what the shoot type asked for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Choice {
    /// What will read. For [`ChoiceReason::Online`] and [`ChoiceReason::Off`]
    /// nothing local reads; `pack` is then the reader the shoot type wanted,
    /// and callers must check [`Choice::reads_locally`] before using it.
    pub pack: &'static VisionPack,
    pub reason: ChoiceReason,
    /// What the shoot type asked for.
    pub wanted: &'static VisionPack,
    /// A Settings choice, not the preset.
    pub overridden: bool,
}

impl Choice {
    /// Whether this choice reads on this machine (a local pack, not online and
    /// not off).
    pub fn reads_locally(&self) -> bool {
        matches!(
            self.reason,
            ChoiceReason::Wanted
                | ChoiceReason::GeneralReader
                | ChoiceReason::Stock
                | ChoiceReason::Override
                | ChoiceReason::OverrideMissing
        )
    }
}

/// The choice with real disk truth.
pub fn choose(settings: &Settings, preset: ShootPreset) -> Choice {
    choose_with(settings, preset, crate::models::pack_installed)
}

/// [`choose`] with the install predicate passed in, so it is pure and tests can
/// stub which packs are on disk.
///
/// A shoot type this build does not offer reads as its enabled fallback (see
/// [`crate::capabilities::resolve_preset`]): an album already stored with a
/// disabled type keeps its own policy and still scans, it just never pulls a
/// reader that was never trained for it.
pub fn choose_with(
    settings: &Settings,
    preset: ShootPreset,
    installed: impl Fn(&VisionPack) -> bool,
) -> Choice {
    let preset = crate::capabilities::resolve_preset(preset, settings);
    let wanted = pack_for_preset(preset);
    let word = settings.vlm_pack.trim();
    let has_override = !word.is_empty() && !word.eq_ignore_ascii_case(PACK_AUTO);
    if has_override {
        if let Some(pack) = pack_for_id(word) {
            if installed(pack) {
                return Choice {
                    pack,
                    reason: ChoiceReason::Override,
                    wanted,
                    overridden: true,
                };
            }
            return fallback(wanted, true, settings, &installed);
        }
        // An unknown id is not a reader this build knows: treat it as auto.
    }
    // An album with no type yet (Auto) or a deliberately mixed one keeps
    // today's default when the general reader does not exist: the vehicles
    // reader when it is installed, then the stock pair.
    if matches!(preset, ShootPreset::Auto | ShootPreset::Mix) {
        let general = pack_for_id("general").expect("the general pack is in the table");
        if installed(general) {
            return Choice {
                pack: general,
                reason: ChoiceReason::Wanted,
                wanted,
                overridden: false,
            };
        }
        let vehicles = pack_for_id("vehicles").expect("the vehicles pack is in the table");
        if installed(vehicles) {
            return Choice {
                pack: vehicles,
                reason: ChoiceReason::Wanted,
                wanted,
                overridden: false,
            };
        }
    }
    fallback(wanted, false, settings, &installed)
}

/// Steps 1 to 5 of the fallback chain for a pack the shoot type wanted.
fn fallback(
    wanted: &'static VisionPack,
    override_missing: bool,
    settings: &Settings,
    installed: &impl Fn(&VisionPack) -> bool,
) -> Choice {
    let reason = |normal: ChoiceReason| {
        if override_missing && matches!(normal, ChoiceReason::GeneralReader | ChoiceReason::Stock) {
            ChoiceReason::OverrideMissing
        } else {
            normal
        }
    };
    // Step 1: the wanted reader is installed. A missing manual choice falls
    // past its category to the general reader, never to a silent category pick.
    if !override_missing && installed(wanted) {
        return Choice {
            pack: wanted,
            reason: ChoiceReason::Wanted,
            wanted,
            overridden: false,
        };
    }
    // Step 2: the general reader, unless it is the one that was wanted.
    let general = pack_for_id("general").expect("the general pack is in the table");
    if wanted.id != general.id && installed(general) {
        return Choice {
            pack: general,
            reason: reason(ChoiceReason::GeneralReader),
            wanted,
            overridden: override_missing,
        };
    }
    // Step 3: the stock pair. A wanted stock that is missing skips step 2
    // (there is nothing between it and the online helper).
    let stock = pack_for_id("stock").expect("the stock pack is in the table");
    if installed(stock) {
        return Choice {
            pack: stock,
            reason: reason(ChoiceReason::Stock),
            wanted,
            overridden: override_missing,
        };
    }
    // Step 4: an online helper the photographer already enabled and keyed.
    if online_helper(settings) {
        return Choice {
            pack: wanted,
            reason: reason(ChoiceReason::Online),
            wanted,
            overridden: override_missing,
        };
    }
    // Step 5: nothing can read. Culling, grouping and writing still run.
    Choice {
        pack: wanted,
        reason: reason(ChoiceReason::Off),
        wanted,
        overridden: override_missing,
    }
}

/// Whether an enabled vision service lives anywhere but this machine.
fn online_helper(settings: &Settings) -> bool {
    if !settings.use_vlm {
        return false;
    }
    let cloud = |provider: &str, host: &str| {
        crate::settings::is_vision_provider(provider)
            && !provider.eq_ignore_ascii_case("builtin")
            && !(provider.eq_ignore_ascii_case("ollama") && loopback(host))
    };
    if !settings.vlm_services.is_empty() {
        return settings
            .vlm_services
            .iter()
            .any(|service| service.enabled && cloud(&service.provider, &service.host));
    }
    cloud(&settings.vlm_provider, &settings.vlm_host)
}

/// Whether a host names this machine. A LAN Ollama is still somebody's PC, but
/// the fallback line only offers "your online helper", so keep this to loopback.
fn loopback(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return false;
    }
    let after_scheme = match trimmed.split_once("://") {
        Some((scheme, rest)) => {
            if scheme.is_empty()
                || !scheme
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
            {
                return false;
            }
            rest
        }
        None => trimmed,
    };
    let authority = after_scheme.split(['/', '?', '#']).next().unwrap_or("");
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    if host_port.is_empty() {
        return false;
    }
    let host = if let Some(bracketed) = host_port.strip_prefix('[') {
        let Some((inner, rest)) = bracketed.split_once(']') else {
            return false;
        };
        if let Some(port) = rest.strip_prefix(':') {
            if port.parse::<u16>().is_err() {
                return false;
            }
        } else if !rest.is_empty() {
            return false;
        }
        inner
    } else if host_port.parse::<std::net::Ipv6Addr>().is_ok() {
        host_port
    } else {
        match host_port.rsplit_once(':') {
            Some((h, port)) => {
                if port.parse::<u16>().is_err() {
                    return false;
                }
                h
            }
            None => host_port,
        }
    };
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host == "localhost" || (host.ends_with(".localhost") && !host.starts_with('.')) {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip.is_loopback(),
        Err(_) => false,
    }
}

/// The pack that will actually read, for callers that have a shoot preset but
/// not the full settings (prompt selection): the manual choice, the shoot
/// type's reader, the general reader, then the stock pair.
pub fn reading_pack_with(
    word: &str,
    preset: ShootPreset,
    installed: impl Fn(&VisionPack) -> bool,
) -> &'static VisionPack {
    let wanted = pack_for_preset(preset);
    let general = pack_for_id("general").expect("the general pack is in the table");
    let stock = pack_for_id("stock").expect("the stock pack is in the table");
    let word = word.trim();
    if !word.is_empty() && !word.eq_ignore_ascii_case(PACK_AUTO) {
        if let Some(pack) = pack_for_id(word) {
            if installed(pack) {
                return pack;
            }
            if wanted.id != general.id && installed(general) {
                return general;
            }
            return if installed(stock) { stock } else { wanted };
        }
    }
    if matches!(preset, ShootPreset::Auto | ShootPreset::Mix) {
        if installed(general) {
            return general;
        }
        let vehicles = pack_for_id("vehicles").expect("the vehicles pack is in the table");
        if installed(vehicles) {
            return vehicles;
        }
        return if installed(stock) { stock } else { wanted };
    }
    if installed(wanted) {
        return wanted;
    }
    if wanted.id != general.id && installed(general) {
        return general;
    }
    if installed(stock) {
        return stock;
    }
    wanted
}

/// The reader a view with no album context should show: the Settings override,
/// else the vehicles pack when it is installed, else the stock pair.
pub fn default_for(settings: &Settings) -> &'static VisionPack {
    default_for_with(&settings.vlm_pack, crate::models::pack_installed)
}

/// [`default_for`] with the install predicate passed in.
pub fn default_for_with(
    word: &str,
    installed: impl Fn(&VisionPack) -> bool,
) -> &'static VisionPack {
    let word = word.trim();
    if !word.is_empty() && !word.eq_ignore_ascii_case(PACK_AUTO) {
        if let Some(pack) = pack_for_id(word) {
            return pack;
        }
    }
    let vehicles = pack_for_id("vehicles").expect("the vehicles pack is in the table");
    if installed(vehicles) {
        vehicles
    } else {
        pack_for_id("stock").expect("the stock pack is in the table")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn stub(ids: &'static [&'static str]) -> impl Fn(&VisionPack) -> bool {
        let set: HashSet<&'static str> = ids.iter().copied().collect();
        move |pack: &VisionPack| set.contains(pack.id)
    }

    fn settings_with_pack(word: &str) -> Settings {
        Settings {
            vlm_pack: word.into(),
            ..Settings::default()
        }
    }

    #[test]
    fn every_shoot_preset_maps_to_a_pack_and_auto_and_mix_are_general() {
        assert_eq!(pack_for_preset(ShootPreset::Auto), &GENERAL);
        assert_eq!(pack_for_preset(ShootPreset::Mix), &GENERAL);
        for preset in ShootPreset::ALL {
            let pack = pack_for_preset(preset);
            assert!(
                PACKS.iter().any(|known| known.id == pack.id),
                "{} maps to an unknown pack {}",
                preset.name(),
                pack.id
            );
            assert!(
                pack_for_id(pack.id).is_some(),
                "{} maps to a pack not in the table",
                preset.name()
            );
        }
        // The 40 presets split as the design says, and no preset is shared.
        let mut seen = HashSet::new();
        let mut counts = std::collections::HashMap::new();
        for preset in ShootPreset::ALL {
            assert!(seen.insert(preset), "{} is listed twice", preset.name());
            *counts.entry(pack_for_preset(preset).id).or_insert(0) += 1;
        }
        assert_eq!(counts["vehicles"], 13);
        assert_eq!(counts["people"], 9);
        assert_eq!(counts["sport"], 6);
        assert_eq!(counts["wildlife"], 2);
        assert_eq!(counts["architecture"], 2);
        assert_eq!(counts["general"], 8);
        assert_eq!(counts.get("stock").copied().unwrap_or(0), 0);
        // The three vehicle-adjacent presets deliberately do not borrow the
        // vehicles reader: it was not trained on them.
        for preset in [
            ShootPreset::Rail,
            ShootPreset::Maritime,
            ShootPreset::Aviation,
        ] {
            assert_eq!(pack_for_preset(preset).id, "general");
        }
    }

    #[test]
    fn the_table_has_seven_entries_and_only_vehicles_and_stock_are_published() {
        assert_eq!(PACKS.len(), 7);
        for pack in PACKS.iter() {
            let found = pack_for_id(pack.id).expect("every pack is findable by id");
            assert_eq!(found.id, pack.id);
        }
        let published: Vec<_> = PACKS
            .iter()
            .filter(|pack| pack.published)
            .map(|pack| pack.id)
            .collect();
        assert_eq!(published, ["vehicles", "stock"]);
        const { assert!(VEHICLES.published && STOCK.published) };
        const { assert!(!PEOPLE.published && !GENERAL.published) };
        assert_eq!(pack_for_id("nope"), None);
    }

    #[test]
    fn the_choice_follows_the_five_step_chain_for_every_reason() {
        let preset = ShootPreset::Motorsport;
        let wanted = pack_for_preset(preset);

        let step1 = choose_with(&Settings::default(), preset, stub(&["vehicles", "stock"]));
        assert_eq!(step1.reason, ChoiceReason::Wanted);
        assert_eq!(step1.pack.id, "vehicles");
        assert_eq!(step1.wanted.id, "vehicles");
        assert!(!step1.overridden);
        assert!(step1.reads_locally());

        let step2 = choose_with(&Settings::default(), preset, stub(&["general", "stock"]));
        assert_eq!(step2.reason, ChoiceReason::GeneralReader);
        assert_eq!(step2.pack.id, "general");
        assert!(step2.reads_locally());

        let step3 = choose_with(&Settings::default(), preset, stub(&["stock"]));
        assert_eq!(step3.reason, ChoiceReason::Stock);
        assert_eq!(step3.pack.id, "stock");
        assert!(step3.reads_locally());

        let online = Settings {
            vlm_services: vec![crate::settings::VlmService {
                id: "cloud".into(),
                provider: "openrouter".into(),
                model: "qwen/qwen3-vl".into(),
                enabled: true,
                ..crate::settings::VlmService::default()
            }],
            ..Settings::default()
        };
        let step4 = choose_with(&online, preset, stub(&[]));
        assert_eq!(step4.reason, ChoiceReason::Online);
        assert!(!step4.reads_locally());

        let step5 = choose_with(&Settings::default(), preset, stub(&[]));
        assert_eq!(step5.reason, ChoiceReason::Off);
        assert!(!step5.reads_locally());
        assert_eq!(step5.wanted.id, wanted.id);
    }

    #[test]
    fn auto_keeps_todays_reader_when_the_general_reader_does_not_exist() {
        // A user with only the vehicles pair installed and an Auto album keeps
        // reading with it (today's behaviour), at the vehicles reservation.
        let auto = choose_with(&Settings::default(), ShootPreset::Auto, stub(&["vehicles"]));
        assert_eq!(auto.reason, ChoiceReason::Wanted);
        assert_eq!(auto.pack.id, "vehicles");
        assert_eq!(auto.wanted.id, "general");
        // When the general reader exists it wins, and stock is the floor.
        let general = choose_with(&Settings::default(), ShootPreset::Auto, stub(&["general"]));
        assert_eq!(general.pack.id, "general");
        let stock = choose_with(&Settings::default(), ShootPreset::Auto, stub(&["stock"]));
        assert_eq!(stock.reason, ChoiceReason::Stock);
        assert_eq!(stock.pack.id, "stock");
    }

    #[test]
    fn a_disabled_shoot_type_reads_as_its_vehicle_fallback_unless_overridden() {
        // Rail is disabled by default: its reader choice is the vehicle
        // fallback's, not the unpublished general reader.
        let rail = choose_with(
            &Settings::default(),
            ShootPreset::Rail,
            stub(&["vehicles", "stock"]),
        );
        assert_eq!(rail.wanted.id, "vehicles");
        assert_eq!(rail.reason, ChoiceReason::Wanted);

        // An override re-enables it, and its own reader is wanted again.
        let mut settings = Settings::default();
        settings.preset_overrides.insert("rail".into(), true);
        let rail = choose_with(&settings, ShootPreset::Rail, stub(&["general", "stock"]));
        assert_eq!(rail.wanted.id, "general");
        assert_eq!(rail.pack.id, "general");
    }

    #[test]
    fn a_manual_choice_wins_and_a_missing_one_falls_back_but_stays_named() {
        let preset = ShootPreset::Motorsport;
        let installed = stub(&["people", "stock"]);
        let chosen = choose_with(&settings_with_pack("people"), preset, &installed);
        assert_eq!(chosen.reason, ChoiceReason::Override);
        assert_eq!(chosen.pack.id, "people");
        assert!(chosen.overridden);
        assert_eq!(chosen.wanted.id, "vehicles");

        // The chosen pack is missing: fall to the stock pair, but the reason
        // still names the missing choice.
        let missing = choose_with(&settings_with_pack("people"), preset, stub(&["stock"]));
        assert_eq!(missing.reason, ChoiceReason::OverrideMissing);
        assert_eq!(missing.pack.id, "stock");
        assert!(missing.overridden);

        // The general reader is preferred over the stock pair when it exists.
        let general = choose_with(
            &settings_with_pack("people"),
            preset,
            stub(&["general", "stock"]),
        );
        assert_eq!(general.reason, ChoiceReason::OverrideMissing);
        assert_eq!(general.pack.id, "general");

        // `auto` and an unknown word are the shoot type, not an override.
        for word in ["auto", "AUTO", "", "not-a-pack"] {
            let choice = choose_with(&settings_with_pack(word), preset, stub(&["vehicles"]));
            assert_eq!(choice.reason, ChoiceReason::Wanted, "{word}");
            assert_eq!(choice.pack.id, "vehicles", "{word}");
            assert!(!choice.overridden, "{word}");
        }
    }

    #[test]
    fn removing_the_active_pack_switches_the_choice_to_the_fallback() {
        let preset = ShootPreset::Motorsport;
        let before = choose_with(&Settings::default(), preset, stub(&["vehicles", "stock"]));
        assert_eq!(before.pack.id, "vehicles");
        let after = choose_with(&Settings::default(), preset, stub(&["stock"]));
        assert_eq!(after.reason, ChoiceReason::Stock);
        assert_eq!(after.pack.id, "stock");
        assert_ne!(before.pack.id, after.pack.id);
    }

    #[test]
    fn the_prompt_pack_follows_the_shoot_type_and_the_fallbacks() {
        assert_eq!(
            reading_pack_with("auto", ShootPreset::Motorsport, stub(&["vehicles"])).id,
            "vehicles"
        );
        assert_eq!(
            reading_pack_with("auto", ShootPreset::Portrait, stub(&["vehicles", "stock"])).id,
            "stock",
            "a portraits album never borrows the cars reader"
        );
        assert_eq!(
            reading_pack_with(
                "auto",
                ShootPreset::Portrait,
                stub(&["vehicles", "general", "stock"])
            )
            .id,
            "general"
        );
        assert_eq!(
            reading_pack_with("auto", ShootPreset::Auto, stub(&["vehicles"])).id,
            "vehicles",
            "an Auto album keeps today's default when general does not exist"
        );
        // The manual choice wins when it is installed; a missing one falls back.
        assert_eq!(
            reading_pack_with("vehicles", ShootPreset::Portrait, stub(&["vehicles"])).id,
            "vehicles"
        );
        assert_eq!(
            reading_pack_with("people", ShootPreset::Portrait, stub(&["stock"])).id,
            "stock"
        );
    }

    #[test]
    fn default_for_is_the_override_then_vehicles_then_stock() {
        assert_eq!(default_for_with("auto", stub(&["vehicles"])).id, "vehicles");
        assert_eq!(default_for_with("auto", stub(&[])).id, "stock");
        assert_eq!(default_for_with("people", stub(&[])).id, "people");
    }

    #[test]
    fn a_loopback_ollama_is_not_an_online_helper() {
        let local = Settings {
            vlm_provider: "ollama".into(),
            vlm_host: "http://127.0.0.1:11434".into(),
            ..Settings::default()
        };
        assert!(!online_helper(&local));
        let cloud = Settings {
            vlm_provider: "openrouter".into(),
            ..Settings::default()
        };
        assert!(online_helper(&cloud));
        let off = Settings {
            use_vlm: false,
            vlm_provider: "openrouter".into(),
            ..Settings::default()
        };
        assert!(!online_helper(&off), "vision off never goes online");
        assert!(loopback("http://localhost:11434/v1"));
        assert!(loopback("https://[::1]:11434"));
        assert!(loopback("::1"));
        assert!(!loopback("https://localhost.evil.com"));
        assert!(!loopback("https://evil.com/localhost"));
        assert!(!loopback("https://localhost@evil.com:11434"));
    }
}
