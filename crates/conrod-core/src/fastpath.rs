//! The entry-list fast path: when the race number read off a crop names one
//! car in the loaded entry list, that car is the answer and the vision model
//! is not asked.
//!
//! This only decides. The number read is whatever the OCR stage gave (a
//! Roundel read behind `conrod_vision::roundel`, stored as source
//! `roundel-v5`, or a legacy PP-OCR read), so a better number reader changes
//! nothing here; it only has to report a confidence on the same 0 to 1 scale
//! -- for Roundel, the selector probability. Every refusal has a code and a
//! sentence, kept per crop so the inspector can say why the model was asked.
//!
//! The path is taken only when all of these hold:
//!
//! - the subject was not edited by hand (a person's reading is never
//!   overwritten by a shortcut);
//! - the number was read with at least `min_confidence` (for Roundel, at or
//!   above the conservative selector threshold, the default);
//! - a whole-crop read (the weakest source, prone to livery digits) only counts
//!   on a race shoot;
//! - the number names exactly one entry (listed once, or once in the album's
//!   group or class);
//! - no earlier reading of the car (a classifier, a stored run) names another
//!   make or model than that entry.

use crate::entrylist::{Entry, EntryList, Lookup};
use crate::reconcile;

/// The default `entry_fast_path_confidence`: Roundel's conservative selector
/// threshold. One definition, in `settings`.
pub const DEFAULT_MIN_CONFIDENCE: f64 = crate::settings::DEFAULT_ENTRY_FAST_PATH_CONFIDENCE;

/// Everything the decision looks at.
#[derive(Debug, Clone, Copy)]
pub struct Request<'a> {
    pub list: &'a EntryList,
    /// The number the OCR stage read, with its source (`roundel-v5` for a
    /// Roundel read, `roundel` for a legacy plate-crop read, `ocr` for
    /// whole-crop text) and confidence.
    pub number: Option<&'a str>,
    pub source: &'a str,
    pub confidence: f64,
    pub min_confidence: f64,
    /// The subject carries a hand edit (a typed number, or a make/model the
    /// person typed): the fast path never overwrites it.
    pub hand_edited: bool,
    /// The album's group or class; `None` when it is not set.
    pub group: Option<&'a str>,
    /// A race shoot: a competition number is expected on the car.
    pub racing: bool,
    /// Make and model an earlier reading gave, if any.
    pub prior_make: Option<&'a str>,
    pub prior_model: Option<&'a str>,
}

/// Why the model is still asked.
#[derive(Debug, Clone, PartialEq)]
pub enum Skip {
    /// The setting is off.
    Off,
    /// The person edited this subject by hand; a shortcut never takes it.
    HandEdited,
    NoNumber,
    /// A whole-crop read off an album that is not a race shoot.
    WholeCropOffTrack,
    LowConfidence {
        got: f64,
        need: f64,
    },
    NotListed(String),
    /// The entry names no make or model, so there is no car to fill in.
    NoCar(String),
    /// Listed more than once and the album's group does not settle it.
    Ambiguous {
        number: String,
        count: usize,
    },
    /// An earlier reading of the car disagrees with the entry.
    Conflict {
        field: &'static str,
        read: String,
        entry: String,
    },
}

impl Skip {
    /// A short stable word, stored beside the read.
    pub fn code(&self) -> &'static str {
        match self {
            Skip::Off => "off",
            Skip::HandEdited => "hand_edited",
            Skip::NoNumber => "no_number",
            Skip::WholeCropOffTrack => "whole_crop_off_track",
            Skip::LowConfidence { .. } => "low_confidence",
            Skip::NotListed(_) => "not_listed",
            Skip::NoCar(_) => "no_car",
            Skip::Ambiguous { .. } => "ambiguous",
            Skip::Conflict { .. } => "conflict",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Skip::Off => "the entry-list fast path is off".into(),
            Skip::HandEdited => "this subject was edited by hand".into(),
            Skip::NoNumber => "no race number was read".into(),
            Skip::WholeCropOffTrack => {
                "the number came from whole-crop text on a shoot that is not a race".into()
            }
            Skip::LowConfidence { got, need } => {
                format!("number read at {got:.2}, below the {need:.2} the fast path needs")
            }
            Skip::NotListed(n) => format!("number {n} is not in the entry list"),
            Skip::NoCar(n) => format!("entry {n} lists no make or model"),
            Skip::Ambiguous { number, count } => {
                format!("number {number} names {count} entries; set the album's group to settle it")
            }
            Skip::Conflict { field, read, entry } => {
                format!("an earlier reading says {field} {read:?}, the entry says {entry:?}")
            }
        }
    }
}

/// The entry the fast path fills the car from, or why it is not taken.
pub fn decide<'a>(r: &Request<'a>) -> Result<&'a Entry, Skip> {
    let Some(number) = r.number.map(str::trim).filter(|n| !n.is_empty()) else {
        return Err(Skip::NoNumber);
    };
    if r.hand_edited {
        return Err(Skip::HandEdited);
    }
    if r.source == "ocr" && !r.racing {
        return Err(Skip::WholeCropOffTrack);
    }
    let need = crate::settings::threshold_or_default(r.min_confidence, DEFAULT_MIN_CONFIDENCE);
    if r.confidence + 1e-9 < need {
        return Err(Skip::LowConfidence {
            got: r.confidence,
            need,
        });
    }
    let entry = match r.list.lookup(number, r.group) {
        Lookup::Unique(entry) => entry,
        Lookup::Ambiguous(found) => {
            return Err(Skip::Ambiguous {
                number: number.to_string(),
                count: found.len(),
            })
        }
        Lookup::Missing => return Err(Skip::NotListed(number.to_string())),
    };
    if entry.make.is_none() && entry.model.is_none() {
        return Err(Skip::NoCar(entry.number.clone()));
    }
    if let Some(conflict) = conflict(entry, r.prior_make, r.prior_model) {
        return Err(conflict);
    }
    Ok(entry)
}

/// A prior make or model that the entry contradicts; a missing one never does.
fn conflict(entry: &Entry, make: Option<&str>, model: Option<&str>) -> Option<Skip> {
    fn known(s: Option<&str>) -> Option<&str> {
        s.map(str::trim).filter(|s| !s.is_empty())
    }
    let (make, model) = (known(make), known(model));
    if let (Some(read), Some(want)) = (make, entry.make.as_deref()) {
        if !reconcile::agrees("make", read, want) {
            return Some(Skip::Conflict {
                field: "make",
                read: read.into(),
                entry: want.into(),
            });
        }
    }
    if let (Some(read), Some(want)) = (model, entry.model.as_deref()) {
        let read_model = reconcile::model_without_make(make.or(entry.make.as_deref()), read);
        if !reconcile::agrees("model", read_model, want) {
            return Some(Skip::Conflict {
                field: "model",
                read: read.into(),
                entry: want.into(),
            });
        }
    }
    None
}

/// The sentence for a path that was taken.
pub fn taken_detail(entry: &Entry, source: &str, confidence: f64) -> String {
    let car = reconcile::vehicle_name(entry.make.as_deref(), entry.model.as_deref());
    format!(
        "number {} read by {source} at {confidence:.2} names one entry ({}); the vision model was not asked",
        entry.number,
        if car.is_empty() { "no car listed" } else { &car }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::entrylist;

    const LIST: &str = "number,team,drivers,make,model,class,group\n\
        7,Team Alpha,Ann Ash; Ben Birch,Ford,Mustang S650,FB,Supersprint A\n\
        42,Team Beta,Cal Cole,Toyota,GR Supra,FB,Supersprint A\n\
        10,Team Gamma,Dee Dunn,Toyota,86,IB,Supersprint B\n\
        10,Team Delta,Eli East,Toyota,86,IB,Supersprint D\n";

    fn request<'a>(list: &'a EntryList, number: &'a str, confidence: f64) -> Request<'a> {
        Request {
            list,
            number: Some(number),
            source: "roundel-v5",
            confidence,
            min_confidence: DEFAULT_MIN_CONFIDENCE,
            hand_edited: false,
            group: None,
            racing: true,
            prior_make: None,
            prior_model: None,
        }
    }

    #[test]
    fn a_confident_listed_number_is_taken() {
        let list = entrylist::parse(LIST).unwrap();
        let entry = decide(&request(&list, "7", 0.9)).unwrap();
        assert_eq!(entry.team.as_deref(), Some("Team Alpha"));
        // Leading zeros and exactly the threshold both count. The default
        // floor is Roundel's conservative operating point.
        assert_eq!(DEFAULT_MIN_CONFIDENCE, 0.84);
        assert!(decide(&request(&list, "007", 0.84)).is_ok());
    }

    #[test]
    fn a_low_confidence_read_is_not() {
        let list = entrylist::parse(LIST).unwrap();
        // Above the normal Roundel threshold (0.68) but below the fast
        // path's conservative one: still asked of the model.
        let skip = decide(&request(&list, "7", 0.83)).unwrap_err();
        assert_eq!(skip.code(), "low_confidence");
        assert!(skip.detail().contains("0.83"));
        // The floor is the caller's setting, not a constant here.
        let r = Request {
            min_confidence: 0.5,
            ..request(&list, "7", 0.83)
        };
        assert!(decide(&r).is_ok());
    }

    #[test]
    fn a_hand_edited_subject_is_never_taken() {
        let list = entrylist::parse(LIST).unwrap();
        let r = Request {
            hand_edited: true,
            ..request(&list, "7", 0.99)
        };
        let skip = decide(&r).unwrap_err();
        assert_eq!(skip, Skip::HandEdited);
        assert_eq!(skip.code(), "hand_edited");
    }

    #[test]
    fn a_number_not_in_the_list_is_not() {
        let list = entrylist::parse(LIST).unwrap();
        assert_eq!(
            decide(&request(&list, "99", 0.99)).unwrap_err(),
            Skip::NotListed("99".into())
        );
        let none = Request {
            number: None,
            ..request(&list, "7", 0.99)
        };
        assert_eq!(decide(&none).unwrap_err(), Skip::NoNumber);
    }

    #[test]
    fn a_number_listed_in_two_groups_is_ambiguous_until_the_group_is_known() {
        let list = entrylist::parse(LIST).unwrap();
        let skip = decide(&request(&list, "10", 0.99)).unwrap_err();
        assert_eq!(
            skip,
            Skip::Ambiguous {
                number: "10".into(),
                count: 2
            }
        );
        assert_eq!(skip.code(), "ambiguous");
        for (group, team) in [
            ("Supersprint B", "Team Gamma"),
            ("supersprint d", "Team Delta"),
        ] {
            let r = Request {
                group: Some(group),
                ..request(&list, "10", 0.99)
            };
            assert_eq!(decide(&r).unwrap().team.as_deref(), Some(team));
        }
        // A group that does not run the number does not take it either.
        let r = Request {
            group: Some("Supersprint A"),
            ..request(&list, "10", 0.99)
        };
        assert_eq!(decide(&r).unwrap_err().code(), "not_listed");
        // A class works as well as a group: two entries still tie on it.
        let r = Request {
            group: Some("IB"),
            ..request(&list, "10", 0.99)
        };
        assert_eq!(decide(&r).unwrap_err().code(), "ambiguous");
        let r = Request {
            group: Some("FB"),
            ..request(&list, "7", 0.99)
        };
        assert!(decide(&r).is_ok());
    }

    #[test]
    fn an_earlier_make_that_disagrees_blocks_it() {
        let list = entrylist::parse(LIST).unwrap();
        let r = Request {
            prior_make: Some("Holden"),
            ..request(&list, "7", 0.99)
        };
        let skip = decide(&r).unwrap_err();
        assert_eq!(skip.code(), "conflict");
        assert!(skip.detail().contains("Holden"));
        // The same make, with a model that names the entry's, is fine...
        let r = Request {
            prior_make: Some("ford"),
            prior_model: Some("Ford Mustang"),
            ..request(&list, "7", 0.99)
        };
        assert!(decide(&r).is_ok());
        // ...and a different model of the same make is not.
        let r = Request {
            prior_make: Some("Ford"),
            prior_model: Some("Focus"),
            ..request(&list, "7", 0.99)
        };
        assert_eq!(decide(&r).unwrap_err().code(), "conflict");
        // An entry with a model but no make does not conflict on make.
        let model_only = entrylist::parse("number,model\n5,Mustang\n").unwrap();
        let r = Request {
            prior_make: Some("Holden"),
            ..request(&model_only, "5", 0.99)
        };
        assert!(decide(&r).is_ok());
    }

    #[test]
    fn an_entry_with_no_car_gives_the_model_nothing_to_skip() {
        let bare = entrylist::parse("number,team\n5,Solo\n").unwrap();
        assert_eq!(
            decide(&request(&bare, "5", 0.99)).unwrap_err(),
            Skip::NoCar("5".into())
        );
    }

    #[test]
    fn whole_crop_text_counts_only_on_a_race_shoot() {
        let list = entrylist::parse(LIST).unwrap();
        let whole = |racing| Request {
            source: "ocr",
            racing,
            ..request(&list, "7", 0.99)
        };
        assert!(decide(&whole(true)).is_ok());
        assert_eq!(
            decide(&whole(false)).unwrap_err().code(),
            "whole_crop_off_track"
        );
        // A roundel read is a localised number panel: fine anywhere.
        let roundel = Request {
            racing: false,
            ..request(&list, "7", 0.99)
        };
        assert!(decide(&roundel).is_ok());
    }

    #[test]
    fn the_sentence_names_the_entry() {
        let list = entrylist::parse(LIST).unwrap();
        let entry = decide(&request(&list, "42", 0.9)).unwrap();
        let text = taken_detail(entry, "roundel-v5", 0.9);
        assert!(text.contains("42") && text.contains("Toyota GR Supra") && text.contains("0.90"));
    }
}
