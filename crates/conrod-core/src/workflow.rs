//! Declarative per-shoot workflow specification.
//!
//! One table decides what stages a scan runs, whether subject detection runs,
//! which sharpness model judges frames, how angles/plates are handled, what
//! album-level metadata shape applies, which summary counters ("Found") matter,
//! and which wall layout represents the album.

use serde::{Deserialize, Serialize};

use crate::profile::{GroupUnit, Lanes, Overrides, ShootPreset};
use crate::progress::{IDENTIFY_DECISION, IDENTIFY_OCR, IDENTIFY_VISION, READ_PLATES, TAG_ANGLES};
use crate::settings::{Settings, WORKFLOW_CULL};

/// One ordered stage of a scan workflow.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum StageId {
    #[serde(rename = "read")]
    Read,
    #[serde(rename = "detect")]
    Detect,
    #[serde(rename = "sharpness")]
    Sharpness,
    #[serde(rename = "tag_angles")]
    TagAngles,
    #[serde(rename = "read_plates")]
    ReadPlates,
    #[serde(rename = "group")]
    Group,
    #[serde(rename = "pick")]
    Pick,
    #[serde(rename = "identify:ocr")]
    IdentifyOcr,
    #[serde(rename = "identify:decision")]
    IdentifyDecision,
    #[serde(rename = "identify:vision")]
    IdentifyVision,
}

impl StageId {
    pub fn as_str(&self) -> &'static str {
        match self {
            StageId::Read => "read",
            StageId::Detect => "detect",
            StageId::Sharpness => "sharpness",
            StageId::TagAngles => TAG_ANGLES,
            StageId::ReadPlates => READ_PLATES,
            StageId::Group => "group",
            StageId::Pick => "pick",
            StageId::IdentifyOcr => IDENTIFY_OCR,
            StageId::IdentifyDecision => IDENTIFY_DECISION,
            StageId::IdentifyVision => IDENTIFY_VISION,
        }
    }

    #[allow(clippy::should_implement_trait)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "read" => Some(StageId::Read),
            "detect" => Some(StageId::Detect),
            "sharpness" => Some(StageId::Sharpness),
            TAG_ANGLES => Some(StageId::TagAngles),
            READ_PLATES => Some(StageId::ReadPlates),
            "group" => Some(StageId::Group),
            "pick" => Some(StageId::Pick),
            IDENTIFY_OCR => Some(StageId::IdentifyOcr),
            IDENTIFY_DECISION => Some(StageId::IdentifyDecision),
            IDENTIFY_VISION => Some(StageId::IdentifyVision),
            _ => None,
        }
    }

    /// Plain photographer-facing stage label.
    pub fn label(&self) -> &'static str {
        match self {
            StageId::Read => "Read",
            StageId::Detect => "Detect",
            StageId::Sharpness => "Sharpness",
            StageId::TagAngles => "Tagging angles & sides",
            StageId::ReadPlates => "Reading plates",
            StageId::Group => "Group",
            StageId::Pick => "Pick",
            StageId::IdentifyOcr => "Identify · OCR",
            StageId::IdentifyDecision => "Identify · Decision",
            StageId::IdentifyVision => "Identify · Vision",
        }
    }

    /// True for stages backed by an experimental model.
    pub fn experimental(&self) -> bool {
        matches!(self, StageId::TagAngles)
    }
}

/// Whether the scan loads and runs the YOLO subject detector.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DetectMode {
    /// Subjectless workflow: never load or run the YOLO detector.
    None,
    /// Standard subject detection using the preset policy classes.
    Subjects,
}

/// How sharpness is measured for frames in this workflow.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SharpnessMode {
    /// Existing motorsport/sport/portrait subject-box sharpness.
    SubjectFocused,
    /// Subjectless shallow-DOF-safe frame + focal-tile + edge-blur + AF-box sharpness.
    FrameFocal,
}

/// Optional shot-angle tagger stage configuration.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode")]
pub enum ShotTaggerMode {
    None,
    DealershipAngles { experimental: bool },
}

/// Where registration-plate OCR reads from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PlateMode {
    None,
    /// Per-subject plate OCR on detected vehicle boxes.
    FromSubjects,
    /// Plate OCR on full frames flagged `plate_visible` by the shot tagger.
    FromFlaggedFrames,
}

/// Shape of album-level subject metadata.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlbumInfoKind {
    None,
    /// Album represents one car: plate, odometer, make/model/year, stock #, notes.
    SingleVehicle,
}

/// Summary counter kinds displayed in the scan/progress "Found" strip.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FoundKind {
    Vehicles,
    People,
    Soft,
    Bursts,
    AngleGroups,
    Keepers,
    Numbers,
    Plates,
    TaggedAngles,
    NeedsCheck,
    PlatesVisible,
}

impl FoundKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            FoundKind::Vehicles => "vehicles",
            FoundKind::People => "people",
            FoundKind::Soft => "soft",
            FoundKind::Bursts => "bursts",
            FoundKind::AngleGroups => "angle_groups",
            FoundKind::Keepers => "keepers",
            FoundKind::Numbers => "numbers",
            FoundKind::Plates => "plates",
            FoundKind::TaggedAngles => "tagged_angles",
            FoundKind::NeedsCheck => "needs_check",
            FoundKind::PlatesVisible => "plates_visible",
        }
    }

    pub fn label(&self) -> &'static str {
        match self {
            FoundKind::Vehicles => "Vehicles",
            FoundKind::People => "People",
            FoundKind::Soft => "Soft",
            FoundKind::Bursts => "Bursts",
            FoundKind::AngleGroups => "Angle groups",
            FoundKind::Keepers => "Keepers",
            FoundKind::Numbers => "Numbers",
            FoundKind::Plates => "Plates",
            FoundKind::TaggedAngles => "Tagged angles",
            FoundKind::NeedsCheck => "Needs check",
            FoundKind::PlatesVisible => "Plates visible",
        }
    }
}

/// Primary wall layout used to display frames in review.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WallMode {
    Subjects,
    DealershipAngles,
    Frames,
}

/// Single source of truth describing how a shoot preset scans, tags, groups,
/// summarises, and displays an album.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowSpec {
    pub id: String,
    pub stages: Vec<StageId>,
    pub detect: DetectMode,
    pub sharpness: SharpnessMode,
    pub shot_tagger: ShotTaggerMode,
    pub plates: PlateMode,
    pub grouping: GroupUnit,
    pub album_info: AlbumInfoKind,
    pub found_kinds: Vec<FoundKind>,
    pub wall_mode: WallMode,
}

impl WorkflowSpec {
    /// Resolve the declarative workflow for `preset` and `settings`.
    pub fn for_preset(preset: ShootPreset, settings: &Settings) -> WorkflowSpec {
        match preset {
            ShootPreset::AutoDealer => {
                let tagger_on = settings.use_dealer_tagger;
                let stages = if tagger_on {
                    vec![
                        StageId::Read,
                        StageId::Sharpness,
                        StageId::TagAngles,
                        StageId::ReadPlates,
                        StageId::Group,
                        StageId::Pick,
                    ]
                } else {
                    vec![
                        StageId::Read,
                        StageId::Sharpness,
                        StageId::Group,
                        StageId::Pick,
                    ]
                };
                let (shot_tagger, plates) = if tagger_on {
                    (
                        ShotTaggerMode::DealershipAngles { experimental: true },
                        PlateMode::FromFlaggedFrames,
                    )
                } else {
                    (ShotTaggerMode::None, PlateMode::None)
                };
                WorkflowSpec {
                    id: "dealership".into(),
                    stages,
                    detect: DetectMode::None,
                    sharpness: SharpnessMode::FrameFocal,
                    shot_tagger,
                    plates,
                    grouping: GroupUnit::PerAngle,
                    album_info: AlbumInfoKind::SingleVehicle,
                    found_kinds: vec![
                        FoundKind::TaggedAngles,
                        FoundKind::NeedsCheck,
                        FoundKind::Soft,
                        FoundKind::AngleGroups,
                        FoundKind::Keepers,
                        FoundKind::PlatesVisible,
                    ],
                    wall_mode: WallMode::DealershipAngles,
                }
            }
            other => {
                let policy = other.policy();
                let lanes = Lanes::resolve_with(
                    other,
                    &Overrides::from_map(&settings.overrides),
                    &Overrides::from_map(&settings.user_defaults),
                );
                let include_identify = settings.workflow() != WORKFLOW_CULL;
                let stages = if include_identify {
                    vec![
                        StageId::Read,
                        StageId::Detect,
                        StageId::Sharpness,
                        StageId::IdentifyOcr,
                        StageId::IdentifyDecision,
                        StageId::IdentifyVision,
                        StageId::Group,
                        StageId::Pick,
                    ]
                } else {
                    vec![
                        StageId::Read,
                        StageId::Detect,
                        StageId::Sharpness,
                        StageId::Group,
                        StageId::Pick,
                    ]
                };
                let plates = if include_identify && lanes.plates {
                    PlateMode::FromSubjects
                } else {
                    PlateMode::None
                };
                WorkflowSpec {
                    id: "subjects".into(),
                    stages,
                    detect: DetectMode::Subjects,
                    sharpness: SharpnessMode::SubjectFocused,
                    shot_tagger: ShotTaggerMode::None,
                    plates,
                    grouping: policy.group,
                    album_info: AlbumInfoKind::None,
                    found_kinds: vec![
                        FoundKind::Vehicles,
                        FoundKind::People,
                        FoundKind::Soft,
                        FoundKind::Bursts,
                        FoundKind::Keepers,
                        FoundKind::Numbers,
                        FoundKind::Plates,
                    ],
                    wall_mode: WallMode::Subjects,
                }
            }
        }
    }

    pub fn has_stage(&self, stage: StageId) -> bool {
        self.stages.contains(&stage)
    }

    pub fn runs_detect(&self) -> bool {
        self.detect == DetectMode::Subjects && self.has_stage(StageId::Detect)
    }

    pub fn runs_identify(&self) -> bool {
        self.has_stage(StageId::IdentifyOcr)
            || self.has_stage(StageId::IdentifyDecision)
            || self.has_stage(StageId::IdentifyVision)
    }

    pub fn runs_shot_tagger(&self) -> bool {
        self.shot_tagger != ShotTaggerMode::None && self.has_stage(StageId::TagAngles)
    }

    pub fn runs_frame_plates(&self) -> bool {
        self.plates == PlateMode::FromFlaggedFrames && self.has_stage(StageId::ReadPlates)
    }

    pub fn uses_frame_focal_sharpness(&self) -> bool {
        self.sharpness == SharpnessMode::FrameFocal
    }

    pub fn is_single_vehicle(&self) -> bool {
        self.album_info == AlbumInfoKind::SingleVehicle
    }

    pub fn stage_ids(&self) -> Vec<&'static str> {
        self.stages.iter().map(StageId::as_str).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::{WORKFLOW_BOTH, WORKFLOW_CULL, WORKFLOW_IDENTIFY};

    #[test]
    fn stage_id_round_trips_and_marks_experimental_tagger() {
        let all = [
            StageId::Read,
            StageId::Detect,
            StageId::Sharpness,
            StageId::TagAngles,
            StageId::ReadPlates,
            StageId::Group,
            StageId::Pick,
            StageId::IdentifyOcr,
            StageId::IdentifyDecision,
            StageId::IdentifyVision,
        ];
        for stage in all {
            assert_eq!(StageId::from_str(stage.as_str()), Some(stage));
            let json = serde_json::to_value(stage).unwrap();
            assert_eq!(json.as_str(), Some(stage.as_str()));
            assert_eq!(serde_json::from_value::<StageId>(json).unwrap(), stage);
            assert!(!stage.label().is_empty());
            assert_eq!(stage.experimental(), stage == StageId::TagAngles);
        }
        assert_eq!(StageId::from_str("nope"), None);
        assert_eq!(StageId::TagAngles.label(), "Tagging angles & sides");
        assert_eq!(StageId::ReadPlates.label(), "Reading plates");
    }

    #[test]
    fn dealership_workflow_is_subjectless_single_vehicle_and_experimental() {
        let settings = Settings::default();
        assert!(settings.use_dealer_tagger);
        let wf = ShootPreset::AutoDealer.workflow(&settings);
        assert_eq!(wf.id, "dealership");
        assert_eq!(
            wf.stage_ids(),
            [
                "read",
                "sharpness",
                "tag_angles",
                "read_plates",
                "group",
                "pick"
            ]
        );
        assert_eq!(wf.detect, DetectMode::None);
        assert_eq!(wf.sharpness, SharpnessMode::FrameFocal);
        assert_eq!(
            wf.shot_tagger,
            ShotTaggerMode::DealershipAngles { experimental: true }
        );
        assert_eq!(wf.plates, PlateMode::FromFlaggedFrames);
        assert_eq!(wf.grouping, GroupUnit::PerAngle);
        assert_eq!(wf.album_info, AlbumInfoKind::SingleVehicle);
        assert_eq!(wf.wall_mode, WallMode::DealershipAngles);
        assert_eq!(
            wf.found_kinds,
            [
                FoundKind::TaggedAngles,
                FoundKind::NeedsCheck,
                FoundKind::Soft,
                FoundKind::AngleGroups,
                FoundKind::Keepers,
                FoundKind::PlatesVisible,
            ]
        );
        assert!(!wf.runs_detect());
        assert!(!wf.runs_identify());
        assert!(wf.runs_shot_tagger());
        assert!(wf.runs_frame_plates());
        assert!(wf.uses_frame_focal_sharpness());
        assert!(wf.is_single_vehicle());
        assert!(!wf.has_stage(StageId::Detect));
        assert!(!wf.has_stage(StageId::IdentifyOcr));
        assert!(!wf.has_stage(StageId::IdentifyDecision));
        assert!(!wf.has_stage(StageId::IdentifyVision));

        // Even under workflow_mode = "cull", dealership keeps its core tagging + plate stages.
        let cull = Settings {
            workflow_mode: WORKFLOW_CULL.into(),
            ..Settings::default()
        };
        let wf_cull = ShootPreset::AutoDealer.workflow(&cull);
        assert!(wf_cull.runs_shot_tagger());
        assert!(wf_cull.runs_frame_plates());

        // Switching use_dealer_tagger off drops TagAngles and ReadPlates.
        let tagger_off = Settings {
            use_dealer_tagger: false,
            ..Settings::default()
        };
        let wf_off = ShootPreset::AutoDealer.workflow(&tagger_off);
        assert_eq!(wf_off.stage_ids(), ["read", "sharpness", "group", "pick"]);
        assert_eq!(wf_off.shot_tagger, ShotTaggerMode::None);
        assert_eq!(wf_off.plates, PlateMode::None);
        assert!(!wf_off.runs_shot_tagger());
        assert!(!wf_off.runs_frame_plates());
        assert!(!wf_off.runs_detect());
        assert!(wf_off.uses_frame_focal_sharpness());
        assert!(wf_off.is_single_vehicle());
    }

    #[test]
    fn subject_workflows_preserve_existing_behavior() {
        let settings = Settings {
            workflow_mode: WORKFLOW_BOTH.into(),
            ..Settings::default()
        };
        let ms = ShootPreset::Motorsport.workflow(&settings);
        assert_eq!(ms.id, "subjects");
        assert_eq!(
            ms.stage_ids(),
            [
                "read",
                "detect",
                "sharpness",
                "identify:ocr",
                "identify:decision",
                "identify:vision",
                "group",
                "pick",
            ]
        );
        assert_eq!(ms.stage_ids(), crate::progress::STAGES.map(|(id, _)| id));
        assert_eq!(ms.detect, DetectMode::Subjects);
        assert_eq!(ms.sharpness, SharpnessMode::SubjectFocused);
        assert_eq!(ms.shot_tagger, ShotTaggerMode::None);
        assert_eq!(ms.plates, PlateMode::None);
        assert_eq!(ms.grouping, GroupUnit::Moment);
        assert_eq!(ms.album_info, AlbumInfoKind::None);
        assert_eq!(ms.wall_mode, WallMode::Subjects);
        assert!(ms.runs_detect());
        assert!(ms.runs_identify());
        assert!(!ms.runs_shot_tagger());
        assert!(!ms.runs_frame_plates());
        assert!(!ms.uses_frame_focal_sharpness());
        assert!(!ms.is_single_vehicle());
        assert_eq!(
            ms.found_kinds,
            [
                FoundKind::Vehicles,
                FoundKind::People,
                FoundKind::Soft,
                FoundKind::Bursts,
                FoundKind::Keepers,
                FoundKind::Numbers,
                FoundKind::Plates,
            ]
        );

        let meet = ShootPreset::MotorsportMeet.workflow(&settings);
        assert_eq!(meet.id, "subjects");
        assert_eq!(meet.plates, PlateMode::FromSubjects);
        assert!(meet.runs_detect());
        assert!(meet.runs_identify());
        assert!(!meet.is_single_vehicle());

        let portrait = ShootPreset::Portrait.workflow(&settings);
        assert_eq!(portrait.id, "subjects");
        assert_eq!(portrait.plates, PlateMode::None);
        assert_eq!(portrait.sharpness, SharpnessMode::SubjectFocused);
        assert_eq!(portrait.wall_mode, WallMode::Subjects);
        assert!(portrait.runs_detect());
        assert!(portrait.runs_identify());

        // workflow_mode = "cull" skips identify stages and disables FromSubjects plate OCR.
        let cull = Settings {
            workflow_mode: WORKFLOW_CULL.into(),
            ..Settings::default()
        };
        let meet_cull = ShootPreset::MotorsportMeet.workflow(&cull);
        assert_eq!(
            meet_cull.stage_ids(),
            ["read", "detect", "sharpness", "group", "pick"]
        );
        assert_eq!(meet_cull.plates, PlateMode::None);
        assert!(meet_cull.runs_detect());
        assert!(!meet_cull.runs_identify());

        // workflow_mode = "identify" keeps all subject stages including plates.
        let identify = Settings {
            workflow_mode: WORKFLOW_IDENTIFY.into(),
            ..Settings::default()
        };
        let meet_id = ShootPreset::MotorsportMeet.workflow(&identify);
        assert_eq!(meet_id.plates, PlateMode::FromSubjects);
        assert!(meet_id.runs_identify());

        // Album lane overrides control subject plate mode.
        let mut no_plates = settings.clone();
        no_plates
            .overrides
            .insert("plates".into(), serde_json::Value::Bool(false));
        assert_eq!(
            ShootPreset::MotorsportMeet.workflow(&no_plates).plates,
            PlateMode::None
        );
        let mut force_plates = settings.clone();
        force_plates
            .overrides
            .insert("plates".into(), serde_json::Value::Bool(true));
        assert_eq!(
            ShootPreset::Motorsport.workflow(&force_plates).plates,
            PlateMode::FromSubjects
        );
    }

    #[test]
    fn workflow_spec_round_trips_through_owned_json() {
        let settings = Settings::default();
        for preset in [ShootPreset::AutoDealer, ShootPreset::MotorsportMeet] {
            let wf = preset.workflow(&settings);
            let encoded = serde_json::to_string(&wf).unwrap();
            let decoded: WorkflowSpec = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, wf);
        }
    }

    #[test]
    fn found_kind_strings_and_labels_are_unique_and_non_empty() {
        let kinds = [
            FoundKind::Vehicles,
            FoundKind::People,
            FoundKind::Soft,
            FoundKind::Bursts,
            FoundKind::AngleGroups,
            FoundKind::Keepers,
            FoundKind::Numbers,
            FoundKind::Plates,
            FoundKind::TaggedAngles,
            FoundKind::NeedsCheck,
            FoundKind::PlatesVisible,
        ];
        let mut seen = std::collections::HashSet::new();
        for kind in kinds {
            assert!(seen.insert(kind.as_str()), "duplicate {}", kind.as_str());
            assert!(!kind.label().is_empty());
        }
    }
}
