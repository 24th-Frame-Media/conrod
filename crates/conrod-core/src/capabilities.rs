//! What this build can actually do, one entry per capability.
//!
//! Conrod is a vehicle-first program: a shoot type is offered only when a
//! trained reader exists for what it photographs. The table is data, not a
//! deletion: a disabled preset keeps its policy, vocabulary and prompts, so a
//! registry entry (or a photographer's override in Settings) can turn it back
//! on the day a reader exists.
//!
//! Today every whole-preset entry is gated; the per-read entries are reserved
//! for the coming reader split (numbers, plates, colour, sponsors) and all stay
//! on, exactly as before.

use crate::profile::ShootPreset;
use crate::settings::Settings;

/// Why a preset is disabled: nothing in this build was trained to read it.
const NO_READER: &str = "no trained reader";
/// Why an enabled preset is enabled.
const VEHICLE_READER: &str = "trained vehicle reader";
/// `Mix` and `Auto` are album states, not concrete shoot types.
const ALBUM_STATE: &str = "album state; resolves only enabled shoot types";
/// Per-read entries are on until the reader split gives them their own gate.
const READER_ON: &str = "reader stays on; only whole shoot types are gated today";

/// A read inside a shoot that the registry will grow to gate on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Read {
    Numbers,
    Plates,
    Colour,
    Sponsors,
}

impl Read {
    pub const ALL: [Read; 4] = [Read::Numbers, Read::Plates, Read::Colour, Read::Sponsors];
}

/// One row of the capability registry: a whole shoot type or one of its reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Capability {
    /// The shoot type this entry governs, if it is a preset entry.
    pub preset: Option<ShootPreset>,
    /// The read this entry governs, if it is a per-read entry.
    pub read: Option<Read>,
    /// Whether it is offered when no override says otherwise.
    pub enabled_default: bool,
    /// Why, in one short line.
    pub reason: &'static str,
}

const fn shoot(preset: ShootPreset, enabled_default: bool, reason: &'static str) -> Capability {
    Capability {
        preset: Some(preset),
        read: None,
        enabled_default,
        reason,
    }
}

const fn reader(read: Read) -> Capability {
    Capability {
        preset: None,
        read: Some(read),
        enabled_default: true,
        reason: READER_ON,
    }
}

/// Every capability this build knows: all forty concrete shoot types, the
/// `Auto` album state, and the four reads. Order follows [`ShootPreset::ALL`]
/// with `Auto` last before the reads.
pub const CAPABILITIES: [Capability; 45] = [
    shoot(ShootPreset::Portrait, false, NO_READER),
    shoot(ShootPreset::PortraitGroup, false, NO_READER),
    shoot(ShootPreset::PortraitCouple, false, NO_READER),
    shoot(ShootPreset::PortraitPets, false, NO_READER),
    shoot(ShootPreset::Motorsport, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportBurnouts, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportTrack, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportRally, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportMeet, true, VEHICLE_READER),
    shoot(ShootPreset::Event, false, NO_READER),
    shoot(ShootPreset::EventShows, false, NO_READER),
    shoot(ShootPreset::EventParties, false, NO_READER),
    shoot(ShootPreset::Mix, true, ALBUM_STATE),
    shoot(ShootPreset::SportField, false, NO_READER),
    shoot(ShootPreset::SportCourt, false, NO_READER),
    shoot(ShootPreset::SportRodeo, false, NO_READER),
    shoot(ShootPreset::SportEquestrian, false, NO_READER),
    shoot(ShootPreset::SportCycling, false, NO_READER),
    shoot(ShootPreset::SportAction, false, NO_READER),
    shoot(ShootPreset::PropertyListing, false, NO_READER),
    shoot(ShootPreset::PropertyReport, false, NO_READER),
    shoot(ShootPreset::AutoDealer, true, VEHICLE_READER),
    shoot(ShootPreset::Wedding, false, NO_READER),
    shoot(ShootPreset::Concert, false, NO_READER),
    shoot(ShootPreset::WildlifeBirds, false, NO_READER),
    shoot(ShootPreset::Landscape, false, NO_READER),
    shoot(ShootPreset::Astro, false, NO_READER),
    shoot(ShootPreset::Aviation, false, NO_READER),
    shoot(ShootPreset::MotorsportDrift, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportDrag, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportBikeRoad, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportBikeDirt, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportBikeStunt, true, VEHICLE_READER),
    shoot(ShootPreset::MotorsportBikeMeet, true, VEHICLE_READER),
    shoot(ShootPreset::HeavyVehicle, true, VEHICLE_READER),
    shoot(ShootPreset::Rail, false, NO_READER),
    shoot(ShootPreset::Maritime, false, NO_READER),
    shoot(ShootPreset::Street, false, NO_READER),
    shoot(ShootPreset::NatureMacro, false, NO_READER),
    shoot(ShootPreset::WildlifeMammals, false, NO_READER),
    shoot(ShootPreset::Auto, true, ALBUM_STATE),
    reader(Read::Numbers),
    reader(Read::Plates),
    reader(Read::Colour),
    reader(Read::Sponsors),
];

/// The registry row for a shoot type, if the table has one.
pub fn entry(preset: ShootPreset) -> Option<&'static Capability> {
    CAPABILITIES
        .iter()
        .find(|capability| capability.preset == Some(preset))
}

/// The registry row for one read, if the table has one.
pub fn read_entry(read: Read) -> Option<&'static Capability> {
    CAPABILITIES
        .iter()
        .find(|capability| capability.read == Some(read))
}

/// Whether this build offers `preset`: the photographer's override when
/// Settings carries one, else the registry's default.
///
/// `Mix` and `Auto` are album states, not concrete types: they stay available
/// and only resolve or suggest enabled types (see [`enabled_presets`]).
pub fn preset_enabled(preset: ShootPreset, settings: &Settings) -> bool {
    if let Some(on) = settings.preset_overrides.get(preset.name()) {
        return *on;
    }
    entry(preset).is_none_or(|capability| capability.enabled_default)
}

/// The concrete shoot types a new album may be created with, in
/// [`ShootPreset::ALL`] order. `Mix` and `Auto` are album states and are
/// deliberately absent: they are always available, but never a type of their
/// own.
pub fn enabled_presets(settings: &Settings) -> Vec<ShootPreset> {
    ShootPreset::ALL
        .into_iter()
        .filter(|preset| *preset != ShootPreset::Mix && preset_enabled(*preset, settings))
        .collect()
}

/// The preset a disabled choice falls back to for a new album or a reader
/// choice: Motorsport when it is enabled, else the first enabled type, else
/// Motorsport (a build with every override off still has to run).
pub fn fallback_preset(settings: &Settings) -> ShootPreset {
    if preset_enabled(ShootPreset::Motorsport, settings) {
        ShootPreset::Motorsport
    } else {
        enabled_presets(settings)
            .first()
            .copied()
            .unwrap_or(ShootPreset::Motorsport)
    }
}

/// `preset` when it is enabled, else [`fallback_preset`]. Callers that log the
/// change compare the result with the input.
pub fn resolve_preset(preset: ShootPreset, settings: &Settings) -> ShootPreset {
    if preset_enabled(preset, settings) {
        preset
    } else {
        fallback_preset(settings)
    }
}

/// Whether a read is on. Every read is on today; the registry entry exists so
/// the reader split can gate one without changing this signature.
pub fn read_enabled(read: Read, settings: &Settings) -> bool {
    let _ = settings;
    read_entry(read).is_none_or(|capability| capability.enabled_default)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{BTreeMap, HashSet};

    fn with_overrides(pairs: &[(&str, bool)]) -> Settings {
        Settings {
            preset_overrides: pairs
                .iter()
                .map(|(name, on)| ((*name).to_string(), *on))
                .collect::<BTreeMap<_, _>>(),
            ..Settings::default()
        }
    }

    #[test]
    fn the_default_enabled_set_is_the_thirteen_vehicle_presets() {
        let enabled: HashSet<ShootPreset> =
            enabled_presets(&Settings::default()).into_iter().collect();
        let expected: HashSet<ShootPreset> = [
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
        ]
        .into_iter()
        .collect();
        assert_eq!(enabled, expected);
        assert_eq!(enabled.len(), 13);
        // Every other concrete type is off by default.
        for preset in ShootPreset::ALL {
            if preset == ShootPreset::Mix || expected.contains(&preset) {
                continue;
            }
            assert!(!preset_enabled(preset, &Settings::default()), "{preset:?}");
        }
    }

    #[test]
    fn every_shoot_type_and_read_has_exactly_one_registry_row() {
        let mut seen = HashSet::new();
        for preset in ShootPreset::ALL.into_iter().chain([ShootPreset::Auto]) {
            assert!(seen.insert(preset), "{preset:?} is listed twice");
            let row = entry(preset).unwrap_or_else(|| panic!("{preset:?} has no row"));
            assert_eq!(row.preset, Some(preset));
            assert!(row.read.is_none());
            assert!(!row.reason.is_empty(), "{preset:?}");
        }
        for read in Read::ALL {
            let row = read_entry(read).unwrap_or_else(|| panic!("{read:?} has no row"));
            assert_eq!(row.read, Some(read));
            assert!(row.preset.is_none());
            assert!(read_enabled(read, &Settings::default()), "{read:?}");
        }
    }

    #[test]
    fn an_override_turns_a_disabled_type_on_and_an_enabled_one_off() {
        let default = Settings::default();
        assert!(!preset_enabled(ShootPreset::Wedding, &default));
        let weddings = with_overrides(&[("wedding", true)]);
        assert!(preset_enabled(ShootPreset::Wedding, &weddings));
        assert!(enabled_presets(&weddings).contains(&ShootPreset::Wedding));

        let no_cars = with_overrides(&[("motorsport", false)]);
        assert!(!preset_enabled(ShootPreset::Motorsport, &no_cars));
        assert_eq!(
            fallback_preset(&no_cars),
            ShootPreset::MotorsportBurnouts,
            "the first enabled type in ALL order when Motorsport itself is off"
        );
    }

    #[test]
    fn a_disabled_choice_falls_back_for_a_new_album_but_a_stored_album_keeps_its_type() {
        let settings = Settings::default();
        assert_eq!(
            resolve_preset(ShootPreset::Wedding, &settings),
            ShootPreset::Motorsport
        );
        assert_eq!(
            resolve_preset(ShootPreset::MotorsportTrack, &settings),
            ShootPreset::MotorsportTrack
        );
        // An album already stored as a disabled type still resolves its own
        // lanes: opening and rescanning it never rewrites its type.
        let old = Settings {
            scan_profile: "wedding".into(),
            ..Settings::default()
        };
        assert_eq!(old.lanes().preset, ShootPreset::Wedding);
        assert!(!preset_enabled(ShootPreset::Wedding, &old));
    }

    #[test]
    fn mix_and_auto_stay_available_without_being_concrete_types() {
        let settings = Settings::default();
        assert!(preset_enabled(ShootPreset::Mix, &settings));
        assert!(preset_enabled(ShootPreset::Auto, &settings));
        assert!(!enabled_presets(&settings).contains(&ShootPreset::Mix));
    }
}
