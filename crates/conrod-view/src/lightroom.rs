//! The Lightroom bridge's words: the export result line, the import summary,
//! the pending-package rows and the error line.
//!
//! Port of `frontend/src/lib/lightroom.mjs`. Folder layout and package shapes:
//! `docs/plans/lightroom-bridge.md`.

use serde_json::Value;

use crate::i18n::{fmt_number, t, tn};
use crate::types::{LightroomExport, LightroomImport};

fn num(value: Option<f64>) -> Option<f64> {
    value.filter(|v| v.is_finite())
}

fn text(value: Option<&str>) -> Option<String> {
    let value = value?.trim();
    (!value.is_empty()).then(|| value.to_string())
}

fn count(value: Option<f64>) -> String {
    match num(value) {
        Some(v) => fmt_number(v.round()),
        None => "0".to_string(),
    }
}

fn photos(n: Option<f64>) -> String {
    format!(
        "{} {}",
        count(n),
        if num(n) == Some(1.0) {
            "photo"
        } else {
            "photos"
        }
    )
}

/// `61%` from a 0..100 percent; a 0..1 share is read as one too. Null stays null.
pub fn percent_label(percent: Option<f64>) -> Option<String> {
    let p = num(percent)?;
    let whole = if p > 0.0 && p < 1.0 { p * 100.0 } else { p };
    Some(format!("{}%", whole.clamp(0.0, 100.0).round() as i64))
}

/// "58 frames for Lightroom · package bathurst-1000-1763600000, waiting for the plugin".
pub fn lightroom_export_line(result: Option<&LightroomExport>) -> String {
    let photos_ = result.map(|r| r.photos as f64);
    match text(result.map(|r| r.package.as_str())) {
        None => t(
            "{frames} frames for Lightroom, waiting for the plugin",
            Some(&[("frames", count(photos_))]),
            None,
        ),
        Some(package) => t(
            "{frames} frames for Lightroom · package {package}, waiting for the plugin",
            Some(&[("frames", count(photos_)), ("package", package)]),
            None,
        ),
    }
}

/// The import's counts: "58 matched · 6 unmatched · 11 frames with no catalog entry".
pub fn lightroom_import_line(result: Option<&LightroomImport>) -> String {
    let missing = num(result.map(|r| r.missing as f64)).unwrap_or(0.0);
    let frames = format!(
        "{} {} with no catalog entry",
        count(Some(missing)),
        if missing == 1.0 { "frame" } else { "frames" }
    );
    t(
        "{matched} matched · {unmatched} unmatched · {frames}",
        Some(&[
            ("matched", count(result.map(|r| r.matched as f64))),
            ("unmatched", count(result.map(|r| r.unmatched as f64))),
            ("frames", frames),
        ]),
        None,
    )
}

/// "72% matched your picks", or null when the import could not compare anything.
pub fn lightroom_import_percent(result: Option<&LightroomImport>) -> Option<String> {
    let percent = percent_label(result.and_then(|r| r.percent))?;
    Some(format!("{percent} matched your picks"))
}

/// Seconds into "just now", "7 min ago", "2 h ago", "3 d ago"; null when the
/// age is unknown.
pub fn age_label(seconds: Option<f64>) -> Option<String> {
    let s = num(seconds).filter(|s| *s >= 0.0)?;
    if s < 60.0 {
        return Some(t("just now", None, None));
    }
    if s < 3600.0 {
        return Some(t(
            "{n} min ago",
            Some(&[("n", ((s / 60.0).floor() as i64).to_string())]),
            None,
        ));
    }
    if s < 86400.0 {
        return Some(t(
            "{n} h ago",
            Some(&[("n", ((s / 3600.0).floor() as i64).to_string())]),
            None,
        ));
    }
    Some(t(
        "{n} d ago",
        Some(&[("n", ((s / 86400.0).floor() as i64).to_string())]),
        None,
    ))
}

/// One package waiting in the bridge.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PendingPackage {
    pub name: String,
    pub album: Option<String>,
    pub photos: Option<f64>,
    pub age: Option<f64>,
}

fn field<'a>(item: &'a Value, key: &str) -> Option<&'a Value> {
    item.get(key)
}

fn string_field(item: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        field(item, key)
            .and_then(Value::as_str)
            .and_then(|v| text(Some(v)))
    })
}

fn number_field(item: &Value, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| {
        field(item, key)
            .and_then(Value::as_f64)
            .filter(|v| v.is_finite())
    })
}

/// One row per waiting package. Accepts an array or `{ packages: [...] }` and
/// the field names both a cool and a hurried writer could pick.
pub fn pending_packages(payload: Option<&Value>) -> Vec<PendingPackage> {
    let list = match payload {
        Some(Value::Array(items)) => items.as_slice(),
        Some(Value::Object(map)) => match map.get("packages") {
            Some(Value::Array(items)) => items.as_slice(),
            _ => &[],
        },
        _ => &[],
    };
    list.iter()
        .filter(|item| item.is_object())
        .map(|item| PendingPackage {
            name: string_field(item, &["name", "package", "file"])
                .unwrap_or_else(|| "package".to_string()),
            album: string_field(item, &["album", "label"]),
            photos: number_field(item, &["photos", "count"]),
            age: number_field(item, &["age_s", "age_seconds", "age"]),
        })
        .collect()
}

/// "Bathurst 1000 · 64 photos · 7 min ago"; the album and age drop out when unknown.
pub fn package_line(package: &PendingPackage) -> String {
    let mut parts: Vec<String> = Vec::new();
    if let Some(album) = text(package.album.as_deref()) {
        parts.push(album);
    }
    if num(package.photos).is_some() {
        parts.push(photos(package.photos));
    }
    if let Some(age) = age_label(package.age) {
        parts.push(age);
    }
    parts.join(" · ")
}

/// "2 packages waiting" / "1 package waiting" / "No packages waiting".
pub fn pending_line(list: &[PendingPackage]) -> String {
    let n = list.len();
    if n == 0 {
        return t("No packages waiting", None, None);
    }
    t(
        "{n} {packages} waiting",
        Some(&[
            ("n", n.to_string()),
            ("packages", tn("package", "packages", n as f64, None, None)),
        ]),
        None,
    )
}

fn is_word_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// `\bsk-[A-Za-z0-9_-]{8,}\b` → `sk-***`.
fn mask_secrets(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < bytes.len() {
        let boundary = i == 0 || !is_word_byte(bytes[i - 1]);
        if boundary && line[i..].starts_with("sk-") {
            let mut j = i + 3;
            while j < bytes.len()
                && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'_' || bytes[j] == b'-')
            {
                j += 1;
            }
            let length = j - (i + 3);
            let ends = j >= bytes.len() || !is_word_byte(bytes[j]);
            if length >= 8 && ends {
                out.push_str("sk-***");
                i = j;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

const KEY_WORDS: [&str; 5] = ["api_key", "apikey", "api-key", "token", "password"];

/// `\b(api[_-]?key|token|secret|password)\b(\s*[=:]\s*)\S+` -> `name<sep>***`.
fn mask_keyed(line: &str) -> String {
    let bytes = line.as_bytes();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;
    while i < bytes.len() {
        let boundary = i == 0 || !is_word_byte(bytes[i - 1]);
        if boundary {
            let mut span: Option<(usize, usize)> = None;
            for word in KEY_WORDS.iter().chain(std::iter::once(&"secret")) {
                let end = i + word.len();
                if end > bytes.len() || !line[i..].starts_with(word) {
                    continue;
                }
                if end < bytes.len() && is_word_byte(bytes[end]) {
                    continue;
                }
                let mut j = end;
                while j < bytes.len() && bytes[j].is_ascii_whitespace() {
                    j += 1;
                }
                if j >= bytes.len() || (bytes[j] != b'=' && bytes[j] != b':') {
                    continue;
                }
                let mut value_start = j + 1;
                while value_start < bytes.len() && bytes[value_start].is_ascii_whitespace() {
                    value_start += 1;
                }
                let mut value_end = value_start;
                while value_end < bytes.len() && !bytes[value_end].is_ascii_whitespace() {
                    value_end += 1;
                }
                if value_end == value_start {
                    continue;
                }
                span = Some((value_start, value_end));
                break;
            }
            if let Some((value_start, value_end)) = span {
                out.push_str(&line[i..value_start]);
                out.push_str("***");
                i = value_end;
                continue;
            }
        }
        let ch = line[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// An error line safe for the screen. The bridge commands carry no credentials,
/// but an engine error can echo whatever it was given, so a key never reaches
/// the UI.
pub fn lightroom_error(message: &str) -> String {
    let line = message.trim();
    let line = if line.is_empty() {
        "The Lightroom bridge could not be read."
    } else {
        line
    };
    mask_keyed(&mask_secrets(line))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn export(package: &str, photos: i64) -> LightroomExport {
        LightroomExport {
            package: package.to_string(),
            photos,
            path: String::new(),
        }
    }

    fn import(matched: i64, unmatched: i64, missing: i64, percent: Option<f64>) -> LightroomImport {
        LightroomImport {
            matched,
            unmatched,
            missing,
            percent,
        }
    }

    #[test]
    fn a_percentage_is_a_whole_percent_a_share_is_read_as_one_and_null_stays_null() {
        assert_eq!(percent_label(Some(72.0)).as_deref(), Some("72%"));
        assert_eq!(percent_label(Some(0.61)).as_deref(), Some("61%"));
        assert_eq!(percent_label(Some(0.0)).as_deref(), Some("0%"));
        assert_eq!(percent_label(Some(100.0)).as_deref(), Some("100%"));
        assert_eq!(percent_label(Some(120.0)).as_deref(), Some("100%"));
        assert_eq!(percent_label(None), None);
    }

    #[test]
    fn the_export_result_says_how_many_frames_went_and_which_package_waits() {
        assert_eq!(
            lightroom_export_line(Some(&export("bathurst-1000-1763600000", 64))),
            "64 frames for Lightroom · package bathurst-1000-1763600000, waiting for the plugin"
        );
        assert_eq!(
            lightroom_export_line(Some(&export("", 1))),
            "1 frames for Lightroom, waiting for the plugin"
        );
        assert_eq!(
            lightroom_export_line(None),
            "0 frames for Lightroom, waiting for the plugin"
        );
    }

    #[test]
    fn the_import_summary_carries_all_three_counts_and_the_percentage_only_when_compared() {
        let result = import(58, 6, 11, Some(72.0));
        assert_eq!(
            lightroom_import_line(Some(&result)),
            "58 matched · 6 unmatched · 11 frames with no catalog entry"
        );
        assert_eq!(
            lightroom_import_line(Some(&import(58, 6, 1, Some(72.0)))),
            "58 matched · 6 unmatched · 1 frame with no catalog entry"
        );
        assert_eq!(
            lightroom_import_percent(Some(&result)).as_deref(),
            Some("72% matched your picks")
        );
        assert_eq!(
            lightroom_import_percent(Some(&import(58, 6, 11, None))),
            None
        );
        assert_eq!(
            lightroom_import_line(None),
            "0 matched · 0 unmatched · 0 frames with no catalog entry"
        );
    }

    #[test]
    fn an_age_reads_in_the_unit_that_keeps_it_short() {
        assert_eq!(age_label(Some(30.0)).as_deref(), Some("just now"));
        assert_eq!(age_label(Some(420.0)).as_deref(), Some("7 min ago"));
        assert_eq!(age_label(Some(7200.0)).as_deref(), Some("2 h ago"));
        assert_eq!(age_label(Some(259200.0)).as_deref(), Some("3 d ago"));
        assert_eq!(age_label(Some(-1.0)), None);
        assert_eq!(age_label(None), None);
    }

    #[test]
    fn waiting_packages_accept_an_array_or_a_wrapper_and_older_field_names() {
        let rows = json!([
            { "name": "bathurst-1000-1763600000", "album": "Bathurst 1000", "photos": 64, "age_s": 420 },
            { "package": "phillip-island.json", "label": "Phillip Island GP", "count": 37, "age": 7200 },
        ]);
        let expected = vec![
            PendingPackage {
                name: "bathurst-1000-1763600000".into(),
                album: Some("Bathurst 1000".into()),
                photos: Some(64.0),
                age: Some(420.0),
            },
            PendingPackage {
                name: "phillip-island.json".into(),
                album: Some("Phillip Island GP".into()),
                photos: Some(37.0),
                age: Some(7200.0),
            },
        ];
        assert_eq!(pending_packages(Some(&rows)), expected);
        assert_eq!(
            pending_packages(Some(&json!({ "packages": rows }))),
            expected
        );
        assert!(pending_packages(None).is_empty());
        assert!(pending_packages(Some(&json!({ "packages": [null, "nope"] }))).is_empty());
        assert_eq!(
            pending_packages(Some(&json!([{}]))),
            [PendingPackage {
                name: "package".into(),
                album: None,
                photos: None,
                age: None,
            }]
        );
    }

    #[test]
    fn a_package_row_drops_what_it_does_not_know() {
        assert_eq!(
            package_line(&PendingPackage {
                name: "x".into(),
                album: Some("Bathurst 1000".into()),
                photos: Some(64.0),
                age: Some(420.0),
            }),
            "Bathurst 1000 · 64 photos · 7 min ago"
        );
        assert_eq!(
            package_line(&PendingPackage {
                name: "x".into(),
                album: None,
                photos: Some(1.0),
                age: None,
            }),
            "1 photo"
        );
        assert_eq!(package_line(&PendingPackage::default()), "");
        assert_eq!(pending_line(&[]), "No packages waiting");
        assert_eq!(
            pending_line(&[PendingPackage::default()]),
            "1 package waiting"
        );
        assert_eq!(
            pending_line(&[PendingPackage::default(), PendingPackage::default()]),
            "2 packages waiting"
        );
    }

    #[test]
    fn an_error_line_never_echoes_a_key() {
        assert_eq!(
            lightroom_error("failed on sk-live-ABCDEFGH1234"),
            "failed on sk-***"
        );
        assert_eq!(
            lightroom_error("bad api_key=abc123secret here"),
            "bad api_key=*** here"
        );
        assert_eq!(
            lightroom_error(""),
            "The Lightroom bridge could not be read."
        );
        assert_eq!(
            lightroom_error("package.json.tmp is not readable"),
            "package.json.tmp is not readable"
        );
    }
}
