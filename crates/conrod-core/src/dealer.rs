//! Shared pure types and rules for the experimental Dealership Shot Tagger.
//!
//! Covers confidence bands, physical-to-role side mapping (RHD/LHD), the 38
//! shot-angle keywords exported to XMP, and the missing-angle checklist.

use serde::{Deserialize, Serialize};

/// Calibrated probability at or above which an angle tag is prefilled and
/// counts toward grouping and the shot checklist.
pub const HIGH_CONF: f32 = 0.75;
/// Calibrated probability band for a suggestion that needs quick checking.
pub const MEDIUM_CONF: f32 = 0.60;
/// Default sigmoid threshold for binary flags (`plate_visible`, `reflection`, `people`).
pub const FLAG_THRESHOLD: f32 = 0.5;
/// Temperature fitted on validation split (`conrod-dealer` `v0.1.0-exp`).
pub const DEFAULT_TEMP_TAG: f32 = 0.8109;

/// Tags whose meaning requires physical vehicle side (`L` or `R`).
pub const SIDE_REQUIRED_TAGS: [&str; 3] = ["ext_front34", "ext_side", "ext_rear34"];

/// Binary output flags in logit order.
pub const FLAGS: [&str; 3] = ["plate_visible", "reflection", "people"];

/// Metadata for one dealership shot-angle tag, matching `config.json`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TagMeta {
    pub id: &'static str,
    pub group: &'static str,
    pub side_required: bool,
    pub xmp_keyword: &'static str,
}

/// All 38 tags of `kapsikkum/conrod-dealer` `v0.1.0-exp` in output-logit order.
pub const TAG_META: [TagMeta; 38] = [
    TagMeta {
        id: "ext_front",
        group: "exterior",
        side_required: false,
        xmp_keyword: "Dealer|Exterior|Front",
    },
    TagMeta {
        id: "ext_front34",
        group: "exterior",
        side_required: true,
        xmp_keyword: "Dealer|Exterior|Front 3/4",
    },
    TagMeta {
        id: "ext_side",
        group: "exterior",
        side_required: true,
        xmp_keyword: "Dealer|Exterior|Side",
    },
    TagMeta {
        id: "ext_rear34",
        group: "exterior",
        side_required: true,
        xmp_keyword: "Dealer|Exterior|Rear 3/4",
    },
    TagMeta {
        id: "ext_rear",
        group: "exterior",
        side_required: false,
        xmp_keyword: "Dealer|Exterior|Rear",
    },
    TagMeta {
        id: "ext_high",
        group: "exterior",
        side_required: false,
        xmp_keyword: "Dealer|Exterior|High",
    },
    TagMeta {
        id: "ext_low",
        group: "exterior",
        side_required: false,
        xmp_keyword: "Dealer|Exterior|Low",
    },
    TagMeta {
        id: "det_wheel",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Wheel",
    },
    TagMeta {
        id: "det_headlight",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Headlight",
    },
    TagMeta {
        id: "det_taillight",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Taillight",
    },
    TagMeta {
        id: "det_badge",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Badge",
    },
    TagMeta {
        id: "det_grille",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Grille",
    },
    TagMeta {
        id: "det_engine",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Engine Bay",
    },
    TagMeta {
        id: "det_boot",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Boot Open",
    },
    TagMeta {
        id: "det_roof",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Roof",
    },
    TagMeta {
        id: "det_port",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Fuel or Charge Port",
    },
    TagMeta {
        id: "det_under",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Undercarriage",
    },
    TagMeta {
        id: "det_damage",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Damage",
    },
    TagMeta {
        id: "int_dash",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Dashboard",
    },
    TagMeta {
        id: "int_cluster",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Instrument Cluster",
    },
    TagMeta {
        id: "int_infotainment",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Infotainment",
    },
    TagMeta {
        id: "int_console",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Centre Console",
    },
    TagMeta {
        id: "int_steering",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Steering Wheel",
    },
    TagMeta {
        id: "int_seats_front",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Front Seats",
    },
    TagMeta {
        id: "int_seats_rear",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Rear Seats",
    },
    TagMeta {
        id: "int_door",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Door Card",
    },
    TagMeta {
        id: "int_headliner",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Headliner",
    },
    TagMeta {
        id: "int_boot",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Boot Interior",
    },
    TagMeta {
        id: "oth_keys_books",
        group: "other",
        side_required: false,
        xmp_keyword: "Dealer|Other|Keys & Books",
    },
    TagMeta {
        id: "oth_vin",
        group: "other",
        side_required: false,
        xmp_keyword: "Dealer|Other|VIN & Compliance Plate",
    },
    TagMeta {
        id: "oth_nonvehicle",
        group: "other",
        side_required: false,
        xmp_keyword: "Dealer|Other|Non-Vehicle",
    },
    TagMeta {
        id: "oth_other",
        group: "other",
        side_required: false,
        xmp_keyword: "Dealer|Other|Other",
    },
    TagMeta {
        id: "det_exhaust",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Exhaust",
    },
    TagMeta {
        id: "det_door_handle",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Door Handle",
    },
    TagMeta {
        id: "det_mirror",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Wing Mirror",
    },
    TagMeta {
        id: "int_pedals",
        group: "interior",
        side_required: false,
        xmp_keyword: "Dealer|Interior|Pedals",
    },
    TagMeta {
        id: "det_jamb_sill",
        group: "detail",
        side_required: false,
        xmp_keyword: "Dealer|Detail|Door Jamb & Sill",
    },
    TagMeta {
        id: "oth_parts",
        group: "other",
        side_required: false,
        xmp_keyword: "Dealer|Other|Loose Parts",
    },
];

/// The core dealership angle checklist: `(tag, physical_side)`.
pub const CORE_CHECKLIST: [(&str, Option<&str>); 16] = [
    ("ext_front", None),
    ("ext_front34", Some("R")),
    ("ext_front34", Some("L")),
    ("ext_side", Some("R")),
    ("ext_side", Some("L")),
    ("ext_rear34", Some("R")),
    ("ext_rear34", Some("L")),
    ("ext_rear", None),
    ("det_wheel", None),
    ("det_engine", None),
    ("int_dash", None),
    ("int_cluster", None),
    ("int_seats_front", None),
    ("int_seats_rear", None),
    ("int_boot", None),
    ("oth_keys_books", None),
];

/// Look up metadata for a tag id.
pub fn tag_meta(tag: &str) -> Option<&'static TagMeta> {
    TAG_META.iter().find(|meta| meta.id == tag)
}

/// Whether `tag` is one of the 38 known dealership tags.
pub fn is_valid_tag(tag: &str) -> bool {
    tag_meta(tag).is_some()
}

/// Whether `tag` carries a physical vehicle side (`L` or `R`).
pub fn is_side_required(tag: &str) -> bool {
    SIDE_REQUIRED_TAGS.contains(&tag)
}

/// Short human label for a tag id (for UI chips and checklists).
pub fn tag_label(tag: &str) -> String {
    if let Some(meta) = tag_meta(tag) {
        meta.xmp_keyword
            .rsplit('|')
            .next()
            .unwrap_or(tag)
            .to_string()
    } else {
        tag.to_string()
    }
}

/// Map physical vehicle side (`"L"` / `"R"`) to `"Driver"` or `"Passenger"`
/// using `drive_side` (`"rhd"` or `"lhd"`).
pub fn map_side_role(physical_side: &str, drive_side: &str) -> Option<&'static str> {
    let lhd =
        crate::settings::dealer_drive_side_word(drive_side) == crate::settings::DEALER_DRIVE_LHD;
    match (physical_side.trim().to_ascii_uppercase().as_str(), lhd) {
        ("L", false) => Some("Passenger"),
        ("R", false) => Some("Driver"),
        ("L", true) => Some("Driver"),
        ("R", true) => Some("Passenger"),
        _ => None,
    }
}

/// Single-vehicle metadata stored on a dealership stock album.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct DealerCarInfo {
    pub plate: String,
    /// True while `plate` was filled automatically from plate OCR; cleared once hand-edited.
    pub plate_auto: bool,
    pub make: String,
    pub model: String,
    pub year: String,
    pub odometer_km: String,
    pub stock_no: String,
    pub notes: String,
}

impl DealerCarInfo {
    /// True when every vehicle field is blank or whitespace-only.
    pub fn is_empty(&self) -> bool {
        self.plate.trim().is_empty()
            && self.make.trim().is_empty()
            && self.model.trim().is_empty()
            && self.year.trim().is_empty()
            && self.odometer_km.trim().is_empty()
            && self.stock_no.trim().is_empty()
            && self.notes.trim().is_empty()
    }

    /// Fill `plate` from automatic plate OCR only when blank or still auto-filled.
    /// Never overwrites a hand-edited plate. Returns whether `plate` changed.
    pub fn merge_auto_plate(&mut self, plate: &str) -> bool {
        let trimmed = plate.trim();
        if trimmed.is_empty() {
            return false;
        }
        if self.plate.trim().is_empty() || self.plate_auto {
            let changed = self.plate != trimmed || !self.plate_auto;
            self.plate = trimmed.to_string();
            self.plate_auto = true;
            changed
        } else {
            false
        }
    }
}

/// Confidence band governing prefill and checklist coverage.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ConfidenceBand {
    /// `p >= 0.75`: prefilled and eligible for grouping/checklist/XMP.
    High,
    /// `0.60 <= p < 0.75`: suggestion only; does not mark checklist covered.
    Medium,
    /// `p < 0.60`: needs check; does not mark checklist covered.
    Low,
}

impl ConfidenceBand {
    pub fn from_prob(prob: f32) -> Self {
        if prob.is_finite() && prob >= HIGH_CONF {
            ConfidenceBand::High
        } else if prob.is_finite() && prob >= MEDIUM_CONF {
            ConfidenceBand::Medium
        } else {
            ConfidenceBand::Low
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ConfidenceBand::High => "Prefilled",
            ConfidenceBand::Medium => "Suggested",
            ConfidenceBand::Low => "Needs check",
        }
    }
}

/// One candidate from the tagger's top-3 predictions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DealerTagCandidate {
    pub tag: String,
    pub prob: f32,
}

/// Binary flag predictions at the calibrated threshold (0.5).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct DealerTagFlags {
    pub plate_visible: bool,
    pub reflection: bool,
    pub people: bool,
}

/// Stored per-frame prediction/confirmation persisted in `images.dealer_tag`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DealerTag {
    pub tag: String,
    pub prob: f32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub side_prob: Option<f32>,
    #[serde(default)]
    pub flags: DealerTagFlags,
    #[serde(default)]
    pub top3: Vec<DealerTagCandidate>,
    #[serde(default)]
    pub confirmed: bool,
}

impl DealerTag {
    /// Parse a stored JSON blob from `images.dealer_tag`.
    pub fn from_json(raw: Option<&str>) -> Option<Self> {
        let text = raw?.trim();
        if text.is_empty() {
            return None;
        }
        serde_json::from_str(text).ok()
    }

    /// Confidence band of the model probability (ignoring `confirmed`).
    pub fn raw_band(&self) -> ConfidenceBand {
        ConfidenceBand::from_prob(self.prob)
    }

    /// Whether this tag is reliable enough to prefill, group by angle, cover
    /// the checklist, and export XMP keywords.
    pub fn is_covered(&self) -> bool {
        self.confirmed || (self.prob.is_finite() && self.prob >= HIGH_CONF)
    }

    /// Plain photographer-facing state word for the inspector badge.
    pub fn state_label(&self) -> &'static str {
        if self.confirmed {
            "Confirmed"
        } else {
            self.raw_band().label()
        }
    }

    /// `"Driver"` or `"Passenger"` when this tag requires a side and has one.
    pub fn side_role(&self, drive_side: &str) -> Option<&'static str> {
        if !is_side_required(&self.tag) {
            return None;
        }
        map_side_role(self.side.as_deref()?, drive_side)
    }

    /// Human-readable title such as `"Front 3/4 · Driver"` or `"Wheel"`.
    pub fn display_title(&self, drive_side: &str) -> String {
        let base = tag_label(&self.tag);
        match self.side_role(drive_side) {
            Some(role) => format!("{base} · {role}"),
            None => base,
        }
    }

    /// Grouping key `(tag, physical_side)` when covered (confirmed or high-confidence).
    pub fn angle_group_key(&self) -> Option<(&str, Option<&str>)> {
        if !self.is_covered() {
            return None;
        }
        let side = if is_side_required(&self.tag) {
            self.side
                .as_deref()
                .and_then(|s| match s.trim().to_ascii_uppercase().as_str() {
                    "L" => Some("L"),
                    "R" => Some("R"),
                    _ => None,
                })
        } else {
            None
        };
        Some((self.tag.as_str(), side))
    }

    /// Hierarchical XMP keywords for this tag using `drive_side` (`"rhd"` or `"lhd"`).
    /// Includes `Dealer|Flag|Plate Visible` when `flags.plate_visible` is true.
    pub fn xmp_keywords(&self, drive_side: &str) -> Vec<String> {
        let mut out = Vec::new();
        if let Some(meta) = tag_meta(&self.tag) {
            let keyword = if meta.side_required {
                match self
                    .side
                    .as_deref()
                    .and_then(|s| map_side_role(s, drive_side))
                {
                    Some(role) => format!("{} {role}", meta.xmp_keyword),
                    None => meta.xmp_keyword.to_string(),
                }
            } else {
                meta.xmp_keyword.to_string()
            };
            out.push(keyword);
        }
        if self.flags.plate_visible {
            out.push("Dealer|Flag|Plate Visible".to_string());
        }
        out
    }
}

/// One item in the missing-angle dealership checklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistItem {
    pub tag: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub side: Option<String>,
    pub label: String,
    pub covered: bool,
    pub count: usize,
}

/// Album-level missing-angle checklist summary.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChecklistSummary {
    pub done: usize,
    pub total: usize,
    pub items: Vec<ChecklistItem>,
}

/// Compute the dealership shot checklist from an album's tags.
///
/// Only confirmed tags or unconfirmed tags with `prob >= HIGH_CONF` (0.75)
/// mark an angle as covered. Medium and low confidence unconfirmed tags never
/// mark an angle as done.
pub fn checklist<'a>(
    tags: impl IntoIterator<Item = &'a DealerTag>,
    drive_side: &str,
) -> ChecklistSummary {
    let mut counts = vec![0usize; CORE_CHECKLIST.len()];
    for tag in tags {
        if !tag.is_covered() {
            continue;
        }
        let side = if is_side_required(&tag.tag) {
            tag.side.as_deref().map(|s| s.to_ascii_uppercase())
        } else {
            None
        };
        if let Some(pos) = CORE_CHECKLIST
            .iter()
            .position(|(want_tag, want_side)| *want_tag == tag.tag && *want_side == side.as_deref())
        {
            counts[pos] += 1;
        }
    }
    let mut done = 0;
    let items: Vec<ChecklistItem> = CORE_CHECKLIST
        .iter()
        .zip(counts)
        .map(|(&(tag, side), count)| {
            let covered = count > 0;
            if covered {
                done += 1;
            }
            let base = tag_label(tag);
            let label = match side.and_then(|s| map_side_role(s, drive_side)) {
                Some(role) => format!("{base} ({role})"),
                None => base,
            };
            ChecklistItem {
                tag: tag.to_string(),
                side: side.map(str::to_string),
                label,
                covered,
                count,
            }
        })
        .collect();
    ChecklistSummary {
        done,
        total: items.len(),
        items,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(tag: &str, prob: f32, side: Option<&str>, confirmed: bool, plate: bool) -> DealerTag {
        DealerTag {
            tag: tag.into(),
            prob,
            side: side.map(str::to_string),
            side_prob: side.map(|_| 0.9),
            flags: DealerTagFlags {
                plate_visible: plate,
                reflection: false,
                people: false,
            },
            top3: vec![DealerTagCandidate {
                tag: tag.into(),
                prob,
            }],
            confirmed,
        }
    }

    #[test]
    fn bands_and_labels_follow_calibrated_thresholds() {
        assert_eq!(ConfidenceBand::from_prob(0.75), ConfidenceBand::High);
        assert_eq!(ConfidenceBand::from_prob(0.95).label(), "Prefilled");
        assert_eq!(ConfidenceBand::from_prob(0.7499), ConfidenceBand::Medium);
        assert_eq!(ConfidenceBand::from_prob(0.60), ConfidenceBand::Medium);
        assert_eq!(ConfidenceBand::from_prob(0.62).label(), "Suggested");
        assert_eq!(ConfidenceBand::from_prob(0.5999), ConfidenceBand::Low);
        assert_eq!(ConfidenceBand::from_prob(0.20).label(), "Needs check");
        assert_eq!(ConfidenceBand::from_prob(f32::NAN), ConfidenceBand::Low);
    }

    #[test]
    fn side_role_and_xmp_respect_rhd_and_lhd() {
        let right = sample("ext_front34", 0.91, Some("R"), false, true);
        let left = sample("ext_rear34", 0.88, Some("L"), false, false);
        assert_eq!(right.side_role("rhd"), Some("Driver"));
        assert_eq!(right.side_role("lhd"), Some("Passenger"));
        assert_eq!(left.side_role("rhd"), Some("Passenger"));
        assert_eq!(left.side_role("lhd"), Some("Driver"));

        assert_eq!(
            right.xmp_keywords("rhd"),
            vec![
                "Dealer|Exterior|Front 3/4 Driver",
                "Dealer|Flag|Plate Visible"
            ]
        );
        assert_eq!(
            right.xmp_keywords("lhd"),
            vec![
                "Dealer|Exterior|Front 3/4 Passenger",
                "Dealer|Flag|Plate Visible"
            ]
        );

        // Non-side-required tag ignores any stray side.
        let wheel = sample("det_wheel", 0.9, Some("L"), false, false);
        assert_eq!(wheel.side_role("rhd"), None);
        assert_eq!(wheel.xmp_keywords("rhd"), vec!["Dealer|Detail|Wheel"]);
    }

    #[test]
    fn checklist_counts_only_high_confidence_or_confirmed_tags() {
        let high = sample("ext_front", 0.75, None, false, false);
        let med = sample("ext_rear", 0.74, None, false, false);
        let low = sample("det_wheel", 0.40, None, false, false);
        let confirmed_low = sample("int_dash", 0.45, None, true, false);
        let front34_r = sample("ext_front34", 0.90, Some("R"), false, false);
        let tags = [high, med, low, confirmed_low, front34_r];
        let summary = checklist(&tags, "rhd");
        assert_eq!(summary.total, CORE_CHECKLIST.len());
        assert_eq!(summary.done, 3);
        let covered = |tag: &str, side: Option<&str>| {
            summary
                .items
                .iter()
                .find(|i| i.tag == tag && i.side.as_deref() == side)
                .unwrap()
                .covered
        };
        assert!(covered("ext_front", None));
        assert!(covered("int_dash", None));
        assert!(covered("ext_front34", Some("R")));
        assert!(!covered("ext_rear", None));
        assert!(!covered("det_wheel", None));
        assert!(!covered("ext_front34", Some("L")));
        let front34_label = summary
            .items
            .iter()
            .find(|i| i.tag == "ext_front34" && i.side.as_deref() == Some("R"))
            .unwrap()
            .label
            .clone();
        assert_eq!(front34_label, "Front 3/4 (Driver)");
    }

    #[test]
    fn tag_table_has_all_38_unique_ids() {
        let mut seen = std::collections::HashSet::new();
        for meta in TAG_META {
            assert!(seen.insert(meta.id), "duplicate tag {}", meta.id);
            assert!(meta.xmp_keyword.starts_with("Dealer|"));
        }
        assert_eq!(seen.len(), 38);
    }

    #[test]
    fn dealer_car_info_merge_auto_plate_preserves_hand_edits() {
        let mut info = DealerCarInfo::default();
        assert!(info.is_empty());

        // Blank OCR read changes nothing.
        assert!(!info.merge_auto_plate("   "));
        assert!(info.is_empty());
        assert!(!info.plate_auto);

        // First non-empty OCR read fills and marks auto.
        assert!(info.merge_auto_plate(" ABC123 "));
        assert_eq!(info.plate, "ABC123");
        assert!(info.plate_auto);
        assert!(!info.is_empty());

        // Repeating the same auto plate reports no change.
        assert!(!info.merge_auto_plate("ABC123"));

        // Newer OCR read may update an auto-filled plate.
        assert!(info.merge_auto_plate("XYZ789"));
        assert_eq!(info.plate, "XYZ789");
        assert!(info.plate_auto);

        // Hand edit clears plate_auto and locks out automatic overwrites.
        info.plate = "CUSTOM1".into();
        info.plate_auto = false;
        assert!(!info.merge_auto_plate("OCR999"));
        assert_eq!(info.plate, "CUSTOM1");
        assert!(!info.plate_auto);

        // Clearing a hand-edited plate allows auto fill again.
        info.plate.clear();
        assert!(info.merge_auto_plate("NEW123"));
        assert_eq!(info.plate, "NEW123");
        assert!(info.plate_auto);

        // Camel-case serde round-trip tolerates older/partial JSON objects.
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json["plateAuto"], true);
        assert_eq!(json["odometerKm"], "");
        assert_eq!(json["stockNo"], "");
        let partial: DealerCarInfo = serde_json::from_str(r#"{"plate":"MANUAL"}"#).unwrap();
        assert_eq!(partial.plate, "MANUAL");
        assert!(!partial.plate_auto);
        assert!(!partial.is_empty());
    }
}
