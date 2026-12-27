//! The Rust engine's user-visible English, translated through the same catalogs
//! as the rest of the interface.
//!
//! The engine sends task labels, details, errors, start-up steps and helper
//! messages as plain English. The UI prints them verbatim, so every one that a
//! photographer can see goes through [`engine_text`] before rendering.
//!
//! Lookup order:
//!   1. an exact phrase (the catalog key is the English text);
//!   2. an ordered list of patterns for strings with a value or a tail, such as
//!      "Skipped {path}", a count, or "bad.cr3: unsupported RAW";
//!   3. unchanged text. Unknown never becomes blank.
//!
//! English is the source. For locale `en` a phrase comes back as it was given,
//! but for the few patterns that say in the interface's words what the engine
//! says in its own ("frames" are photos, "passes" are bursts).
//!
//! Port of `frontend/src/lib/engineText.mjs`.

use std::sync::OnceLock;

use regex::{Captures, Regex};

use crate::i18n::{fmt_number, t, tn};

/// Fixed engine phrases, each translated when it is asked for, not at import.
const EXACT: &[&str] = &[
    // Worker limits.
    "One at a time: detector sessions share one graphics context on this system.",
    // Task-hub labels.
    "Finding photos",
    "Reading capture times",
    "Loading the detector",
    "Judging moments",
    "Grouping bursts",
    "Picking keepers",
    "Applying stars and picks",
    "Saving scan result",
    "Opening library",
    "Indexing album",
    "Identifying album",
    "Grouping album",
    "Removing album from library",
    "Resetting identifications",
    "Resetting ratings",
    "Resetting detections",
    "Resetting album",
    "Resetting library",
    "Clearing cache",
    "Updating Greycard",
    "Showing finished bursts",
    "Scoring taste",
    "Measuring",
    "Loading preview",
    "Identification",
    "moments",
    "Starting the queued album",
    "Saving scan status",
    "Saving settings",
    "Checking scan result",
    "Scanning",
    "Identifying",
    "Writing XMP",
    "Installing models",
    "Benchmarking models",
    "Scan stopped",
    "Stopping scan...",
    "Album added to the scan queue",
    // Fixed task details and errors.
    "Grouping similar vehicles",
    "Sorting vehicles into cars",
    "No subjects need identification",
    "No keepers need identification",
    "No type suggestion: the decision model gave no opinion",
    "Worker stopped unexpectedly; this operation can be retried",
    // The decision model's own lines (DeciderLane and the setup card).
    "Ready.",
    "Turned off in Settings.",
    "The decision model runtime is not installed.",
    "Ready (developer override).",
    "The decision model failed.",
    "Answering questions.",
    "Loading the decision model onto the GPU.",
    "No graphics card was found for the decision model.",
    "Installing the decision model.",
    "Not installed yet.",
    "The decision model is turned off.",
    "The decision model files are missing.",
    // Splash: start-up steps and their details.
    "Opening your library",
    "Checking for unfinished scans",
    "Checking models",
    "Looking for ExifTool",
    "Checking the graphics card",
    "Ready",
    "No albums yet",
    "Nothing to resume",
    "Unfinished scans ready to resume",
    "Starting the download in the background",
    "ExifTool found",
    "Bundled with Conrod",
    "Using the copy already installed",
    "ExifTool is missing",
    "Downloading it in the background",
    "No dedicated graphics card found",
    // Setup: model rows and reader packs.
    "Running on this PC (built-in).",
    "On this PC (built-in).",
    "On this PC (runtime installs automatically when enabled).",
    "Not available yet: no pinned source to download it from.",
    "Opt-in sharpness tiebreak",
    "Not trained yet.",
    "Running on this PC.",
    "On this PC.",
    "Spotter 2B (built-in)",
    "Vision model (built-in)",
    "Detector",
    "Similarity",
    "Plates",
    "Text (OCR)",
    "Roundel (race numbers)",
    "ExifTool",
    "Quality",
    "Cars and bikes",
    "Nothing to install",
    "The built-in general model cannot be removed.",
    // Reading failures and the vision server.
    "The built-in vision server start was cancelled.",
    "Built-in vision server timed out while loading Qwen3-VL onto the GPU.",
    "unsupported RAW",
    "file is not readable",
    "no preview in this file",
    "could not be read",
];

/// Reasons that follow a file name, the only part of "<file>: <reason>" we
/// translate.
const REASONS: &[&str] = &[
    "unsupported RAW",
    "file is not readable",
    "no preview in this file",
    "could not be read",
];

fn exact(text: &str) -> Option<String> {
    EXACT.contains(&text).then(|| t(text, None, None))
}

fn reason(text: &str) -> Option<String> {
    REASONS.contains(&text).then(|| t(text, None, None))
}

/// Translate `text`, filling `{name}` placeholders.
fn tv(text: &str, pairs: &[(&str, String)]) -> String {
    t(text, Some(pairs), None)
}

fn count(value: &str) -> f64 {
    value.parse::<f64>().unwrap_or(0.0)
}

/// `String(Number(raw))`: a count with no grouping and no trailing `.0`.
fn num(value: f64) -> String {
    if value.fract() == 0.0 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

fn same(value: &str) -> String {
    num(count(value))
}

type Rule = (&'static str, fn(&Captures<'_>) -> Option<String>);

/// Patterns for engine text with a value or a tail. Order matters: the more
/// specific shape comes first. A rule returns a string, or `None` to try the
/// next.
const RULES: &[Rule] = &[
    // Start-up counts and model download states.
    (r"^All (.+) are on disk$", |c| {
        Some(tv(
            "All {models} are on disk",
            &[("models", c[1].to_string())],
        ))
    }),
    (r"^([0-9]+) models? needs? downloading$", |c| {
        Some(tn(
            "{n} model needs downloading",
            "{n} models need downloading",
            count(&c[1]),
            Some(&[("n", same(&c[1]))]),
            None,
        ))
    }),
    (r"^([0-9]+) albums?$", |c| {
        Some(tn(
            "{n} album",
            "{n} albums",
            count(&c[1]),
            Some(&[("n", same(&c[1]))]),
            None,
        ))
    }),
    (r"^([0-9]+) bursts$", |c| {
        if count(&c[1]) == 1.0 {
            None
        } else {
            Some(tn(
                "{n} burst",
                "{n} bursts",
                count(&c[1]),
                Some(&[("n", same(&c[1]))]),
                None,
            ))
        }
    }),
    (r"^Not downloaded yet \((.+) GB\)\.$", |c| {
        Some(tv(
            "Not downloaded yet ({size} GB).",
            &[("size", c[1].to_string())],
        ))
    }),
    (
        r"^(.+) is not available yet: no pinned source to download it from\.$",
        |c| {
            Some(tv(
                "{name} is not available yet: no pinned source to download it from.",
                &[("name", c[1].to_string())],
            ))
        },
    ),
    (
        r"^(.+) is not available yet: its checksum is not pinned, so there is nothing trustworthy to download\.$",
        |c| {
            Some(tv(
            "{name} is not available yet: its checksum is not pinned, so there is nothing trustworthy to download.",
            &[("name", c[1].to_string())],
        ))
        },
    ),
    // Values in a fixed sentence.
    (r"^Skipped (.+)$", |c| {
        Some(tv("Skipped {path}", &[("path", c[1].to_string())]))
    }),
    (r"^Not enough video memory: (.+) free, needs (.+)\.$", |c| {
        Some(tv(
            "Not enough video memory: {free} free, needs {needs}.",
            &[("free", c[1].to_string()), ("needs", c[2].to_string())],
        ))
    }),
    (r"^Importing (.+) of (.+)$", |c| {
        Some(tv(
            "Importing {n} of {m}",
            &[("n", c[1].to_string()), ("m", c[2].to_string())],
        ))
    }),
    (r"^Installing decision model: (.+)$", |c| {
        Some(tv(
            "Installing decision model: {name}",
            &[("name", c[1].to_string())],
        ))
    }),
    (r"^Installing (.+)$", |c| {
        Some(tv("Installing {name}", &[("name", c[1].to_string())]))
    }),
    (r"^Identify: (.+)$", |c| {
        Some(tv(
            "Identify: {reason}",
            &[("reason", engine_text(Some(&c[1])))],
        ))
    }),
    (r"^Moments skipped: (.+)$", |c| {
        Some(tv("Moments skipped: {why}", &[("why", c[1].to_string())]))
    }),
    (r"^No type suggestion: the model named (.+)$", |c| {
        Some(tv(
            "No type suggestion: the model named {choice}",
            &[("choice", c[1].to_string())],
        ))
    }),
    (r"^No type suggestion: (.+) has no preset$", |c| {
        Some(tv(
            "No type suggestion: {choice} has no preset",
            &[("choice", c[1].to_string())],
        ))
    }),
    (r"^Judging moments with the (.+) backend$", |c| {
        Some(tv(
            "Judging moments with the {backend} backend",
            &[("backend", c[1].to_string())],
        ))
    }),
    (r"^Comparing bursts ([0-9]+)/([0-9]+)$", |c| {
        Some(tv(
            "Comparing bursts {index}/{total}",
            &[("index", c[1].to_string()), ("total", c[2].to_string())],
        ))
    }),
    (r"^Suggested shoot type: (.+) \(([0-9]+)% sure\)$", |c| {
        Some(tv(
            "Suggested shoot type: {name} ({percent}% sure)",
            &[("name", c[1].to_string()), ("percent", c[2].to_string())],
        ))
    }),
    (r"^(.+) · album ([0-9]+)$", |c| {
        Some(tv(
            "{kind} · album {album}",
            &[
                ("kind", engine_text(Some(&c[1]))),
                ("album", c[2].to_string()),
            ],
        ))
    }),
    (r"^Culling \((.+), (.+)\)$", |c| {
        Some(tv(
            "Culling ({profile}, {device})",
            &[("profile", c[1].to_string()), ("device", c[2].to_string())],
        ))
    }),
    (r"^(.+) · photo ([0-9]+)/([0-9]+)$", |c| {
        Some(tv(
            "{label} · photo {index}/{total}",
            &[
                ("label", c[1].to_string()),
                ("index", c[2].to_string()),
                ("total", c[3].to_string()),
            ],
        ))
    }),
    // Phrases the interface has its own words for.
    (r"^Writing metadata$", |_| Some(t("Exporting", None, None))),
    (r"^([0-9]+) of [0-9]+ files written$", |c| {
        Some(tn(
            "{n} file written",
            "{n} files written",
            count(&c[1]),
            Some(&[("n", fmt_number(count(&c[1])))]),
            None,
        ))
    }),
    (r"^This album already has a background operation$", |_| {
        Some(t(
            "Something else still runs on this album. Try again when it is done",
            None,
            None,
        ))
    }),
    (
        r"^Finish or stop scanning this album before writing metadata$",
        |_| Some(t("Finish or stop the scan of this album first", None, None)),
    ),
    (r"^Clearing automatic culls$", |_| {
        Some(t("Taking back Conrod's rejects", None, None))
    }),
    (r"^Waiting for the cull lane$", |_| {
        Some(t("Waiting for the scan", None, None))
    }),
    (r"^Finding re-shot frames$", |_| {
        Some(t("Finding photos taken twice", None, None))
    }),
    (r"^Every frame already has a subject$", |_| {
        Some(t("Every photo already has a subject", None, None))
    }),
    (r"^No scanned frames to look at again$", |_| {
        Some(t("No photos to look at again", None, None))
    }),
    // Counts in a fixed sentence.
    (r"^Removed ([0-9]+) files$", |c| {
        Some(tv("Removed {n} files", &[("n", same(&c[1]))]))
    }),
    (r"^Reading ([0-9]+) photos$", |c| {
        Some(tv("Reading {n} photos", &[("n", same(&c[1]))]))
    }),
    (r"^Re-measuring ([0-9]+) subjects$", |c| {
        Some(tv("Re-measuring {n} subjects", &[("n", same(&c[1]))]))
    }),
    (r"^Looking at ([0-9]+) frames again for subjects$", |c| {
        Some(tv(
            "Looking at {n} photos again for subjects",
            &[("n", same(&c[1]))],
        ))
    }),
    (r"^loading ([0-9]+) photos$", |c| {
        Some(tv("loading {n} photos", &[("n", same(&c[1]))]))
    }),
    (r"^([0-9]+) copies shown again$", |c| {
        Some(tv("{n} copies shown again", &[("n", same(&c[1]))]))
    }),
    (r"^([0-9]+) copies of ([0-9]+) photos hidden$", |c| {
        Some(tv(
            "{n} copies of {m} photos hidden",
            &[("n", c[1].to_string()), ("m", c[2].to_string())],
        ))
    }),
    (r"^Comparing ([0-9]+) photos in ([0-9]+) groups$", |c| {
        Some(tv(
            "Comparing {n} photos in {m} groups",
            &[("n", c[1].to_string()), ("m", c[2].to_string())],
        ))
    }),
    (
        r"^Measuring ([0-9]+) frames inside the focus area \(off every detected subject\)$",
        |c| {
            Some(tv(
                "Measuring {n} photos where the camera focused, beside every subject",
                &[("n", same(&c[1]))],
            ))
        },
    ),
    (
        r"^Reading the focus area of ([0-9]+) RAW files from their makernotes$",
        |c| {
            Some(tv(
                "Reading the focus area of {n} RAW files from their makernotes",
                &[("n", same(&c[1]))],
            ))
        },
    ),
    (
        r"^Reading focus points: ([0-9]+)/([0-9]+) RAW, ([0-9]+) with a focus point$",
        |c| {
            Some(tv(
                "Reading focus points: {read}/{total} RAW, {with_point} with a focus point",
                &[
                    ("read", c[1].to_string()),
                    ("total", c[2].to_string()),
                    ("with_point", c[3].to_string()),
                ],
            ))
        },
    ),
    (
        r"^([0-9]+) frames without a subject · a one-off 0.25 confidence and 2% box for this pass only$",
        |c| {
            Some(tv(
                "{n} photos without a subject, looked at again more closely",
                &[("n", same(&c[1]))],
            ))
        },
    ),
    (
        r"^Asked the ([0-9]+) sampled frames about this shoot$",
        |c| {
            Some(tv(
                "Asked about this shoot with {n} of its photos",
                &[("n", same(&c[1]))],
            ))
        },
    ),
    (r"^Compared ([0-9]+) bursts for their peak$", |c| {
        Some(tv(
            "Compared {n} bursts for their peak",
            &[("n", same(&c[1]))],
        ))
    }),
    (
        r"^([0-9]+) cars from ([0-9]+) vehicles \(([0-9]+) looked at for the first time\), ([0-9]+) frames re-shot elsewhere$",
        |c| {
            Some(tv(
            "{vehicles} vehicles sorted into {groups} cars ({looked} looked at for the first time), {dupes} photos taken twice",
            &[
                ("groups", c[1].to_string()),
                ("vehicles", c[2].to_string()),
                ("looked", c[3].to_string()),
                ("dupes", c[4].to_string()),
            ],
        ))
        },
    ),
    // Finished-run summaries.
    (
        r"^Re-scored ([0-9]+) subjects \(([0-9]+) changed, ([0-9]+) kept as stored\), ([0-9]+) photos unread, ([0-9]+) keepers$",
        |c| {
            Some(tv(
            "Re-scored {subjects} subjects ({changed} changed, {skipped} kept as stored), {unread} photos unread, {keepers} keepers",
            &[
                ("subjects", c[1].to_string()),
                ("changed", c[2].to_string()),
                ("skipped", c[3].to_string()),
                ("unread", c[4].to_string()),
                ("keepers", c[5].to_string()),
            ],
        ))
        },
    ),
    (
        r"^Rescanned the album: ([0-9]+) subjects \(([0-9]+) changed, ([0-9]+) kept as stored\), ([0-9]+) photos unread, ([0-9]+) keepers$",
        |c| {
            Some(tv(
            "Rescanned the album: {subjects} subjects ({changed} changed, {skipped} kept as stored), {unread} photos unread, {keepers} keepers",
            &[
                ("subjects", c[1].to_string()),
                ("changed", c[2].to_string()),
                ("skipped", c[3].to_string()),
                ("unread", c[4].to_string()),
                ("keepers", c[5].to_string()),
            ],
        ))
        },
    ),
    (
        r"^Judged ([0-9]+) frames · ([0-9]+) moments found · ([0-9]+) keepers$",
        |c| {
            Some(tv(
                "Judged {judged} photos · {found} moments found · {keepers} keepers",
                &[
                    ("judged", c[1].to_string()),
                    ("found", c[2].to_string()),
                    ("keepers", c[3].to_string()),
                ],
            ))
        },
    ),
    (
        r"^Picked ([0-9]+) keepers from ([0-9]+) frames across ([0-9]+) passes$",
        |c| {
            Some(tv(
                "Picked {keepers} keepers from {frames} photos in {passes} bursts",
                &[
                    ("keepers", c[1].to_string()),
                    ("frames", c[2].to_string()),
                    ("passes", c[3].to_string()),
                ],
            ))
        },
    ),
    (
        r"^([0-9]+) keepers from ([0-9]+) frames across ([0-9]+) passes$",
        |c| {
            Some(tv(
                "{keepers} keepers from {frames} photos in {passes} bursts",
                &[
                    ("keepers", c[1].to_string()),
                    ("frames", c[2].to_string()),
                    ("passes", c[3].to_string()),
                ],
            ))
        },
    ),
    (
        r"^Re-measured ([0-9]+) subjects: ([0-9]+) changed, ([0-9]+) kept as stored$",
        |c| {
            Some(tv(
                "Re-measured {subjects} subjects: {changed} changed, {skipped} kept as stored",
                &[
                    ("subjects", c[1].to_string()),
                    ("changed", c[2].to_string()),
                    ("skipped", c[3].to_string()),
                ],
            ))
        },
    ),
    (
        r"^([0-9]+) scored · ([0-9]+) already had one · ([0-9]+) unreadable · ([0-9]+) ms/frame$",
        |c| {
            Some(tv(
            "{scored} scored · {skipped} already had one · {unreadable} unreadable · {ms} ms a photo",
            &[
                ("scored", c[1].to_string()),
                ("skipped", c[2].to_string()),
                ("unreadable", c[3].to_string()),
                ("ms", c[4].to_string()),
            ],
        ))
        },
    ),
    (r"^([0-9]+) frames scored, ([0-9]+) ms/frame$", |c| {
        Some(tv(
            "{scored} photos scored, {ms} ms a photo",
            &[("scored", c[1].to_string()), ("ms", c[2].to_string())],
        ))
    }),
    (r"^([0-9]+) scored · ([0-9]+) ms/frame$", |c| {
        Some(tv(
            "{scored} scored · {ms} ms a photo",
            &[("scored", c[1].to_string()), ("ms", c[2].to_string())],
        ))
    }),
    (
        r"^([0-9]+) bursts · ([0-9]+) moments · ([0-9]+) keepers$",
        |c| {
            Some(tv(
                "{bursts} bursts · {moments} moments · {keepers} keepers",
                &[
                    ("bursts", c[1].to_string()),
                    ("moments", c[2].to_string()),
                    ("keepers", c[3].to_string()),
                ],
            ))
        },
    ),
    (
        r"^([0-9]+) measured · ([0-9]+) skipped · ([0-9]+) failed · ([0-9]+) ms/frame$",
        |c| {
            Some(tv(
                "{measured} measured · {skipped} skipped · {failed} failed · {ms} ms a photo",
                &[
                    ("measured", c[1].to_string()),
                    ("skipped", c[2].to_string()),
                    ("failed", c[3].to_string()),
                    ("ms", c[4].to_string()),
                ],
            ))
        },
    ),
    // Failures: the prefix is translated, the reason or path is kept.
    (r"^Could not check: (.+)$", |c| {
        Some(tv(
            "Could not check: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    (r"^Could not record the scan stage: (.+)$", |c| {
        Some(tv(
            "Could not record the scan stage: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    (r"^Could not record the stage controls: (.+)$", |c| {
        Some(tv(
            "Could not record the stage controls: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    (r"^Could not seed bursts from capture time: (.+)$", |c| {
        Some(tv(
            "Could not seed bursts from capture time: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    (r"^could not install the models: (.+)$", |c| {
        Some(tv(
            "could not install the models: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    (r"^could not load the detector: (.+)$", |c| {
        Some(tv(
            "could not load the detector: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    (r"^Decision model: (.+)$", |c| {
        Some(tv(
            "Decision model: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    (r"^plate read: (.+)$", |c| {
        Some(tv("plate read: {reason}", &[("reason", c[1].to_string())]))
    }),
    (r"^text read: (.+)$", |c| {
        Some(tv("text read: {reason}", &[("reason", c[1].to_string())]))
    }),
    (r"^vehicle description: (.+)$", |c| {
        Some(tv(
            "vehicle description: {reason}",
            &[("reason", c[1].to_string())],
        ))
    }),
    // A start failure with whatever the vision server said last: keep the tail
    // verbatim.
    (r"^(.+) Server said: (.+)$", |c| {
        Some(tv(
            "{message} Server said: {tail}",
            &[
                ("message", engine_text(Some(&c[1]))),
                ("tail", c[2].to_string()),
            ],
        ))
    }),
    // "<file>: <reason>", a scan's error samples and one-off read failures.
    (r"^Reading (.+): (.+)$", |c| {
        let why = reason(&c[2])?;
        Some(tv(
            "Reading {file}: {reason}",
            &[("file", c[1].to_string()), ("reason", why)],
        ))
    }),
    (r"^(.+): (.+)$", |c| {
        let why = reason(&c[2])?;
        Some(tv(
            "{file}: {reason}",
            &[("file", c[1].to_string()), ("reason", why)],
        ))
    }),
    // Install failures from the asset downloader.
    (
        r"^Not enough disk space for (.+): it needs (.+) free on (.+), but only (.+) is left\. Free some space and try again\.$",
        |c| {
            Some(tv(
            "Not enough disk space for {name}: it needs {need} free on {volume}, but only {left} is left. Free some space and try again.",
            &[
                ("name", c[1].to_string()),
                ("need", c[2].to_string()),
                ("volume", c[3].to_string()),
                ("left", c[4].to_string()),
            ],
        ))
        },
    ),
    (
        r"^the download does not match the checksum \(got (.+), expected (.+)\)$",
        |c| {
            Some(tv(
                "The download does not match the checksum (got {got}, expected {sha256})",
                &[("got", c[1].to_string()), ("sha256", c[2].to_string())],
            ))
        },
    ),
    (
        r"^the download does not match its checksum \(got (.+), expected (.+)\)$",
        |c| {
            Some(tv(
                "The download does not match its checksum (got {got}, expected {sha256})",
                &[("got", c[1].to_string()), ("sha256", c[2].to_string())],
            ))
        },
    ),
];

fn compiled() -> &'static Vec<(Regex, fn(&Captures<'_>) -> Option<String>)> {
    static COMPILED: OnceLock<Vec<(Regex, fn(&Captures<'_>) -> Option<String>)>> = OnceLock::new();
    COMPILED.get_or_init(|| {
        RULES
            .iter()
            .map(|(pattern, build)| {
                (
                    Regex::new(pattern).expect("engine text rule compiles"),
                    *build,
                )
            })
            .collect()
    })
}

/// Translate one engine string for the current locale; unknown text is
/// returned as it is.
pub fn engine_text(text: Option<&str>) -> String {
    let input = text.unwrap_or("");
    if input.is_empty() {
        return String::new();
    }
    if let Some(found) = exact(input) {
        return found;
    }
    for (pattern, build) in compiled() {
        if let Some(captures) = pattern.captures(input) {
            if let Some(out) = build(&captures) {
                return out;
            }
        }
    }
    input.to_string()
}

/// Convenience for a non-optional engine string.
pub fn engine_text_str(text: &str) -> String {
    engine_text(Some(text))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::{__set_catalog_for_tests, CatalogValue};
    use std::collections::BTreeMap;
    use std::collections::HashMap;

    fn reset() {
        __set_catalog_for_tests("en", HashMap::new());
        crate::i18n::set_locale("en");
    }

    fn with_catalog(entries: &[(&str, &str)]) {
        let mut catalog: HashMap<String, CatalogValue> = HashMap::new();
        for (key, value) in entries {
            catalog.insert(
                (*key).to_string(),
                CatalogValue::Single((*value).to_string()),
            );
        }
        __set_catalog_for_tests("en", catalog);
    }

    #[test]
    fn fixed_engine_phrases_come_back_unchanged_in_english() {
        reset();
        let phrases = [
            "Finding photos",
            "Reading capture times",
            "Loading the detector",
            "Judging moments",
            "Grouping bursts",
            "Picking keepers",
            "Applying stars and picks",
            "Saving scan result",
            "Opening library",
            "Indexing album",
            "Identifying album",
            "Grouping album",
            "Removing album from library",
            "Resetting identifications",
            "Updating Greycard",
            "Showing finished bursts",
            "Scoring taste",
            "Measuring",
            "Loading preview",
            "Identification",
            "Starting the queued album",
            "Ready.",
            "Turned off in Settings.",
            "Not installed yet.",
            "Opening your library",
            "Checking models",
            "No albums yet",
            "Nothing to resume",
            "ExifTool found",
            "Not trained yet.",
            "unsupported RAW",
        ];
        for phrase in phrases {
            assert_eq!(engine_text_str(phrase), phrase);
        }
    }

    #[test]
    fn a_skipped_path_keeps_the_path_spaces_and_all() {
        reset();
        assert_eq!(
            engine_text_str("Skipped /photos/Bathurst 1000/IMG 0042.CR3"),
            "Skipped /photos/Bathurst 1000/IMG 0042.CR3"
        );
    }

    #[test]
    fn the_video_memory_line_keeps_both_values() {
        reset();
        assert_eq!(
            engine_text_str("Not enough video memory: 3.9 GB free, needs 4.3 GB."),
            "Not enough video memory: 3.9 GB free, needs 4.3 GB."
        );
    }

    #[test]
    fn error_samples_keep_the_file_and_leave_a_known_reason_intact_in_english() {
        reset();
        assert_eq!(
            engine_text_str("bad.cr3: unsupported RAW"),
            "bad.cr3: unsupported RAW"
        );
        assert_eq!(
            engine_text_str("Bathurst 1000/IMG 0001.CR3: no preview in this file"),
            "Bathurst 1000/IMG 0001.CR3: no preview in this file"
        );
        assert_eq!(
            engine_text_str("odd.cr2: quantum flux"),
            "odd.cr2: quantum flux"
        );
    }

    #[test]
    fn counts_sizes_kinds_and_installing_lines() {
        reset();
        let lines = [
            "3 bursts",
            "12 albums",
            "1 album",
            "All 11 models are on disk",
            "3 models need downloading",
            "1 model needs downloading",
            "Not downloaded yet (2.6 GB).",
            "Installing detector",
            "Installing decision model: decider-2b.gguf",
            "Identifying · album 12",
            "Importing 3 of 10",
            "Removed 4 files",
            "Reading 120 photos",
            "Comparing bursts 2/7",
            "Reading focus points: 30/42 RAW, 18 with a focus point",
        ];
        for line in lines {
            assert_eq!(engine_text_str(line), line, "{line}");
        }
    }

    #[test]
    fn the_engines_frames_and_passes_are_photos_and_bursts_on_screen() {
        reset();
        for (engine, screen) in [
            (
                "Looking at 40 frames again for subjects",
                "Looking at 40 photos again for subjects",
            ),
            (
                "Every frame already has a subject",
                "Every photo already has a subject",
            ),
            (
                "Picked 12 keepers from 300 frames across 41 passes",
                "Picked 12 keepers from 300 photos in 41 bursts",
            ),
            (
                "300 frames scored, 12 ms/frame",
                "300 photos scored, 12 ms a photo",
            ),
        ] {
            assert_eq!(engine_text_str(engine), screen);
        }
    }

    #[test]
    fn a_start_failure_keeps_the_server_tail_verbatim() {
        reset();
        let message = "Built-in vision server failed to start (exit status: 1). Server said: boom";
        assert_eq!(engine_text_str(message), message);
    }

    #[test]
    fn failures_with_a_reason_prefix_keep_the_reason() {
        reset();
        assert_eq!(
            engine_text_str("Could not check: the disk is full"),
            "Could not check: the disk is full"
        );
        assert_eq!(
            engine_text_str("text read: timed out"),
            "text read: timed out"
        );
    }

    #[test]
    fn an_unknown_engine_phrase_is_returned_unchanged_never_blank() {
        reset();
        assert_eq!(
            engine_text_str("Some future engine sentence"),
            "Some future engine sentence"
        );
        assert_eq!(engine_text_str(""), "");
        assert_eq!(engine_text(None), "");
    }

    #[test]
    fn a_catalog_translates_fixed_phrases_patterns_and_error_reasons() {
        let mut plural = BTreeMap::new();
        plural.insert("one".to_string(), "{n} Serie".to_string());
        plural.insert("other".to_string(), "{n} Serien".to_string());
        // The plural entry is set separately so the map keeps its name.
        let mut catalog: HashMap<String, CatalogValue> = HashMap::new();
        for (key, value) in [
            ("Finding photos", "Fotos finden"),
            ("Judging moments", "Momente bewerten"),
            ("Skipped {path}", "Übersprungen: {path}"),
            (
                "Not enough video memory: {free} free, needs {needs}.",
                "Zu wenig Grafikspeicher: {free} frei, {needs} nötig.",
            ),
            ("{file}: {reason}", "{file}: {reason}"),
            ("unsupported RAW", "nicht unterstütztes RAW"),
            ("Ready.", "Bereit."),
            ("Installing {name}", "{name} wird geladen"),
        ] {
            catalog.insert(key.to_string(), CatalogValue::Single(value.to_string()));
        }
        catalog.insert(
            "{n} burst|{n} bursts".to_string(),
            CatalogValue::Plural(plural),
        );
        __set_catalog_for_tests("en", catalog);

        assert_eq!(engine_text_str("Finding photos"), "Fotos finden");
        assert_eq!(engine_text_str("Judging moments"), "Momente bewerten");
        assert_eq!(engine_text_str("Ready."), "Bereit.");
        assert_eq!(
            engine_text_str("Skipped /photos/Bathurst 1000/IMG 0042.CR3"),
            "Übersprungen: /photos/Bathurst 1000/IMG 0042.CR3"
        );
        assert_eq!(
            engine_text_str("Not enough video memory: 3.9 GB free, needs 4.3 GB."),
            "Zu wenig Grafikspeicher: 3.9 GB frei, 4.3 GB nötig."
        );
        assert_eq!(
            engine_text_str("bad.cr3: unsupported RAW"),
            "bad.cr3: nicht unterstütztes RAW"
        );
        assert_eq!(
            engine_text_str("Installing detector"),
            "detector wird geladen"
        );
        assert_eq!(engine_text_str("5 bursts"), "5 Serien");
        reset();
    }

    #[test]
    fn a_translated_prefix_and_an_unknown_tail_leave_the_tail_alone() {
        with_catalog(&[(
            "Could not check: {reason}",
            "Prüfung fehlgeschlagen: {reason}",
        )]);
        assert_eq!(
            engine_text_str("Could not check: disk full"),
            "Prüfung fehlgeschlagen: disk full"
        );
        reset();
    }
}
