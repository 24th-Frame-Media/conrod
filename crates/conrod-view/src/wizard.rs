//! Pure logic behind the first-run setup wizard: which shoot types to offer,
//! how the answers turn into the photographer's profile (`user_profile` in the
//! global settings), when the wizard opens by itself, and the summary it ends on.
//!
//! Port of `frontend/src/lib/wizard.mjs`. The engine owns the order the profile
//! is applied in (album override, then the profile's default for the shoot type,
//! then the type's own policy; see `Lanes::resolve_with`); this builds the
//! profile and previews its effect with the same rules.

use conrod_core::profile::ShootPreset;
use serde_json::{Map, Value};

use crate::i18n::{t, tx, AUTO, LOCALES};
use crate::preset_policy::{apply_overrides, default_summary, READ_KEYS};

/// The five short screen names (the dots and their spoken labels).
pub const WIZARD_STEPS: [&str; 5] = [
    "What you shoot",
    "People and reading",
    "How picky",
    "This computer",
    "All set",
];

/// The heading each screen shows; translated when it is drawn, so a language
/// change in step 1 is in the new language by the next render.
pub const WIZARD_SCREENS: [&str; 5] = [
    "What do you shoot?",
    "People, and what to read",
    "How picky should Conrod be?",
    "This computer",
    "All set",
];

pub fn wizard_step_name(index: usize) -> String {
    t(WIZARD_STEPS.get(index).copied().unwrap_or(""), None, None)
}

pub fn wizard_screen_title(index: usize) -> String {
    t(WIZARD_SCREENS.get(index).copied().unwrap_or(""), None, None)
}

/// One language the wizard offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LanguageOption {
    pub code: &'static str,
    pub name: String,
}

/// The wizard's language row: Automatic first, then every locale in its own
/// name, exactly as Settings lists them.
pub fn wizard_language_options() -> Vec<LanguageOption> {
    let mut options = vec![LanguageOption {
        code: AUTO,
        name: t("Automatic", None, None),
    }];
    options.extend(LOCALES.iter().map(|locale| LanguageOption {
        code: locale.code,
        name: locale.name.to_string(),
    }));
    options
}

/// One shoot type the wizard offers.
pub struct Choice {
    pub id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
}

/// One group of shoot types, exactly as the Import sheet groups them.
pub struct Group {
    pub id: &'static str,
    pub title: &'static str,
    pub category: &'static str,
    pub hint: &'static str,
    /// The label of the group's own general preset, when it differs from `title`.
    pub general_title: Option<&'static str>,
    pub choices: &'static [Choice],
}

static MOTORSPORT_CHOICES: [Choice; 9] = [
    Choice {
        id: "motorsport",
        title: "Motorsport",
        hint: "Numbers, pans and moments",
    },
    Choice {
        id: "motorsport-track",
        title: "Track days",
        hint: "Road cars on a circuit",
    },
    Choice {
        id: "motorsport-rally",
        title: "Rallies",
        hint: "Stages, service parks, spectators",
    },
    Choice {
        id: "motorsport-bike-road",
        title: "Bike racing",
        hint: "Road and circuit racing, numbers on the fairing",
    },
    Choice {
        id: "motorsport-bike-dirt",
        title: "Motocross",
        hint: "Dirt tracks, jumps, mud and dust",
    },
    Choice {
        id: "motorsport-drift",
        title: "Drifting",
        hint: "Sideways cars, tyre smoke, tandem runs",
    },
    Choice {
        id: "motorsport-drag",
        title: "Drag racing",
        hint: "Launches, burnouts and the finish line",
    },
    Choice {
        id: "motorsport-burnouts",
        title: "Burnouts",
        hint: "Smoke, crowds, comps",
    },
    Choice {
        id: "motorsport-bike-stunt",
        title: "Bike stunts",
        hint: "Wheelies, stoppies and tricks",
    },
];

static VEHICLE_CHOICES: [Choice; 7] = [
    Choice {
        id: "heavy-vehicle",
        title: "Heavy vehicles",
        hint: "Trucks, buses and heavy gear",
    },
    Choice {
        id: "motorsport-meet",
        title: "Meet (Cars)",
        hint: "Parked cars or bikes, owners and badges",
    },
    Choice {
        id: "motorsport-bike-meet",
        title: "Meet (Bikes)",
        hint: "Parked bikes, owners and badges",
    },
    Choice {
        id: "auto-dealer",
        title: "Dealership stock",
        hint: "One car at a time, clean and sharp",
    },
    Choice {
        id: "rail",
        title: "Trains",
        hint: "Locomotives, rolling stock and stations",
    },
    Choice {
        id: "maritime",
        title: "Boats",
        hint: "Boats, harbours and crews",
    },
    Choice {
        id: "aviation",
        title: "Aviation",
        hint: "Air shows and spotting",
    },
];

static PORTRAIT_CHOICES: [Choice; 4] = [
    Choice {
        id: "portrait",
        title: "Portraits",
        hint: "People and pets, faces on",
    },
    Choice {
        id: "portrait-group",
        title: "Group photos",
        hint: "Everyone looking at once",
    },
    Choice {
        id: "portrait-couple",
        title: "Couple photos",
        hint: "Two people, one moment",
    },
    Choice {
        id: "portrait-pets",
        title: "Pets",
        hint: "Eyes, play and expression",
    },
];

static EVENT_CHOICES: [Choice; 11] = [
    Choice {
        id: "event",
        title: "Events & sport",
        hint: "Crowds, action, stage and arenas",
    },
    Choice {
        id: "event-shows",
        title: "Live shows (performers)",
        hint: "Performers, animals and prizes, not car shows",
    },
    Choice {
        id: "event-parties",
        title: "Parties",
        hint: "Candids and celebrations",
    },
    Choice {
        id: "wedding",
        title: "Weddings",
        hint: "Couple, guests, expressions",
    },
    Choice {
        id: "concert",
        title: "Concerts",
        hint: "Stage light, dark frames are fine",
    },
    Choice {
        id: "sport-field",
        title: "Field sports",
        hint: "Football, rugby, cricket",
    },
    Choice {
        id: "sport-court",
        title: "Court sports",
        hint: "Basketball, netball, volleyball",
    },
    Choice {
        id: "sport-cycling",
        title: "Cycling",
        hint: "Riders, bikes and the race",
    },
    Choice {
        id: "sport-action",
        title: "Action sports",
        hint: "Riders, boards and tricks",
    },
    Choice {
        id: "sport-rodeo",
        title: "Rodeo",
        hint: "Rider and animal",
    },
    Choice {
        id: "sport-equestrian",
        title: "Equestrian",
        hint: "Horse and rider",
    },
];

static MIXED_CHOICES: [Choice; 9] = [
    Choice {
        id: "mix",
        title: "Mixed",
        hint: "Street, landscape, wildlife, property",
    },
    Choice {
        id: "street",
        title: "Street",
        hint: "City life and candid moments",
    },
    Choice {
        id: "landscape",
        title: "Landscape",
        hint: "Horizon, foreground, sky",
    },
    Choice {
        id: "nature-macro",
        title: "Macro",
        hint: "Close-ups of insects and small details",
    },
    Choice {
        id: "wildlife-birds",
        title: "Birds",
        hint: "Animals and birds in flight",
    },
    Choice {
        id: "wildlife-mammals",
        title: "Mammals",
        hint: "Eyes, movement and behaviour",
    },
    Choice {
        id: "astro",
        title: "Astro",
        hint: "Stars, meteors, aurora",
    },
    Choice {
        id: "property-listing",
        title: "Property listing",
        hint: "Rooms and exteriors",
    },
    Choice {
        id: "property-report",
        title: "Condition report",
        hint: "Every detail, nothing culled for taste",
    },
];

/// What the wizard offers, grouped exactly as the Import sheet groups it. The
/// group's own id is its general preset and comes first in `choices`.
///
/// Auto is deliberately left out: it is an album state, and the engine's
/// profile accepts only real presets.
pub static WIZARD_GROUPS: [Group; 5] = [
    Group {
        id: "motorsport",
        title: "Motorsport",
        category: "Racing",
        hint: "Numbers, pans and moments",
        general_title: None,
        choices: &MOTORSPORT_CHOICES,
    },
    Group {
        id: "heavy-vehicle",
        title: "Vehicles",
        category: "Vehicles",
        hint: "Trucks, buses and heavy gear",
        general_title: Some("Heavy vehicles"),
        choices: &VEHICLE_CHOICES,
    },
    Group {
        id: "portrait",
        title: "Portraits",
        category: "People",
        hint: "People and pets, faces on",
        general_title: None,
        choices: &PORTRAIT_CHOICES,
    },
    Group {
        id: "event",
        title: "Events & sport",
        category: "Sport",
        hint: "Crowds, action, stage and arenas",
        general_title: None,
        choices: &EVENT_CHOICES,
    },
    Group {
        id: "mix",
        title: "Mixed",
        category: "Everything else",
        hint: "Street, landscape, wildlife, property",
        general_title: None,
        choices: &MIXED_CHOICES,
    },
];

/// Every shoot type the wizard offers, in group order.
pub fn wizard_presets() -> Vec<&'static str> {
    WIZARD_GROUPS
        .iter()
        .flat_map(|group| group.choices.iter().map(|choice| choice.id))
        .collect()
}

/// One entry of a shoot-type picker: the id the engine stores, the words the
/// list shows, the hint under the control, and whether the backend still
/// offers it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShootTypeOption {
    pub id: String,
    pub label: String,
    pub hint: String,
    pub enabled: bool,
}

/// A group's own general preset as the picker names it.
fn general_label(group: &Group) -> String {
    match group.general_title {
        Some(title) => t(title, None, None),
        None => t(
            "{group} · general",
            Some(&[("group", t(group.title, None, None))]),
            None,
        ),
    }
}

/// A type inside a group as the picker names it.
fn child_label(group: &Group, choice: &Choice) -> String {
    t(
        "{group} · {type}",
        Some(&[
            ("group", t(group.title, None, None)),
            ("type", t(choice.title, None, None)),
        ]),
        None,
    )
}

fn group_of(preset: &str) -> Option<(&'static Group, Option<&'static Choice>)> {
    for group in WIZARD_GROUPS.iter() {
        if group.id == preset {
            return Some((group, None));
        }
        if let Some(choice) = group.choices.iter().find(|choice| choice.id == preset) {
            return Some((group, Some(choice)));
        }
    }
    None
}

/// The engine's settings as the typed struct the capability registry reads.
/// Every screen holds its settings as JSON, so this is the only bridge the
/// pickers need; anything serde cannot read falls back to the defaults, where
/// each registry entry answers for itself.
fn engine_settings(settings: Option<&Value>) -> conrod_core::settings::Settings {
    settings
        .and_then(|value| serde_json::from_value(value.clone()).ok())
        .unwrap_or_default()
}

/// Whether the engine still offers a preset: the photographer's override wins
/// (`Settings.preset_overrides`), else the capability registry's default
/// (`conrod_core::capabilities`). An id the registry does not know stays
/// offered, because nothing in the table has turned it off.
pub fn preset_enabled(settings: Option<&Value>, preset: &str) -> bool {
    match ShootPreset::from_name(preset) {
        Some(preset) => {
            conrod_core::capabilities::preset_enabled(preset, &engine_settings(settings))
        }
        None => true,
    }
}

/// The shoot types a picker offers: the ones the engine still offers, in the
/// groups the Import sheet uses (each group's general preset first, then its
/// types). `current` stays listed even when it was turned off since, flagged
/// `enabled: false`, so an album keeps showing the type it already has.
///
/// Flat, because Slint's menus draw no `optgroup` headings. `Auto` is absent:
/// it is an album state, and the engine's profile takes only real presets.
pub fn shoot_type_options(settings: Option<&Value>, current: Option<&str>) -> Vec<ShootTypeOption> {
    let current = current.unwrap_or_default();
    let mut options: Vec<ShootTypeOption> = Vec::new();
    let mut offer = |id: &'static str, label: String, hint: String| {
        let enabled = preset_enabled(settings, id);
        if enabled || id == current {
            options.push(ShootTypeOption {
                id: id.to_string(),
                label,
                hint,
                enabled,
            });
        }
    };
    for group in WIZARD_GROUPS.iter() {
        offer(group.id, general_label(group), t(group.hint, None, None));
        for choice in group.choices.iter().filter(|choice| choice.id != group.id) {
            offer(
                choice.id,
                child_label(group, choice),
                t(choice.hint, None, None),
            );
        }
    }
    // A stored type the groups do not name (an older album's id) still has to
    // show, so the picker never falls back to someone else's shoot type.
    if !current.is_empty() && !options.iter().any(|option| option.id == current) {
        options.push(ShootTypeOption {
            id: current.to_string(),
            label: current.to_string(),
            hint: String::new(),
            enabled: preset_enabled(settings, current),
        });
    }
    options
}

/// The words a chosen shoot type shows in a picker; an unknown id reads as
/// itself, as React's `profileLabel` did.
pub fn shoot_type_label(preset: &str) -> String {
    match group_of(preset) {
        Some((group, Some(choice))) => child_label(group, choice),
        Some((group, None)) => general_label(group),
        None => preset.to_string(),
    }
}

/// The hint under a picker: the chosen type's own, else its group's, so a
/// group's general preset never borrows a type's sentence.
pub fn shoot_type_hint(preset: &str) -> String {
    match group_of(preset) {
        Some((_, Some(choice))) => t(choice.hint, None, None),
        Some((group, None)) => t(group.hint, None, None),
        None => String::new(),
    }
}

fn choice_of(id: &str) -> Option<&'static Choice> {
    WIZARD_GROUPS
        .iter()
        .flat_map(|group| group.choices.iter())
        .find(|choice| choice.id == id)
}

/// The plain name of a shoot type the wizard offers (the id itself for any other).
pub fn choice_title(id: &str) -> &'static str {
    choice_of(id).map(|choice| choice.title).unwrap_or("")
}

/// Motorsport types where riders, crew and a crowd are around the vehicles and
/// faces stay off by default: the wizard asks who is in the pictures.
pub const PEOPLE_PRESETS: [&str; 9] = [
    "motorsport",
    "motorsport-track",
    "motorsport-rally",
    "motorsport-burnouts",
    "motorsport-drift",
    "motorsport-drag",
    "motorsport-bike-road",
    "motorsport-bike-dirt",
    "motorsport-bike-stunt",
];

/// One answer to "who is in your pictures".
pub struct PeopleAnswer {
    pub id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
}

pub static PEOPLE_ANSWERS: [PeopleAnswer; 3] = [
    PeopleAnswer {
        id: "none",
        title: "Just the cars",
        hint: "Skip people altogether. Fastest.",
    },
    PeopleAnswer {
        id: "around",
        title: "Pit lane, paddock and crowd",
        hint: "Finds people, but leaves faces alone. The usual choice.",
    },
    PeopleAnswer {
        id: "faces",
        title: "Drivers and crew too",
        hint: "Find faces and eyes, and suggest names.",
    },
];

/// How readers are named on the wizard screen.
pub fn read_label(key: &str) -> &'static str {
    match key {
        "numbers" => tx("Race and jersey numbers"),
        "plates" => tx("Number plates"),
        "make_model" => tx("Make and model"),
        "sponsors" => tx("Sponsors and livery"),
        "names" => tx("Names, from faces"),
        _ => "",
    }
}

/// The first run's stored answer, or an empty one. Anything else in
/// `settings.user_profile` is ignored.
pub fn profile_of(settings: Option<&Value>) -> Map<String, Value> {
    let Some(Value::Object(root)) = settings else {
        return Map::new();
    };
    match root.get("user_profile") {
        Some(Value::Object(profile)) => profile.clone(),
        _ => Map::new(),
    }
}

fn flags(value: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    if let Some(Value::Object(map)) = value {
        for (key, on) in map {
            if on.is_boolean() {
                out.insert(key.clone(), on.clone());
            }
        }
    }
    out
}

/// The profile's switches for one shoot type: what applies to every type, then
/// what it says for this one.
pub fn profile_defaults(profile: Option<&Value>, preset: &str) -> Map<String, Value> {
    let p = match profile {
        Some(Value::Object(profile)) => profile.clone(),
        _ => Map::new(),
    };
    let by = p
        .get("presets")
        .and_then(Value::as_object)
        .and_then(|presets| presets.get(preset));
    let mut out = flags(p.get("all"));
    for (key, value) in flags(by) {
        out.insert(key, value);
    }
    out
}

/// The wizard opens by itself only on a fresh install: no finished profile, no
/// albums, and What's New never seen.
pub fn should_auto_open_wizard(
    profile: Option<&Value>,
    albums: i64,
    whats_new_seen: Option<&str>,
) -> bool {
    let wrapped = serde_json::json!({ "user_profile": profile.cloned().unwrap_or(Value::Null) });
    if profile_of(Some(&wrapped)).get("done") == Some(&Value::Bool(true)) {
        return false;
    }
    albums == 0 && whats_new_seen.map(|seen| seen.is_empty()).unwrap_or(true)
}

fn summary_for(preset: &str, switches: &Map<String, Value>) -> crate::preset_policy::Summary {
    apply_overrides(
        &default_summary(Some(preset)),
        Some(&Value::Object(switches.clone())),
        Some(&serde_json::json!({})),
    )
}

/// One row of the reads map.
fn reads_row(preset: &str, switches: &Map<String, Value>, key: &str) -> Option<(bool, bool)> {
    summary_for(preset, switches)
        .reads
        .into_iter()
        .find(|row| row.key == key)
        .map(|row| (row.on, row.blocked))
}

/// Readers that are on across the chosen types, with the people answers
/// applied: what the screen prefills.
pub fn prefilled_reads(selected: &[&str], people: &Map<String, Value>) -> Map<String, Value> {
    let mut on: Map<String, Value> = Map::new();
    for key in READ_KEYS {
        on.insert(key.to_string(), Value::Bool(false));
    }
    for preset in selected {
        let switches = people_switches(preset, people.get(*preset));
        let summary = summary_for(preset, &switches);
        for row in summary.reads.iter() {
            if row.on {
                on.insert(row.key.clone(), Value::Bool(true));
            }
        }
    }
    on
}

/// Which of the chosen types a reader can do anything for: a plate needs a car,
/// a name needs a face.
pub fn reader_applies<'a>(
    selected: &'a [&'a str],
    key: &str,
    people: &Map<String, Value>,
) -> Vec<&'a str> {
    selected
        .iter()
        .copied()
        .filter(|preset| {
            let switches = people_switches(preset, people.get(*preset));
            matches!(reads_row(preset, &switches, key), Some((_, false)))
        })
        .collect()
}

fn people_switches(preset: &str, answer: Option<&Value>) -> Map<String, Value> {
    let mut out = Map::new();
    if !PEOPLE_PRESETS.contains(&preset) {
        return out;
    }
    match answer.and_then(Value::as_str) {
        Some("none") => {
            out.insert("people".into(), Value::Bool(false));
        }
        Some("faces") => {
            out.insert("faces".into(), Value::Bool(true));
        }
        _ => {}
    }
    out
}

/// The wizard's answers.
#[derive(Debug, Clone, Default)]
pub struct WizardAnswers<'a> {
    pub selected: Vec<&'a str>,
    pub people: Map<String, Value>,
    pub reads: Map<String, Value>,
    pub blur: Option<&'a str>,
    pub moments_rank: bool,
}

fn object_of(value: Option<&Value>) -> Map<String, Value> {
    match value {
        Some(Value::Object(map)) => map.clone(),
        _ => Map::new(),
    }
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .filter(|item| !item.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

/// The profile the wizard saves. `selected` is in the order chosen, the default
/// type first. `reads` holds only the readers the photographer changed; an
/// untouched one follows each type. A reader is changed only where it can work.
///
/// `existing` is the stored profile. The wizard owns only the answers it asked,
/// so a newer build's shoot types and unknown root keys survive a re-run.
pub fn build_profile(answers: &WizardAnswers<'_>, existing: Option<&Value>) -> Map<String, Value> {
    let wrapped = serde_json::json!({ "user_profile": existing.cloned().unwrap_or(Value::Null) });
    let prior = profile_of(Some(&wrapped));
    let presets_offered = wizard_presets();
    let mut shoots: Vec<String> = Vec::new();
    for id in &answers.selected {
        if presets_offered.contains(id) && !shoots.iter().any(|shoot| shoot == id) {
            shoots.push((*id).to_string());
        }
    }
    // Types this build does not offer are not ours to drop.
    let carried: Vec<String> = string_list(prior.get("shoots"))
        .into_iter()
        .filter(|id| {
            !presets_offered.contains(&id.as_str()) && !shoots.iter().any(|shoot| shoot == id)
        })
        .collect();
    let mut presets = object_of(prior.get("presets"));
    for preset in presets_offered.iter() {
        if !shoots.iter().any(|shoot| shoot == preset) {
            presets.remove(*preset);
        }
    }
    for preset in shoots.iter() {
        let mut set = people_switches(preset, answers.people.get(preset));
        let base = summary_for(preset, &set);
        for key in READ_KEYS {
            let Some(Value::Bool(wanted)) = answers.reads.get(key) else {
                continue;
            };
            if let Some(row) = base.reads.iter().find(|row| row.key == key) {
                if !row.blocked && row.on != *wanted {
                    set.insert(key.to_string(), Value::Bool(*wanted));
                }
            }
        }
        if set.is_empty() {
            presets.remove(preset);
        } else {
            presets.insert(preset.clone(), Value::Object(set));
        }
    }
    let mut profile = prior.clone();
    profile.insert("done".into(), Value::Bool(true));
    let mut every_shoot = shoots.clone();
    every_shoot.extend(carried);
    // The photographer's new first choice wins; with none, a default this build
    // cannot name rides along.
    let kept_default = prior
        .get("default_preset")
        .and_then(Value::as_str)
        .filter(|preset| !presets_offered.contains(preset))
        .map(str::to_string);
    let default_preset = shoots.first().cloned().or(kept_default);
    if every_shoot.is_empty() {
        profile.remove("shoots");
    } else {
        profile.insert(
            "shoots".into(),
            Value::Array(every_shoot.into_iter().map(Value::String).collect()),
        );
    }
    match default_preset {
        Some(preset) => {
            profile.insert("default_preset".into(), Value::String(preset));
        }
        None => {
            profile.remove("default_preset");
        }
    }
    match answers.blur {
        Some(blur) if ["critical", "strict", "moderate", "lenient"].contains(&blur) => {
            profile.insert("blur".into(), Value::String(blur.to_string()));
        }
        _ => {
            profile.remove("blur");
        }
    }
    let mut all = object_of(prior.get("all"));
    if answers.moments_rank {
        all.remove("moments_rank");
    } else {
        all.insert("moments_rank".into(), Value::Bool(false));
    }
    if all.is_empty() {
        profile.remove("all");
    } else {
        profile.insert("all".into(), Value::Object(all));
    }
    if presets.is_empty() {
        profile.remove("presets");
    } else {
        profile.insert("presets".into(), Value::Object(presets));
    }
    profile
}

/// The wizard's starting answers when it is opened again from Settings.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct WizardBack {
    pub selected: Vec<String>,
    pub default_id: Option<String>,
    pub people: Map<String, Value>,
    pub reads: Map<String, Value>,
    pub blur: Option<String>,
    pub moments_rank: bool,
}

/// What the saved profile says.
pub fn answers_from_profile(profile: Option<&Value>) -> WizardBack {
    let wrapped = serde_json::json!({ "user_profile": profile.cloned().unwrap_or(Value::Null) });
    let p = profile_of(Some(&wrapped));
    let presets_offered = wizard_presets();
    let selected: Vec<String> = string_list(p.get("shoots"))
        .into_iter()
        .filter(|id| presets_offered.contains(&id.as_str()))
        .collect();
    let mut people: Map<String, Value> = Map::new();
    for preset in selected.iter() {
        if !PEOPLE_PRESETS.contains(&preset.as_str()) {
            continue;
        }
        let set = profile_defaults(Some(&Value::Object(p.clone())), preset);
        let answer = if set.get("people") == Some(&Value::Bool(false)) {
            "none"
        } else if set.get("faces") == Some(&Value::Bool(true)) {
            "faces"
        } else {
            "around"
        };
        people.insert(preset.clone(), Value::String(answer.to_string()));
    }
    // A reader differs from the types' own defaults: it counts as changed.
    let mut reads: Map<String, Value> = Map::new();
    for key in READ_KEYS {
        let own = selected.iter().any(|preset| {
            let switches = people_switches(preset, people.get(preset));
            matches!(reads_row(preset, &switches, key), Some((true, _)))
        });
        let mine = selected.iter().any(|preset| {
            let mut switches = people_switches(preset, people.get(preset));
            for (switch_key, value) in profile_defaults(Some(&Value::Object(p.clone())), preset) {
                switches.insert(switch_key, value);
            }
            matches!(reads_row(preset, &switches, key), Some((true, _)))
        });
        if own != mine {
            reads.insert(key.to_string(), Value::Bool(mine));
        }
    }
    let default_id = p
        .get("default_preset")
        .and_then(Value::as_str)
        .filter(|preset| selected.iter().any(|id| id == preset))
        .map(str::to_string)
        .or_else(|| selected.first().cloned());
    let blur = p.get("blur").and_then(Value::as_str).map(str::to_string);
    let moments_rank = flags(p.get("all")).get("moments_rank") != Some(&Value::Bool(false));
    WizardBack {
        selected,
        default_id,
        people,
        reads,
        blur,
        moments_rank,
    }
}

/// The shoot types in the order saved: the default first, then the rest as chosen.
pub fn order_selected(selected: &[&str], default_id: Option<&str>) -> Vec<String> {
    let Some(default_id) = default_id.filter(|id| selected.contains(id)) else {
        return selected.iter().map(|id| id.to_string()).collect();
    };
    let mut out = vec![default_id.to_string()];
    out.extend(
        selected
            .iter()
            .filter(|id| **id != default_id)
            .map(|id| id.to_string()),
    );
    out
}

/// One plain line per shoot type for the last screen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SummaryLine {
    pub preset: String,
    pub title: &'static str,
    pub looks: Vec<String>,
    pub reads: Vec<String>,
    pub moments: &'static str,
    pub blur: String,
}

/// One plain line per shoot type for the last screen: what Conrod will look for
/// and read there.
pub fn summary_lines(profile: Option<&Value>) -> Vec<SummaryLine> {
    let wrapped = serde_json::json!({ "user_profile": profile.cloned().unwrap_or(Value::Null) });
    let p = profile_of(Some(&wrapped));
    let presets_offered = wizard_presets();
    // Only the types this wizard offered: carried newer-build types are not previewed.
    let shoots: Vec<String> = string_list(p.get("shoots"))
        .into_iter()
        .filter(|id| presets_offered.contains(&id.as_str()))
        .collect();
    shoots
        .into_iter()
        .map(|preset| {
            let switches = profile_defaults(Some(&Value::Object(p.clone())), &preset);
            let summary = summary_for(&preset, &switches);
            let names = |rows: &[crate::preset_policy::Row]| -> Vec<String> {
                rows.iter()
                    .filter(|row| row.on)
                    .map(|row| t(&row.label, None, None).to_lowercase())
                    .collect()
            };
            let moments = if !summary.moments.detect.on {
                ""
            } else if summary.moments.rank.on {
                tx("spots moments and lets them help choose keepers")
            } else {
                tx("spots moments, never lets them choose keepers")
            };
            SummaryLine {
                preset: preset.clone(),
                title: choice_title(&preset),
                looks: names(&summary.detects),
                reads: names(&summary.reads),
                moments,
                blur: p
                    .get("blur")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .unwrap_or_else(|| summary.blur.clone()),
            }
        })
        .collect()
}

/// "a, b and c"
pub fn list_words(items: &[String]) -> String {
    if items.len() <= 1 {
        return items.join("");
    }
    t(
        "{list} and {last}",
        Some(&[
            ("list", items[..items.len() - 1].join(", ")),
            ("last", items[items.len() - 1].clone()),
        ]),
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{
        __reset_for_tests, __set_catalog_for_tests, set_locale, Catalog, CatalogValue,
    };
    use crate::preset_policy::{is_on, Summary};
    use serde_json::json;

    fn map(value: Value) -> Map<String, Value> {
        match value {
            Value::Object(map) => map,
            _ => Map::new(),
        }
    }

    fn answers<'a>(selected: &[&'a str]) -> WizardAnswers<'a> {
        WizardAnswers {
            selected: selected.to_vec(),
            people: Map::new(),
            reads: Map::new(),
            blur: None,
            moments_rank: true,
        }
    }

    fn shots(preset: &str) -> Summary {
        default_summary(Some(preset))
    }

    #[test]
    fn every_shoot_type_the_wizard_offers_is_one_the_engine_knows_once() {
        let presets = wizard_presets();
        let unique: std::collections::BTreeSet<&str> = presets.iter().copied().collect();
        assert_eq!(unique.len(), presets.len());
        for id in presets.iter() {
            assert!(
                conrod_core::profile::ShootPreset::from_name(id).is_some(),
                "{id}"
            );
        }
        for id in PEOPLE_PRESETS {
            assert!(presets.contains(&id), "{id}");
        }
        // The wizard lists shoots exactly as Import does.
        assert_eq!(
            WIZARD_GROUPS.iter().map(|g| g.id).collect::<Vec<_>>(),
            ["motorsport", "heavy-vehicle", "portrait", "event", "mix"]
        );
        assert_eq!(
            WIZARD_GROUPS.iter().map(|g| g.title).collect::<Vec<_>>(),
            [
                "Motorsport",
                "Vehicles",
                "Portraits",
                "Events & sport",
                "Mixed"
            ]
        );
        // The visible heading is a real category, never the first chip repeated.
        assert_eq!(
            WIZARD_GROUPS.iter().map(|g| g.category).collect::<Vec<_>>(),
            ["Racing", "Vehicles", "People", "Sport", "Everything else"]
        );
        for group in WIZARD_GROUPS.iter() {
            assert!(
                !group.category.trim().is_empty(),
                "{} has a heading",
                group.id
            );
            assert!(
                !group
                    .choices
                    .iter()
                    .any(|choice| choice.title == group.category),
                "{}: heading is not a chip",
                group.id
            );
        }
        let categories: std::collections::BTreeSet<&str> =
            WIZARD_GROUPS.iter().map(|g| g.category).collect();
        assert_eq!(categories.len(), WIZARD_GROUPS.len(), "no heading twice");
        // Every group header is its general preset and comes first.
        for group in WIZARD_GROUPS.iter() {
            let first = &group.choices[0];
            assert_eq!(first.id, group.id, "{}", group.id);
            assert_eq!(
                first.title,
                group.general_title.unwrap_or(group.title),
                "{}",
                group.id
            );
            assert_eq!(first.hint, group.hint, "{}", group.id);
        }
        assert_eq!(presets.len(), 40);
        // Auto is an album state, not a profile shoot.
        assert!(
            !presets.contains(&"auto"),
            "the wizard deliberately does not offer Auto"
        );
    }

    #[test]
    fn the_shoot_type_picker_lists_only_the_presets_the_engine_offers() {
        // The registry's default is the vehicle presets plus the Mix album
        // state; the people, event and mixed types have no trained reader.
        let listed = shoot_type_options(None, None);
        assert_eq!(listed.len(), 14, "13 vehicle presets and Mix");
        assert!(listed.iter().all(|option| option.enabled));
        assert!(!listed.iter().any(|option| option.id == "wedding"));
        assert!(!listed.iter().any(|option| option.id == "landscape"));
        // Each group's general preset comes first, named as Import names it.
        assert_eq!(listed[0].id, "motorsport");
        assert_eq!(listed[0].label, "Motorsport · general");
        assert_eq!(listed[1].id, "motorsport-track");
        assert_eq!(listed[1].label, "Motorsport · Track days");
        // A group with its own general name says so ("Heavy vehicles").
        let vehicles = listed
            .iter()
            .find(|option| option.id == "heavy-vehicle")
            .expect("the Vehicles group");
        assert_eq!(vehicles.label, "Heavy vehicles");
        // The Mixed album state stays offered; its concrete types do not.
        assert!(listed.iter().any(|option| option.id == "mix"));
        assert!(!listed.iter().any(|option| option.id == "street"));
        // Nothing is duplicated, and every id is one the engine stores.
        let unique: std::collections::BTreeSet<&str> =
            listed.iter().map(|option| option.id.as_str()).collect();
        assert_eq!(unique.len(), listed.len());
        for option in listed.iter() {
            assert!(
                ShootPreset::from_name(&option.id).is_some(),
                "{}",
                option.id
            );
        }
    }

    #[test]
    fn a_photographer_s_override_turns_a_type_on_or_off() {
        // An override can turn a disabled type back on: it then takes its place
        // in its group, flagged enabled.
        let weddings = json!({ "preset_overrides": { "wedding": true } });
        let listed = shoot_type_options(Some(&weddings), None);
        let wedding = listed
            .iter()
            .find(|option| option.id == "wedding")
            .expect("Wedding is re-enabled");
        assert!(wedding.enabled);
        assert_eq!(wedding.label, "Events & sport · Weddings");
        assert_eq!(listed.len(), 15);

        // An override can turn an enabled type off: it leaves the list.
        let no_cars = json!({ "preset_overrides": { "motorsport": false } });
        let listed = shoot_type_options(Some(&no_cars), None);
        assert!(!listed.iter().any(|option| option.id == "motorsport"));
        assert!(listed.iter().any(|option| option.id == "motorsport-track"));
        assert_eq!(listed.len(), 13);
    }

    #[test]
    fn a_current_type_the_engine_turned_off_stays_listed_and_is_flagged() {
        let no_wedding = json!({ "preset_overrides": { "wedding": false } });
        // Without a current type, nothing disabled is listed.
        assert!(!shoot_type_options(Some(&no_wedding), None)
            .iter()
            .any(|option| option.id == "wedding"));
        // The album's own type stays, at its group position, flagged off.
        let listed = shoot_type_options(Some(&no_wedding), Some("wedding"));
        let wedding = listed
            .iter()
            .find(|option| option.id == "wedding")
            .expect("the album's type stays visible");
        assert!(!wedding.enabled);
        assert_eq!(wedding.label, "Events & sport · Weddings");
        assert!(listed.iter().filter(|option| option.enabled).count() == 14);
        // An id the groups do not name is appended rather than dropped.
        let unknown = shoot_type_options(None, Some("something-new"));
        let last = unknown.last().expect("the stored type");
        assert_eq!(last.id, "something-new");
        assert_eq!(last.label, "something-new");
    }

    #[test]
    fn a_chosen_shoot_type_shows_its_own_words_and_hint_and_a_general_one_its_groups() {
        assert_eq!(
            shoot_type_label("motorsport-track"),
            "Motorsport · Track days"
        );
        assert_eq!(
            shoot_type_hint("motorsport-track"),
            "Road cars on a circuit"
        );
        assert_eq!(shoot_type_label("heavy-vehicle"), "Heavy vehicles");
        assert_eq!(
            shoot_type_hint("heavy-vehicle"),
            "Trucks, buses and heavy gear"
        );
        assert_eq!(shoot_type_label("mix"), "Mixed · general");
        // An unknown id reads as itself, with no hint to borrow.
        assert_eq!(shoot_type_label("something-new"), "something-new");
        assert_eq!(shoot_type_hint("something-new"), "");
    }

    #[test]
    fn the_wizard_opens_by_itself_on_a_fresh_install_only() {
        assert!(should_auto_open_wizard(None, 0, None));
        assert!(should_auto_open_wizard(Some(&json!({})), 0, None));
        // Finished, or skipped on purpose: never again by itself.
        assert!(!should_auto_open_wizard(
            Some(&json!({ "done": true })),
            0,
            None
        ));
        // An existing library or a version already seen is an upgrade, not a first run.
        assert!(!should_auto_open_wizard(None, 3, None));
        assert!(!should_auto_open_wizard(None, 0, Some("0.9.0")));
    }

    /// Audit finding 1 regression: a finished profile must stay closed even
    /// with no albums and What's New never seen (missing or empty), and a
    /// profile that is not done must still open.
    #[test]
    fn a_finished_profile_is_not_reopened_by_missing_seen_or_no_albums() {
        assert!(!should_auto_open_wizard(
            Some(&json!({ "done": true })),
            0,
            None
        ));
        assert!(!should_auto_open_wizard(
            Some(&json!({ "done": true })),
            0,
            Some("")
        ));
        assert!(should_auto_open_wizard(
            Some(&json!({ "done": false })),
            0,
            None
        ));
        assert!(should_auto_open_wizard(Some(&json!({})), 0, None));
    }

    #[test]
    fn a_skipped_wizard_changes_nothing_but_remembers_it_was_skipped() {
        assert_eq!(
            build_profile(&answers(&[]), None),
            map(json!({ "done": true }))
        );
    }

    #[test]
    fn a_re_run_keeps_shoot_types_and_presets_this_build_does_not_offer() {
        let stored = json!({
            "done": true,
            "default_preset": "time-lapse",
            "shoots": ["time-lapse", "motorsport-track"],
            "blur": "strict",
            "all": { "moments_rank": false, "evening": true },
            "presets": { "time-lapse": { "faces": true, "plates": false }, "motorsport-track": { "plates": false } },
            "exposure": { "bias": 1 },
        });
        let merged = build_profile(&answers(&["wedding"]), Some(&stored));
        // The newer build's type rides along.
        assert_eq!(merged["shoots"], json!(["wedding", "time-lapse"]));
        // The photographer's new first choice is the default.
        assert_eq!(merged["default_preset"], json!("wedding"));
        // Unknown presets are untouched.
        assert_eq!(
            merged["presets"]["time-lapse"],
            json!({ "faces": true, "plates": false })
        );
        // A known type the photographer removed loses its entry.
        assert_eq!(merged["presets"].get("motorsport-track"), None);
        // Other all-type switches survive; moments is the wizard's.
        assert_eq!(merged["all"], json!({ "evening": true }));
        // Unknown root keys are not the wizard's to drop.
        assert_eq!(merged["exposure"], json!({ "bias": 1 }));
        // The wizard owns the blur answer.
        assert_eq!(merged.get("blur"), None);
        // The stored profile is only read, never edited in place.
        assert_eq!(
            stored["presets"]["motorsport-track"],
            json!({ "plates": false })
        );
        assert_eq!(stored["default_preset"], json!("time-lapse"));
    }

    #[test]
    fn re_running_without_choosing_types_keeps_unknown_types_their_default_and_presets() {
        let stored = json!({
            "done": true,
            "default_preset": "time-lapse",
            "shoots": ["time-lapse", "motorsport-track"],
            "presets": { "time-lapse": { "faces": true }, "night-sky": { "plates": 1 } },
            "all": { "evening": true },
        });
        let merged = build_profile(&answers(&[]), Some(&stored));
        assert_eq!(merged["shoots"], json!(["time-lapse"]));
        assert_eq!(merged["default_preset"], json!("time-lapse"));
        assert_eq!(
            merged["presets"],
            json!({ "time-lapse": { "faces": true }, "night-sky": { "plates": 1 } })
        );
        assert_eq!(merged["all"], json!({ "evening": true }));
        assert_eq!(merged["done"], json!(true));
        // Carried types are not previewed on the last screen.
        assert_eq!(
            summary_lines(Some(&json!({ "shoots": ["time-lapse", "wedding"] })))
                .iter()
                .map(|line| line.preset.as_str())
                .collect::<Vec<_>>(),
            ["wedding"]
        );
    }

    #[test]
    fn the_first_type_chosen_is_the_default_the_rest_follow_as_chosen() {
        let profile = build_profile(
            &answers(&["wedding", "motorsport-track", "wedding", "not-a-type"]),
            None,
        );
        assert_eq!(profile["default_preset"], json!("wedding"));
        assert_eq!(profile["shoots"], json!(["wedding", "motorsport-track"]));
        assert_eq!(order_selected(&["a", "b", "c"], Some("c")), ["c", "a", "b"]);
        assert_eq!(order_selected(&["a", "b"], Some("zz")), ["a", "b"]);
        assert_eq!(order_selected(&["a", "b"], None), ["a", "b"]);
    }

    #[test]
    fn who_is_in_the_pictures_sets_faces_and_people_for_that_motorsport_type_only() {
        let selected = [
            "motorsport-track",
            "motorsport-rally",
            "motorsport-burnouts",
            "wedding",
        ];
        let profile = build_profile(
            &WizardAnswers {
                selected: selected.to_vec(),
                people: map(json!({
                    "motorsport-track": "faces",
                    "motorsport-rally": "none",
                    "motorsport-burnouts": "around",
                    "wedding": "faces",
                })),
                ..answers(&[])
            },
            None,
        );
        assert_eq!(
            profile["presets"]["motorsport-track"],
            json!({ "faces": true })
        );
        assert_eq!(
            profile["presets"]["motorsport-rally"],
            json!({ "people": false })
        );
        // The type's own default: nothing stored. A wedding is never asked.
        assert_eq!(profile["presets"].get("motorsport-burnouts"), None);
        assert_eq!(profile["presets"].get("wedding"), None);
    }

    #[test]
    fn faces_at_motorsport_are_off_until_asked_for_and_people_stay_on() {
        for id in [
            "motorsport-track",
            "motorsport-rally",
            "motorsport-burnouts",
        ] {
            assert!(is_on(&shots(id), "people"), "{id}");
            assert!(!is_on(&shots(id), "faces"), "{id}");
        }
        assert!(is_on(
            &apply_overrides(
                &shots("motorsport-track"),
                Some(&json!({ "faces": true })),
                Some(&json!({}))
            ),
            "names"
        ));
    }

    #[test]
    fn drift_drag_and_bike_racing_ask_who_is_in_the_pictures_too() {
        let added = [
            "motorsport-drift",
            "motorsport-drag",
            "motorsport-bike-road",
            "motorsport-bike-dirt",
            "motorsport-bike-stunt",
        ];
        for id in added {
            assert!(PEOPLE_PRESETS.contains(&id), "{id}");
            assert!(is_on(&shots(id), "people"), "{id}");
            assert!(!is_on(&shots(id), "faces"), "{id}");
        }
        // The face answer stores the same switch the older motorsport types store.
        assert_eq!(
            build_profile(
                &WizardAnswers {
                    selected: vec!["motorsport-drift"],
                    people: map(json!({ "motorsport-drift": "faces" })),
                    ..answers(&[])
                },
                None
            )["presets"]["motorsport-drift"],
            json!({ "faces": true })
        );
        assert_eq!(
            build_profile(
                &WizardAnswers {
                    selected: vec!["motorsport-bike-road"],
                    people: map(json!({ "motorsport-bike-road": "none" })),
                    ..answers(&[])
                },
                None
            )["presets"]["motorsport-bike-road"],
            json!({ "people": false })
        );
        // The meets keep faces on, so they are not asked.
        assert!(!PEOPLE_PRESETS.contains(&"motorsport-meet"));
        assert!(!PEOPLE_PRESETS.contains(&"motorsport-bike-meet"));
    }

    #[test]
    fn readers_start_from_what_the_chosen_types_read_and_only_changed_ones_are_saved() {
        let selected = ["motorsport-track", "wedding"];
        let on = prefilled_reads(&selected, &Map::new());
        assert_eq!(on["numbers"], json!(true));
        assert_eq!(on["plates"], json!(true));
        // Names are on for a wedding, and for track days only once faces are on.
        assert_eq!(on["names"], json!(true));
        // Nothing touched: nothing saved beyond the done mark and the types.
        assert_eq!(
            build_profile(&answers(&selected), None).get("presets"),
            None
        );
        // Plates off: only where plates are read at all.
        let plates_off = build_profile(
            &WizardAnswers {
                reads: map(json!({ "plates": false })),
                ..answers(&selected)
            },
            None,
        );
        assert_eq!(
            plates_off["presets"]["motorsport-track"],
            json!({ "plates": false })
        );
        assert_eq!(plates_off["presets"].get("wedding"), None);
        assert_eq!(
            reader_applies(&selected, "plates", &Map::new()),
            ["motorsport-track"]
        );
        // A reader switched on where the type has a car to read.
        let plates_on = build_profile(
            &WizardAnswers {
                reads: map(json!({ "plates": true })),
                ..answers(&["motorsport"])
            },
            None,
        );
        assert_eq!(
            plates_on["presets"]["motorsport"],
            json!({ "plates": true })
        );
        // Names off at a wedding.
        let names_off = build_profile(
            &WizardAnswers {
                reads: map(json!({ "names": false })),
                ..answers(&selected)
            },
            None,
        );
        assert_eq!(names_off["presets"]["wedding"], json!({ "names": false }));
    }

    #[test]
    fn names_need_faces_unchecking_or_checking_them_where_faces_are_off_does_nothing() {
        let around = build_profile(
            &WizardAnswers {
                selected: vec!["motorsport-track"],
                people: map(json!({ "motorsport-track": "around" })),
                reads: map(json!({ "names": true })),
                ..answers(&[])
            },
            None,
        );
        assert_eq!(around.get("presets"), None);
        let faces = build_profile(
            &WizardAnswers {
                selected: vec!["motorsport-track"],
                people: map(json!({ "motorsport-track": "faces" })),
                reads: map(json!({ "names": false })),
                ..answers(&[])
            },
            None,
        );
        assert_eq!(
            faces["presets"]["motorsport-track"],
            json!({ "faces": true, "names": false })
        );
    }

    #[test]
    fn field_and_court_sport_read_jersey_numbers_off_the_people() {
        assert!(is_on(&shots("sport-field"), "numbers"));
        assert!(is_on(&shots("sport-court"), "numbers"));
        let row = shots("sport-field")
            .reads
            .into_iter()
            .find(|row| row.key == "numbers")
            .unwrap();
        assert_eq!(row.label, "Jersey numbers");
        assert_eq!(row.requires.as_deref(), Some("people"));
        // Unchecking numbers applies to the sport types that read them.
        let profile = build_profile(
            &WizardAnswers {
                selected: vec!["sport-field", "wedding"],
                reads: map(json!({ "numbers": false })),
                ..answers(&[])
            },
            None,
        );
        assert_eq!(
            profile["presets"]["sport-field"],
            json!({ "numbers": false })
        );
        assert_eq!(profile["presets"].get("wedding"), None);
    }

    #[test]
    fn moments_lifting_frames_is_on_unless_turned_off_for_every_type_at_once() {
        assert_eq!(build_profile(&answers(&["wedding"]), None).get("all"), None);
        assert_eq!(
            build_profile(
                &WizardAnswers {
                    moments_rank: false,
                    ..answers(&["wedding"])
                },
                None
            )["all"],
            json!({ "moments_rank": false })
        );
    }

    #[test]
    fn blur_follows_the_types_unless_a_level_is_chosen() {
        assert_eq!(
            build_profile(&answers(&["wedding"]), None).get("blur"),
            None
        );
        assert_eq!(
            build_profile(
                &WizardAnswers {
                    blur: Some("strict"),
                    ..answers(&["wedding"])
                },
                None
            )["blur"],
            json!("strict")
        );
        assert_eq!(
            build_profile(
                &WizardAnswers {
                    blur: Some("extreme"),
                    ..answers(&["wedding"])
                },
                None
            )
            .get("blur"),
            None
        );
    }

    #[test]
    fn a_types_own_switch_wins_over_the_one_for_every_type() {
        let profile = json!({
            "all": { "faces": false, "moments_rank": false },
            "presets": { "wedding": { "faces": true } },
        });
        assert_eq!(
            profile_defaults(Some(&profile), "wedding"),
            map(json!({ "faces": true, "moments_rank": false }))
        );
        assert_eq!(
            profile_defaults(Some(&profile), "portrait"),
            map(json!({ "faces": false, "moments_rank": false }))
        );
    }

    #[test]
    fn the_album_override_beats_the_profile_default_beats_the_type_policy() {
        let base = shots("motorsport-track");
        let faces = |summary: &Summary| summary.row("faces").unwrap().clone();
        assert!(!faces(&apply_overrides(&base, None, None)).on);
        let mine = apply_overrides(&base, None, Some(&json!({ "faces": true })));
        assert!(faces(&mine).on);
        // Clearing the album's switch goes back to the profile's default.
        assert!(faces(&mine).default);
        assert!(!faces(&mine).overridden);
        // The album's own override wins both ways.
        assert!(
            !faces(&apply_overrides(
                &base,
                Some(&json!({ "faces": false })),
                Some(&json!({ "faces": true }))
            ))
            .on
        );
        assert!(
            faces(&apply_overrides(
                &shots("portrait"),
                Some(&json!({ "faces": true })),
                Some(&json!({ "faces": false }))
            ))
            .on
        );
    }

    #[test]
    fn the_profile_round_trips_through_the_wizard() {
        let chosen = ["motorsport-track", "sport-field", "wedding"];
        let first = WizardAnswers {
            selected: chosen.to_vec(),
            people: map(json!({ "motorsport-track": "faces" })),
            reads: map(json!({ "plates": false })),
            blur: Some("strict"),
            moments_rank: false,
        };
        let profile = Value::Object(build_profile(&first, None));
        let back = answers_from_profile(Some(&profile));
        assert_eq!(back.selected, chosen);
        assert_eq!(back.default_id.as_deref(), Some("motorsport-track"));
        assert_eq!(back.people["motorsport-track"], json!("faces"));
        assert_eq!(back.reads["plates"], json!(false));
        assert_eq!(back.blur.as_deref(), Some("strict"));
        assert!(!back.moments_rank);
        let picked: Vec<&str> = back.selected.iter().map(String::as_str).collect();
        let reordered: Vec<String> = order_selected(&picked, back.default_id.as_deref());
        let again = build_profile(
            &WizardAnswers {
                selected: reordered.iter().map(String::as_str).collect(),
                people: back.people.clone(),
                reads: back.reads.clone(),
                blur: back.blur.as_deref(),
                moments_rank: back.moments_rank,
            },
            None,
        );
        assert_eq!(again, map(profile));
        // No profile, no answers.
        assert!(answers_from_profile(None).selected.is_empty());
    }

    #[test]
    fn the_last_screen_says_what_conrod_will_do_for_each_type() {
        let profile = Value::Object(build_profile(
            &WizardAnswers {
                selected: vec!["motorsport-track", "wedding"],
                people: map(json!({ "motorsport-track": "faces" })),
                blur: Some("strict"),
                ..answers(&[])
            },
            None,
        ));
        let lines = summary_lines(Some(&profile));
        let track = &lines[0];
        assert_eq!(track.title, "Track days");
        assert!(track.looks.contains(&"faces & eyes".to_string()));
        assert!(track.looks.contains(&"people".to_string()));
        assert!(track.reads.contains(&"race numbers".to_string()));
        assert_eq!(track.blur, "strict");
        let wedding = &lines[1];
        assert_eq!(wedding.title, "Weddings");
        assert_eq!(wedding.reads, ["names (from faces)"]);
        assert!(wedding.moments.contains("lets them help choose keepers"));
        let off = &summary_lines(Some(&Value::Object(build_profile(
            &WizardAnswers {
                selected: vec!["wedding"],
                moments_rank: false,
                ..answers(&[])
            },
            None,
        ))))[0];
        assert!(off.moments.contains("never lets them choose keepers"));
        assert!(summary_lines(None).is_empty());
        assert_eq!(
            list_words(&["a".into(), "b".into(), "c".into()]),
            "a, b and c"
        );
        assert_eq!(list_words(&["a".into()]), "a");
        assert_eq!(list_words(&[]), "");
    }

    #[test]
    fn the_wizard_language_row_is_automatic_first_then_every_native_name() {
        let options = wizard_language_options();
        assert_eq!(options[0].code, "auto");
        assert_eq!(options[0].name, "Automatic");
        assert_eq!(
            options[1..]
                .iter()
                .map(|option| option.name.as_str())
                .collect::<Vec<_>>(),
            [
                "English",
                "Español",
                "Deutsch",
                "Français",
                "日本語",
                "Português (Brasil)",
                "简体中文",
                "Türkçe"
            ]
        );
        let codes: std::collections::BTreeSet<&str> =
            options.iter().map(|option| option.code).collect();
        assert_eq!(codes.len(), options.len());
    }

    #[test]
    fn a_language_picked_in_step_1_changes_the_step_text_at_once() {
        let mut catalog = Catalog::new();
        catalog.insert(
            "What do you shoot?".to_string(),
            CatalogValue::Single("Was fotografierst du?".to_string()),
        );
        catalog.insert(
            "What you shoot".to_string(),
            CatalogValue::Single("Was du fotografierst".to_string()),
        );
        __set_catalog_for_tests("de", catalog);
        set_locale("de");
        assert_eq!(wizard_screen_title(0), "Was fotografierst du?");
        assert_eq!(wizard_step_name(0), "Was du fotografierst");
        set_locale("en");
        // The next step is drawn in the new language.
        assert_eq!(wizard_screen_title(0), "What do you shoot?");
        __reset_for_tests();
    }
}
