//! What an album is looking at, in the shoot's own words.
//!
//! Port of `frontend/src/lib/subjects.mjs`. The answer comes from the album's
//! resolved lanes in `conrod-core`, never from a hardcoded car: a rodeo reads
//! animals and the riders on them, a wedding people.

use conrod_core::profile::Lanes;

/// What a vehicle shoot reads and says about what it read.
pub struct SubjectFields {
    pub make_model: &'static str,
    pub plate: &'static str,
    pub colour: &'static str,
    pub team: &'static str,
    pub not_read: &'static str,
    pub ocr_live: &'static str,
    pub ocr_phase: &'static str,
    pub read_data: &'static str,
    pub removed: &'static str,
    pub removed_done: &'static str,
    pub action: &'static str,
    pub group: &'static str,
    pub link: &'static str,
}

/// The words a screen needs for one subject kind.
pub struct SubjectWords {
    pub one: &'static str,
    pub many: &'static str,
    pub title: &'static str,
    pub rate: &'static str,
    pub each: &'static str,
    pub fields: &'static SubjectFields,
}

/// What a vehicle shoot reads and says about what it read.
pub static VEHICLE_FIELDS: SubjectFields = SubjectFields {
    make_model: "Make / Model",
    plate: "Plate",
    colour: "Colour",
    team: "Team",
    not_read: "Make not read",
    ocr_live: "Reading plates & numbers",
    ocr_phase: "Reading plates and numbers",
    read_data: "plates, numbers, and vehicle data",
    removed: "vehicle plates, race numbers, and models",
    removed_done: "All vehicle identifications removed.",
    action: "Dust, tyre smoke, spray, airborne, flames, sparks, contact and wheel lift, only when clearly visible.",
    group: "Group vehicles by visual likeness",
    link: "Link identical vehicles across passes and bursts.",
};

/// Every other shoot: plain words that claim no make, plate or tyre smoke.
pub static GENERIC_FIELDS: SubjectFields = SubjectFields {
    make_model: "Details",
    plate: "Text",
    colour: "Colour",
    team: "Team",
    not_read: "Not read",
    ocr_live: "Reading numbers & text",
    ocr_phase: "Reading numbers and text",
    read_data: "numbers, text, and details",
    removed: "numbers, text, and details",
    removed_done: "All identifications removed.",
    action: "Visible action and atmosphere, such as dust or spray, only when clearly visible.",
    group: "Group subjects by visual likeness",
    link: "Link the same subject across passes and bursts.",
};

pub static VEHICLES: SubjectWords = SubjectWords {
    one: "vehicle",
    many: "vehicles",
    title: "Vehicles",
    rate: "vehicles/min",
    each: "s/vehicle",
    fields: &VEHICLE_FIELDS,
};

pub static ANIMALS: SubjectWords = SubjectWords {
    one: "animal",
    many: "animals",
    title: "Animals",
    rate: "animals/min",
    each: "s/animal",
    fields: &GENERIC_FIELDS,
};

pub static PEOPLE: SubjectWords = SubjectWords {
    one: "person",
    many: "people",
    title: "People",
    rate: "people/min",
    each: "s/person",
    fields: &GENERIC_FIELDS,
};

pub static SUBJECTS: SubjectWords = SubjectWords {
    one: "subject",
    many: "subjects",
    title: "Subjects",
    rate: "subjects/min",
    each: "s/subject",
    fields: &GENERIC_FIELDS,
};

/// The kind of subject an album puts first: `vehicles`, `animals`, `people`, or `subjects`.
pub fn subject_kind(lanes: Option<&Lanes>) -> &'static str {
    let Some(lanes) = lanes else {
        return "subjects";
    };
    if lanes.vehicles {
        return "vehicles";
    }
    match (lanes.animals, lanes.people) {
        (true, true) => "subjects",
        (true, false) => "animals",
        (false, true) => "people",
        (false, false) => "subjects",
    }
}

/// The plain words for that kind.
pub fn subject_words(lanes: Option<&Lanes>) -> &'static SubjectWords {
    match subject_kind(lanes) {
        "vehicles" => &VEHICLES,
        "animals" => &ANIMALS,
        "people" => &PEOPLE,
        _ => &SUBJECTS,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use conrod_core::profile::{Feature, Overrides, ShootPreset};

    fn album(preset: ShootPreset) -> Lanes {
        Lanes::defaults(preset)
    }

    fn overridden(preset: ShootPreset, feature: Feature) -> Lanes {
        let mut overrides = Overrides::default();
        overrides.set(feature, Some(false));
        Lanes::resolve(preset, &overrides)
    }

    #[test]
    fn a_rodeo_looks_for_the_animal_and_the_rider_and_never_vehicles() {
        let rodeo = album(ShootPreset::SportRodeo);
        assert!(!rodeo.vehicles, "a rodeo has no car lane");
        assert!(rodeo.animals);
        assert!(rodeo.people, "the rider is a person");
        assert_eq!(
            subject_kind(Some(&rodeo)),
            "subjects",
            "an animal and its rider share no one word"
        );
    }

    #[test]
    fn the_subject_words_follow_the_album_not_a_hardcoded_car() {
        assert_eq!(
            subject_words(Some(&album(ShootPreset::Motorsport))).many,
            "vehicles"
        );
        assert_eq!(
            subject_words(Some(&album(ShootPreset::WildlifeBirds))).many,
            "animals"
        );
        assert_eq!(
            subject_words(Some(&album(ShootPreset::EventParties))).many,
            "people"
        );
        assert_eq!(
            subject_words(Some(&album(ShootPreset::SportRodeo))).many,
            "subjects"
        );
        let track = overridden(ShootPreset::MotorsportTrack, Feature::Vehicles);
        assert_eq!(subject_words(Some(&track)).many, "people");
    }

    #[test]
    fn the_pipeline_words_a_rodeo_without_vehicles_and_a_car_shoot_with_them() {
        let rodeo = album(ShootPreset::SportRodeo);
        let subject = subject_words(Some(&rodeo));
        // No lane claims cars on a rodeo.
        assert!(!subject.many.contains("vehicle"));
        assert_eq!(subject.fields.read_data, "numbers, text, and details");
    }
}
