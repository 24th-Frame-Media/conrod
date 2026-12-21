//! What a detection is, for the Review grid's filter tabs and its per-row
//! drawing. The class and region type decide it; the order of the checks is the
//! frontend's, so a legacy `eye` row is a landmark even if its class says
//! something else.
//!
//! Port of `getCategory` from `frontend/src/components/DetectionsTable.tsx`.

use crate::types::Detection;

/// The COCO animal class names: a bull or a horse is a subject, never a vehicle.
pub const ANIMAL_CLASSES: [&str; 11] = [
    "bird", "cat", "dog", "horse", "sheep", "cow", "elephant", "bear", "zebra", "giraffe", "animal",
];

/// The category a detection belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Vehicle,
    Animal,
    Person,
    Plate,
    Landmark,
}

impl Category {
    /// The filter tab's id for this category.
    pub fn word(self) -> &'static str {
        match self {
            Category::Vehicle => "vehicle",
            Category::Animal => "animal",
            Category::Person => "person",
            Category::Plate => "plate",
            Category::Landmark => "landmark",
        }
    }
}

/// The category of a detection: a legacy eye row is a landmark, a plate is a
/// plate, a person (or legacy face row) is a person, a COCO animal is an
/// animal, and everything else is a vehicle. Class and region type are compared
/// lowercased.
pub fn get_category(detection: &Detection) -> Category {
    let cls = detection.cls.as_deref().unwrap_or("").to_lowercase();
    let region = detection
        .region_type
        .as_deref()
        .unwrap_or("")
        .to_lowercase();
    if cls == "eye" || region == "eye" {
        return Category::Landmark;
    }
    if cls == "plate" || region == "plate" {
        return Category::Plate;
    }
    if cls == "person" || cls == "face" || region == "person" || region == "face" {
        return Category::Person;
    }
    if ANIMAL_CLASSES.contains(&cls.as_str()) {
        return Category::Animal;
    }
    Category::Vehicle
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detection(cls: Option<&str>, region: Option<&str>) -> Detection {
        Detection {
            cls: cls.map(str::to_string),
            region_type: region.map(str::to_string),
            ..Detection::default()
        }
    }

    #[test]
    fn an_eye_is_a_landmark_from_either_field() {
        assert_eq!(
            get_category(&detection(Some("eye"), None)),
            Category::Landmark
        );
        assert_eq!(
            get_category(&detection(Some("car"), Some("eye"))),
            Category::Landmark
        );
        // The eye check comes first, so a stray plate class does not win.
        assert_eq!(
            get_category(&detection(Some("plate"), Some("eye"))),
            Category::Landmark
        );
    }

    #[test]
    fn a_plate_is_a_plate_from_either_field() {
        assert_eq!(
            get_category(&detection(Some("plate"), None)),
            Category::Plate
        );
        assert_eq!(
            get_category(&detection(None, Some("plate"))),
            Category::Plate
        );
        assert_eq!(
            get_category(&detection(Some("Plate"), Some("PLATE"))),
            Category::Plate
        );
    }

    #[test]
    fn a_person_or_a_face_is_a_person_from_either_field() {
        for detection in [
            detection(Some("person"), None),
            detection(Some("face"), None),
            detection(None, Some("person")),
            detection(None, Some("face")),
        ] {
            assert_eq!(get_category(&detection), Category::Person);
        }
    }

    #[test]
    fn every_coco_animal_class_is_an_animal() {
        for animal in ANIMAL_CLASSES {
            assert_eq!(
                get_category(&detection(Some(animal), None)),
                Category::Animal,
                "{animal}"
            );
        }
        assert_eq!(
            get_category(&detection(Some("HORSE"), None)),
            Category::Animal
        );
    }

    #[test]
    fn everything_else_is_a_vehicle() {
        assert_eq!(get_category(&Detection::default()), Category::Vehicle);
        assert_eq!(
            get_category(&detection(Some("car"), Some("vehicle"))),
            Category::Vehicle
        );
        assert_eq!(
            get_category(&detection(Some("truck"), None)),
            Category::Vehicle
        );
        // The region alone does not make an animal.
        assert_eq!(
            get_category(&detection(None, Some("horse"))),
            Category::Vehicle
        );
    }
}
