//! What the inspector's head says about a frame, in plain words.
//!
//! Port of `frontend/src/lib/inspector.mjs`. The car title and detail come from
//! the facts the review builder already assembled, the camera and date from the
//! frame's own shot rows.

use crate::category::{get_category, Category};
use crate::format::capitalised;
use crate::i18n::{fmt_number, t, tx};
use crate::review::ReviewFrameFacts;
use crate::shot::shot_rows;
use crate::types::{Detection, Frame};
use crate::viewer::af_label;

/// A value that was read, trimmed; blank counts as missing.
fn text(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

/// The car as a title: "#17 Ford Mustang GT", else the make and model, else the
/// plate, else the file name.
pub fn car_title(facts: Option<&ReviewFrameFacts>, file: &str) -> String {
    let number = facts.and_then(|facts| text(facts.number.as_deref()));
    let vehicle = facts.and_then(|facts| text(facts.vehicle.as_deref()));
    match (number, vehicle) {
        (Some(number), Some(vehicle)) => format!("#{number} {vehicle}"),
        (None, Some(vehicle)) => vehicle.to_string(),
        (Some(number), None) => format!("#{number}"),
        (None, None) => facts
            .and_then(|facts| text(facts.plate.as_deref()))
            .unwrap_or(file)
            .to_string(),
    }
}

/// The line under the title: team and plate, whichever were read. The colour
/// has its own swatch and words before it (see [`car_colour`]).
///
/// The plate is shown only beside a vehicle name, as the React inspector always
/// did.
pub fn car_detail(facts: Option<&ReviewFrameFacts>) -> String {
    let Some(facts) = facts else {
        return String::new();
    };
    let shows_plate = facts
        .vehicle
        .as_deref()
        .is_some_and(|vehicle| !vehicle.is_empty());
    let parts = [
        text(facts.team.as_deref()),
        shows_plate.then(|| text(facts.plate.as_deref())).flatten(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    parts.join(" · ")
}

/// The car's colour as the swatch before its words: `None` when no colour was
/// read, so the head shows no square at all.
pub fn car_colour(facts: Option<&ReviewFrameFacts>) -> Option<crate::swatch::Swatch> {
    let mut swatch = crate::swatch::swatch_of(text(facts?.colour.as_deref())?);
    swatch.label = capitalised(&swatch.label);
    Some(swatch)
}

/// "Frame 2 of 5" inside a burst, "Burst 3 of 13" for where the burst sits;
/// empty for a frame on its own.
pub fn position_line(index: i64, size: usize, burst: i64, bursts: i64) -> String {
    let mut parts: Vec<String> = Vec::new();
    if bursts > 0 && burst > 0 {
        parts.push(t(
            "Burst {burst} of {bursts}",
            Some(&[
                ("burst", fmt_number(burst as f64)),
                ("bursts", fmt_number(bursts as f64)),
            ]),
            None,
        ));
    }
    if size > 1 && index >= 0 {
        parts.push(t(
            "frame {index} of {size}",
            Some(&[
                ("index", (index + 1).to_string()),
                ("size", size.to_string()),
            ]),
            None,
        ));
    }
    parts.join(", ")
}

/// The camera line, its settings and the date, from the frame's shot rows.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShotLines {
    pub camera: String,
    pub settings: String,
    pub taken: String,
}

/// The camera line (body, lens, settings) and the date, from the frame's shot rows.
/// A camera's name without the body serial some files append to the model
/// ("Canon EOS R7 358034000852", "E-M5 BEK504808"): a last word of six or more
/// capitals and digits, at least five of them digits. No model's last word is.
pub(crate) fn without_serial(camera: &str) -> String {
    let serial = |word: &str| {
        word.len() >= 6
            && word
                .bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase())
            && word.bytes().filter(u8::is_ascii_digit).count() >= 5
    };
    match camera.rsplit_once(' ') {
        Some((name, tail)) if serial(tail) => name.trim_end().to_string(),
        _ => camera.to_string(),
    }
}

pub fn shot_lines(frame: Option<&Frame>) -> ShotLines {
    let rows = shot_rows(frame);
    let row = |label: &str| {
        rows.iter()
            .find(|row| row.label == label)
            .map(|row| row.value.as_str())
    };
    let body = row("Camera").map(without_serial);
    let camera = [body.as_deref(), row("Lens")]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(" · ");
    let iso = row("ISO").map(|iso| format!("ISO {iso}"));
    let settings = [
        row("Focal length"),
        row("Shutter"),
        row("Aperture"),
        iso.as_deref(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");
    ShotLines {
        camera,
        settings,
        taken: row("Taken").unwrap_or("").to_string(),
    }
}

/// Which rows the inspector's Subjects list shows (`ReviewKind` in React,
/// `Inspector.tsx:19`): portrait albums care about people, car-only albums
/// about vehicles, everything else about whatever was read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ReviewKind {
    Portrait,
    Motorsport,
    MotorsportPeople,
    #[default]
    Mixed,
}

impl ReviewKind {
    /// The id the host stores, as React's `Review.tsx` computes it.
    pub fn id(self) -> &'static str {
        match self {
            ReviewKind::Portrait => "portrait",
            ReviewKind::Motorsport => "motorsport",
            ReviewKind::MotorsportPeople => "motorsport+people",
            ReviewKind::Mixed => "mixed",
        }
    }

    /// The kind a word names; anything else is the mixed list.
    pub fn parse(word: &str) -> ReviewKind {
        match word {
            "portrait" => ReviewKind::Portrait,
            "motorsport" => ReviewKind::Motorsport,
            "motorsport+people" => ReviewKind::MotorsportPeople,
            _ => ReviewKind::Mixed,
        }
    }
}

/// The list kind for a shoot (`Review.tsx:730-734`): the preset's parent
/// group decides, with the vehicles lane and the people lane settling the motorsport words.
pub fn review_kind(parent: &str, vehicles_on: bool, people_on: bool) -> ReviewKind {
    if parent == "portrait" {
        return ReviewKind::Portrait;
    }
    if parent == "motorsport" {
        if !vehicles_on {
            return ReviewKind::Mixed;
        }
        return if people_on {
            ReviewKind::MotorsportPeople
        } else {
            ReviewKind::Motorsport
        };
    }
    ReviewKind::Mixed
}

/// Whether one detection belongs on the Subjects list (`Inspector.tsx:55-61`).
pub fn keeps_at_kind(detection: &Detection, kind: ReviewKind) -> bool {
    match kind {
        ReviewKind::Portrait => {
            let category = get_category(detection);
            category == Category::Person || category == Category::Landmark
        }
        // The boxes overlay draws people too, even on a shoot where people
        // reading is off; the Subjects tab counts what is drawn.
        ReviewKind::Motorsport => {
            let category = get_category(detection);
            category == Category::Vehicle
                || category == Category::Plate
                || category == Category::Person
        }
        ReviewKind::MotorsportPeople | ReviewKind::Mixed => true,
    }
}

/// The detections a kind keeps, in payload order (`filterByKind`).
pub fn filter_by_kind(detections: &[Detection], kind: ReviewKind) -> Vec<Detection> {
    detections
        .iter()
        .filter(|detection| keeps_at_kind(detection, kind))
        .cloned()
        .collect()
}

/// Whether person boxes are in the list only because people are drawn, not
/// read (`Inspector.tsx:114`): the note under the Identify button.
pub fn people_boxes_only(kind: ReviewKind, detections: &[Detection]) -> bool {
    kind == ReviewKind::Motorsport
        && detections
            .iter()
            .any(|detection| get_category(detection) == Category::Person)
}

/// What the car looks like to the local classifier, and how sure it was: only
/// when the facts kept it (the engine sends it only when its make agrees with
/// the read make).
pub fn classifier_line(facts: Option<&ReviewFrameFacts>) -> Option<String> {
    let classifier = facts.and_then(|facts| facts.classifier.as_ref())?;
    let mut line = t(
        "Looks like {car}",
        Some(&[("car", classifier.label.clone())]),
        None,
    );
    if let Some(confidence) = classifier.confidence {
        line.push_str(&format!(" · {}%", (confidence * 100.0).round() as i64));
    }
    Some(line)
}

/// One row of the Photo tab's Details list (`Inspector.tsx:184-192`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DetailRow {
    pub label: String,
    pub value: String,
    /// The row's tooltip: the AF box's own words, else the value itself.
    pub tip: String,
}

/// The Details rows: size, focus, burst and the AF box, then the shot rows
/// the head did not already say (camera, lens and settings stay in the head).
pub fn detail_rows(frame: Option<&Frame>, all_frames: &[Frame]) -> Vec<DetailRow> {
    let Some(frame) = frame else {
        return Vec::new();
    };
    // What is not known has no row, never a made-up value or a dash.
    let mut rows = Vec::new();
    if let (Some(width), Some(height)) = (frame.width, frame.height) {
        rows.push(DetailRow {
            label: tx("Size").to_string(),
            value: format!("{width} × {height}"),
            tip: String::new(),
        });
    }
    if let Some(rating) = frame.rating.filter(|rating| rating.is_finite()) {
        rows.push(DetailRow {
            label: tx("Focus").to_string(),
            value: format!("{rating:.3}"),
            tip: String::new(),
        });
    }
    // The head says where the burst sits ("Burst 3 of 281"); this row says
    // how big it is. A key no other frame shares is a single frame.
    let burst_size = match frame.burst_key {
        None => 1,
        Some(key) => all_frames
            .iter()
            .filter(|other| other.burst_key == Some(key))
            .count()
            .max(1),
    };
    let burst = if burst_size < 2 {
        t("Single photo", None, None)
    } else {
        t("{n} photos", Some(&[("n", burst_size.to_string())]), None)
    };
    rows.push(DetailRow {
        label: tx("Burst").to_string(),
        value: burst,
        tip: String::new(),
    });
    if let Some(af) = af_label(Some(frame)) {
        rows.push(DetailRow {
            label: tx("AF box").to_string(),
            value: af,
            tip: t("Camera's autofocus area", None, None),
        });
    }
    // The head already showed these; the rest (exposure bias, focus distance,
    // file size) belong here.
    const HEAD_LABELS: [&str; 7] = [
        "Camera",
        "Lens",
        "Focal length",
        "Aperture",
        "Shutter",
        "ISO",
        "Taken",
    ];
    for row in shot_rows(Some(frame)) {
        if HEAD_LABELS.contains(&row.label.as_str()) {
            continue;
        }
        rows.push(DetailRow {
            label: row.label.clone(),
            value: row.value.clone(),
            tip: row.value,
        });
    }
    rows
}

/// "Measured" until a person sets the stars, then "By hand".
pub fn star_source(frame: Option<&Frame>) -> String {
    let manual = frame.and_then(|frame| frame.manual_stars);
    t(
        if manual.is_some() {
            "By hand"
        } else {
            "Measured"
        },
        None,
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn facts(
        number: Option<&str>,
        vehicle: Option<&str>,
        plate: Option<&str>,
        team: Option<&str>,
        colour: Option<&str>,
    ) -> ReviewFrameFacts {
        ReviewFrameFacts {
            number: number.map(str::to_string),
            vehicle: vehicle.map(str::to_string),
            plate: plate.map(str::to_string),
            team: team.map(str::to_string),
            colour: colour.map(str::to_string),
            ..ReviewFrameFacts::default()
        }
    }

    #[test]
    fn the_head_names_the_car_by_number_and_make_then_falls_back_to_what_was_read() {
        assert_eq!(
            car_title(
                Some(&facts(
                    Some("17"),
                    Some("Ford Mustang GT"),
                    None,
                    None,
                    None
                )),
                "IMG_1.CR3"
            ),
            "#17 Ford Mustang GT"
        );
        assert_eq!(
            car_title(
                Some(&facts(None, Some("Ford Mustang GT"), None, None, None)),
                "IMG_1.CR3"
            ),
            "Ford Mustang GT"
        );
        assert_eq!(
            car_title(
                Some(&facts(Some("17"), None, None, None, None)),
                "IMG_1.CR3"
            ),
            "#17"
        );
        assert_eq!(
            car_title(
                Some(&facts(None, None, Some("TSM17"), None, None)),
                "IMG_1.CR3"
            ),
            "TSM17"
        );
        assert_eq!(
            car_title(Some(&facts(None, None, None, None, None)), "IMG_1.CR3"),
            "IMG_1.CR3"
        );
    }

    #[test]
    fn the_detail_line_joins_team_and_plate_and_shows_the_plate_only_beside_a_name() {
        assert_eq!(
            car_detail(Some(&facts(
                None,
                Some("Ford Mustang GT"),
                Some("TSM17"),
                Some("Trackside Motorsport"),
                Some("red")
            ))),
            "Trackside Motorsport · TSM17"
        );
        assert_eq!(
            car_colour(Some(&facts(
                None,
                Some("Ford Mustang GT"),
                Some("TSM17"),
                Some("Trackside Motorsport"),
                Some("white, red")
            )))
            .map(|swatch| (swatch.parts.len(), swatch.label)),
            Some((2, "White / red".to_string()))
        );
        assert!(car_colour(Some(&facts(None, None, None, None, None))).is_none());
        assert_eq!(
            car_detail(Some(&facts(
                None,
                None,
                Some("TSM17"),
                Some("Trackside"),
                None
            ))),
            "Trackside"
        );
        assert_eq!(car_detail(Some(&facts(None, None, None, None, None))), "");
    }

    #[test]
    fn the_position_line_says_where_the_frame_is_in_its_burst_and_where_the_burst_is_in_the_album()
    {
        assert_eq!(position_line(0, 5, 1, 13), "Burst 1 of 13, frame 1 of 5");
        assert_eq!(position_line(0, 1, 2, 13), "Burst 2 of 13");
        assert_eq!(position_line(-1, 0, 0, 0), "");
    }

    #[test]
    fn shot_lines_split_the_camera_its_settings_and_the_date() {
        let frame = Frame {
            camera: Some("Canon EOS R7".to_string()),
            lens: Some("EF100-400mm".to_string()),
            focal_length: Some(400.0),
            exposure_time: Some(0.001),
            f_number: Some(5.6),
            iso: Some(400),
            ..Frame::default()
        };
        let lines = shot_lines(Some(&frame));
        assert_eq!(lines.camera, "Canon EOS R7 · EF100-400mm");
        let serial = Frame {
            camera: Some("Canon EOS R7 358034000852".to_string()),
            ..Frame::default()
        };
        assert_eq!(
            shot_lines(Some(&serial)).camera,
            "Canon EOS R7",
            "the body serial is dropped"
        );
        for (camera, name) in [
            ("E-M5 BEK504808", "E-M5"),
            ("X100V 13M01661", "X100V"),
            ("DMC-GH4 XER1510300066", "DMC-GH4"),
            ("NIKON D810 6003812", "NIKON D810"),
            ("PENTAX K-1 Mark II", "PENTAX K-1 Mark II"),
            ("Canon EOS 1100D", "Canon EOS 1100D"),
            ("FinePix S5500", "FinePix S5500"),
        ] {
            assert_eq!(without_serial(camera), name);
        }
        let model = Frame {
            camera: Some("Nikon Z 9".to_string()),
            ..Frame::default()
        };
        assert_eq!(
            shot_lines(Some(&model)).camera,
            "Nikon Z 9",
            "a short number is the model's"
        );
        assert_eq!(lines.settings, "400 mm · 1/1000 s · ƒ/5.6 · ISO 400");
        assert_eq!(lines.taken, "");
        assert_eq!(
            shot_lines(None),
            ShotLines {
                camera: String::new(),
                settings: String::new(),
                taken: String::new(),
            }
        );
    }

    #[test]
    fn stars_say_whether_they_were_measured_or_set_by_hand() {
        assert_eq!(
            star_source(Some(&Frame {
                manual_stars: None,
                ..Frame::default()
            })),
            "Measured"
        );
        assert_eq!(
            star_source(Some(&Frame {
                manual_stars: Some(3),
                ..Frame::default()
            })),
            "By hand"
        );
        assert_eq!(star_source(None), "Measured");
    }

    fn detection(cls: &str) -> Detection {
        Detection {
            cls: Some(cls.to_string()),
            ..Detection::default()
        }
    }

    #[test]
    fn the_kind_follows_the_shoot_parent_and_the_people_switches() {
        assert_eq!(review_kind("portrait", false, true), ReviewKind::Portrait);
        assert_eq!(review_kind("motorsport", false, true), ReviewKind::Mixed);
        assert_eq!(
            review_kind("motorsport", true, false),
            ReviewKind::Motorsport
        );
        assert_eq!(
            review_kind("motorsport", true, true),
            ReviewKind::MotorsportPeople
        );
        assert_eq!(review_kind("event", true, true), ReviewKind::Mixed);
        assert_eq!(
            ReviewKind::parse("motorsport+people").id(),
            "motorsport+people"
        );
        assert_eq!(ReviewKind::parse("nonsense"), ReviewKind::Mixed);
    }

    #[test]
    fn a_portrait_list_shows_people_and_landmarks_a_car_list_vehicles_plates_and_people() {
        let dets = vec![
            detection("car"),
            detection("plate"),
            detection("person"),
            detection("horse"),
        ];
        let kept = |kind: ReviewKind| {
            let filtered = filter_by_kind(&dets, kind);
            filtered.iter().map(|d| d.cls.clone()).collect::<Vec<_>>()
        };
        assert_eq!(kept(ReviewKind::Portrait), vec![Some("person".to_string())]);
        assert_eq!(
            kept(ReviewKind::Motorsport),
            vec![
                Some("car".to_string()),
                Some("plate".to_string()),
                Some("person".to_string())
            ]
        );
        assert_eq!(kept(ReviewKind::Mixed).len(), 4);
        assert_eq!(kept(ReviewKind::MotorsportPeople).len(), 4);
        assert!(people_boxes_only(ReviewKind::Motorsport, &dets));
        assert!(!people_boxes_only(ReviewKind::MotorsportPeople, &dets));
        assert!(!people_boxes_only(
            ReviewKind::Motorsport,
            &[detection("car")]
        ));
    }

    #[test]
    fn the_classifier_line_names_the_label_and_the_percent_only_when_the_facts_kept_it() {
        let mut with = facts(None, None, None, None, None);
        with.classifier = Some(crate::review::ClassifierFacts {
            label: "Ford Falcon FG".to_string(),
            confidence: Some(0.914),
        });
        assert_eq!(
            classifier_line(Some(&with)).as_deref(),
            Some("Looks like Ford Falcon FG · 91%")
        );
        with.classifier.as_mut().unwrap().confidence = None;
        assert_eq!(
            classifier_line(Some(&with)).as_deref(),
            Some("Looks like Ford Falcon FG")
        );
        assert_eq!(
            classifier_line(Some(&facts(None, None, None, None, None))),
            None
        );
        assert_eq!(classifier_line(None), None);
    }

    #[test]
    fn the_details_rows_start_with_size_focus_and_burst_then_the_rest_of_the_shot() {
        let frame = Frame {
            width: Some(6000),
            height: Some(4000),
            rating: Some(0.5),
            burst_key: Some(0),
            camera: Some("Canon EOS R7".to_string()),
            file_size: Some(24_300_000),
            ..Frame::default()
        };
        let alone = Frame {
            burst_key: Some(9),
            ..Frame::default()
        };
        let rows = detail_rows(Some(&frame), &[alone]);
        assert_eq!(rows[0].label, "Size");
        assert_eq!(rows[0].value, "6000 × 4000");
        assert_eq!(rows[1].value, "0.500");
        // A burst key no other frame shares is a single frame.
        assert_eq!(rows[2].value, "Single photo");
        assert!(rows.iter().any(|row| row.label == "File size"));
        assert!(!rows.iter().any(|row| row.label == "Camera"));
        let rows = detail_rows(Some(&frame), &[frame.clone(), frame.clone()]);
        assert_eq!(rows[2].value, "2 photos");
        let bare = detail_rows(Some(&Frame::default()), &[]);
        assert_eq!(
            bare[0].value, "Single photo",
            "nothing is said of what is not known"
        );
        assert!(bare.iter().all(|row| row.value != "—"));
        assert!(detail_rows(None, &[]).is_empty());
    }
}
