//! What the inspector's head says about a frame, in plain words.
//!
//! Port of `frontend/src/lib/inspector.mjs`. The car title and detail come from
//! the facts the review builder already assembled, the camera and date from the
//! frame's own shot rows.

use crate::i18n::{fmt_number, t};
use crate::review::ReviewFrameFacts;
use crate::shot::shot_rows;
use crate::types::Frame;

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

/// The line under the title: team, colour and plate, whichever were read.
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
        text(facts.colour.as_deref()),
        shows_plate.then(|| text(facts.plate.as_deref())).flatten(),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>();
    parts.join(" · ")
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
pub fn shot_lines(frame: Option<&Frame>) -> ShotLines {
    let rows = shot_rows(frame);
    let row = |label: &str| {
        rows.iter()
            .find(|row| row.label == label)
            .map(|row| row.value.as_str())
    };
    let camera = [row("Camera"), row("Lens")]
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
    fn the_detail_line_joins_team_colour_and_plate_and_shows_the_plate_only_beside_a_name() {
        assert_eq!(
            car_detail(Some(&facts(
                None,
                Some("Ford Mustang GT"),
                Some("TSM17"),
                Some("Trackside Motorsport"),
                Some("red")
            ))),
            "Trackside Motorsport · red · TSM17"
        );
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
}
