//! Model updates in the photographer's words: the Settings card's rows ("A
//! newer Conrod Spotter is ready (2.7 GB)"), the one line on what changed, when
//! Conrod last looked, and the state of an install in flight. Pure, so the
//! words are tested without a window.
//!
//! Port of `frontend/src/lib/modelUpdates.mjs`.

use std::sync::OnceLock;

use regex::Regex;

use crate::ai_card::plain_size;
use crate::i18n::{t, tn};
use crate::types::{InstallInfo, ModelUpdate, ModelUpdated, ModelUpdates, Status};

fn tag_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^v(\d+)-([a-z0-9_.]+)$").expect("the tag pattern is valid"))
}

fn quant_pattern() -> &'static Regex {
    static PATTERN: OnceLock<Regex> = OnceLock::new();
    PATTERN.get_or_init(|| Regex::new(r"^[qf](\d+)").expect("the quant pattern is valid"))
}

/// A build tag's two halves.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedTag {
    pub version: Option<i64>,
    pub quant: Option<String>,
}

/// `v4-q8_0` -> { version: 4, quant: `q8_0` }; anything else -> nulls.
pub fn parse_tag(tag: Option<&str>) -> ParsedTag {
    match tag_pattern().captures(tag.unwrap_or("")) {
        Some(captures) => ParsedTag {
            version: captures[1].parse().ok(),
            quant: Some(captures[2].to_string()),
        },
        None => ParsedTag {
            version: None,
            quant: None,
        },
    }
}

/// The bits a build keeps per weight: `q4_k_m` -> 4, `q8_0` -> 8, `f16` -> 16.
pub fn quant_bits(quant: Option<&str>) -> Option<i64> {
    quant_pattern()
        .captures(quant.unwrap_or(""))
        .and_then(|captures| captures[1].parse().ok())
}

/// "8-bit", "4-bit": how a photographer can tell two builds apart.
pub fn quant_words(quant: Option<&str>) -> String {
    match quant_bits(quant) {
        Some(bits) => t("{bits}-bit", Some(&[("bits", bits.to_string())]), None),
        None => quant.unwrap_or("").to_string(),
    }
}

/// The row's headline, with the download size.
pub fn update_headline(update: &ModelUpdate) -> String {
    let name = if update.name.is_empty() {
        t("Conrod model", None, None)
    } else {
        update.name.clone()
    };
    let size = plain_size(update.total_bytes as f64);
    if update.kind == "new_variant" {
        let from = quant_bits(parse_tag(Some(&update.from)).quant.as_deref());
        let to = quant_bits(parse_tag(Some(&update.to)).quant.as_deref());
        if let (Some(from), Some(to)) = (from, to) {
            if to < from {
                return t(
                    "A smaller {name} is available ({size})",
                    Some(&[("name", name), ("size", size)]),
                    None,
                );
            }
            if to > from {
                return t(
                    "A fuller {name} is available ({size})",
                    Some(&[("name", name), ("size", size)]),
                    None,
                );
            }
        }
        return t(
            "Another build of {name} is available ({size})",
            Some(&[("name", name), ("size", size)]),
            None,
        );
    }
    t(
        "A newer {name} is ready ({size})",
        Some(&[("name", name), ("size", size)]),
        None,
    )
}

/// One plain line on what changed.
pub fn update_what(update: &ModelUpdate) -> String {
    let from = parse_tag(Some(&update.from));
    let to = parse_tag(Some(&update.to));
    match update.kind.as_str() {
        "changed" => t(
            "An improved build of the version you have. Your settings stay as they are.",
            None,
            None,
        ),
        "newer_version" => match (from.version, to.version) {
            (Some(from), Some(to)) => t(
                "Version {from} to version {to}. Your settings stay as they are.",
                Some(&[("from", from.to_string()), ("to", to.to_string())]),
                None,
            ),
            _ => t(
                "A newer version. Your settings stay as they are.",
                None,
                None,
            ),
        },
        "new_variant" => {
            let bits = quant_bits(to.quant.as_deref());
            let from_bits = quant_bits(from.quant.as_deref());
            match (bits, from_bits) {
                (Some(bits), Some(from_bits)) if bits < from_bits => t(
                    "Uses less video memory, and may read a little less exactly.",
                    None,
                    None,
                ),
                (Some(bits), Some(from_bits)) if bits > from_bits => t(
                    "Uses more video memory, and may read a little more exactly.",
                    None,
                    None,
                ),
                _ => t("The same version, built another way.", None, None),
            }
        }
        _ => String::new(),
    }
}

/// "Last checked 3 hours ago", from seconds since 1970 and now in milliseconds.
pub fn last_checked_line(checked_at: Option<f64>, now_ms: f64) -> String {
    let Some(checked_at) = checked_at.filter(|checked_at| *checked_at != 0.0) else {
        return t("Not checked yet", None, None);
    };
    let seconds = (now_ms / 1000.0 - checked_at).floor().max(0.0);
    if seconds < 60.0 {
        return t("Last checked just now", None, None);
    }
    let minutes = (seconds / 60.0).floor();
    if minutes < 60.0 {
        let n = minutes.to_string();
        return tn(
            "Last checked 1 minute ago",
            "Last checked {n} minutes ago",
            minutes,
            Some(&[("n", n)]),
            None,
        );
    }
    let hours = (minutes / 60.0).floor();
    if hours < 24.0 {
        let n = hours.to_string();
        return tn(
            "Last checked 1 hour ago",
            "Last checked {n} hours ago",
            hours,
            Some(&[("n", n)]),
            None,
        );
    }
    let days = (hours / 24.0).floor();
    if days == 1.0 {
        return t("Last checked yesterday", None, None);
    }
    let n = days.to_string();
    tn(
        "Last checked 1 day ago",
        "Last checked {n} days ago",
        days,
        Some(&[("n", n)]),
        None,
    )
}

/// The install tracker row an update reports against.
pub fn progress_row(update: &ModelUpdate) -> String {
    format!("update:{}", update.model)
}

fn no_error(install: &InstallInfo) -> bool {
    install.error.as_deref().is_none_or(str::is_empty)
}

/// Is any update downloading right now (per the engine's install tracker)?
pub fn update_installing(install: Option<&InstallInfo>) -> bool {
    install.is_some_and(|install| no_error(install) && install.id.starts_with("update:"))
}

/// One row's state and progress.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateRowState {
    pub state: &'static str,
    pub pct: Option<i64>,
    pub error: Option<String>,
}

/// One row's state: `ready` (Update button), `installing` (with pct), `failed`
/// (the engine's reason), or `waiting` (another download is running, so the
/// button is off).
pub fn update_row_state(update: &ModelUpdate, install: Option<&InstallInfo>) -> UpdateRowState {
    let row = progress_row(update);
    if let Some(install) = install.filter(|install| install.id == row) {
        if let Some(error) = install.error.as_deref().filter(|error| !error.is_empty()) {
            return UpdateRowState {
                state: "failed",
                pct: None,
                error: Some(error.to_string()),
            };
        }
        let total = install.total;
        let pct = (total > 0).then(|| {
            ((install.done as f64 * 100.0) / total as f64)
                .floor()
                .min(100.0) as i64
        });
        return UpdateRowState {
            state: "installing",
            pct,
            error: None,
        };
    }
    if install.is_some_and(no_error) {
        return UpdateRowState {
            state: "waiting",
            pct: None,
            error: None,
        };
    }
    UpdateRowState {
        state: "ready",
        pct: None,
        error: None,
    }
}

/// "Updated to Conrod Spotter version 5." after a finished install.
pub fn updated_line(updated: Option<&ModelUpdated>) -> Option<String> {
    let updated = updated.filter(|updated| !updated.name.is_empty())?;
    match parse_tag(Some(&updated.to)).version {
        Some(version) => Some(t(
            "Updated to {name} version {version}.",
            Some(&[
                ("name", updated.name.clone()),
                ("version", version.to_string()),
            ]),
            None,
        )),
        None => Some(t(
            "Updated to {name}.",
            Some(&[("name", updated.name.clone())]),
            None,
        )),
    }
}

/// Updates worth a dot: changed or newer models, not another build of the same
/// one.
pub fn waiting_count(updates: &[ModelUpdate]) -> i64 {
    updates
        .iter()
        .filter(|update| update.kind != "new_variant")
        .count() as i64
}

/// Whether the Settings entry shows its small blue dot.
pub fn settings_dot(status: Option<&Status>) -> bool {
    status
        .and_then(|status| status.model_updates)
        .is_some_and(|count| count > 0)
}

/// One row the updates card draws.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdateRow {
    pub id: String,
    pub update: ModelUpdate,
    pub headline: String,
    pub what: String,
    pub state: &'static str,
    pub pct: Option<i64>,
    pub error: Option<String>,
}

/// Everything the card renders from the `updates` snapshot and the install
/// tracker.
#[derive(Debug, Clone, PartialEq)]
pub struct UpdatesView {
    pub rows: Vec<UpdateRow>,
    pub checking: bool,
    pub enabled: bool,
    pub checked: String,
    pub error: Option<String>,
    pub updated: Option<String>,
    pub up_to_date: bool,
}

fn kind_order(kind: &str) -> u8 {
    match kind {
        "newer_version" => 0,
        "changed" => 1,
        "new_variant" => 2,
        _ => 3,
    }
}

/// The rows (newer and changed first), the last-checked line, a shown error,
/// and the "Updated to" line once the list is clear.
pub fn updates_view(
    snapshot: Option<&ModelUpdates>,
    install: Option<&InstallInfo>,
    now_ms: f64,
) -> UpdatesView {
    let list = snapshot
        .map(|snapshot| snapshot.updates.as_slice())
        .unwrap_or(&[]);
    let mut sorted: Vec<&ModelUpdate> = list.iter().collect();
    sorted.sort_by_key(|update| kind_order(&update.kind));
    let rows = sorted
        .into_iter()
        .map(|update| {
            let state = update_row_state(update, install);
            UpdateRow {
                id: update.id.clone(),
                update: update.clone(),
                headline: update_headline(update),
                what: update_what(update),
                state: state.state,
                pct: state.pct,
                error: state.error,
            }
        })
        .collect::<Vec<_>>();
    let recent = snapshot
        .and_then(|snapshot| snapshot.updated.as_ref())
        .is_some_and(|updated| now_ms / 1000.0 - updated.at < 24.0 * 3600.0);
    let checked_at = snapshot.and_then(|snapshot| snapshot.checked_at);
    let error = snapshot
        .and_then(|snapshot| snapshot.error.as_deref())
        .filter(|error| !error.is_empty())
        .map(str::to_string);
    let updated = if rows.is_empty() && recent {
        snapshot.and_then(|snapshot| updated_line(snapshot.updated.as_ref()))
    } else {
        None
    };
    let up_to_date = rows.is_empty() && error.is_none() && checked_at.is_some_and(|at| at != 0.0);
    UpdatesView {
        rows,
        checking: snapshot.is_some_and(|snapshot| snapshot.checking),
        enabled: snapshot.is_none_or(|snapshot| snapshot.enabled),
        checked: last_checked_line(checked_at, now_ms),
        error,
        updated,
        up_to_date,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update(
        id: &str,
        model: &str,
        kind: &str,
        name: &str,
        from: &str,
        to: &str,
        total_bytes: i64,
    ) -> ModelUpdate {
        ModelUpdate {
            id: id.to_string(),
            model: model.to_string(),
            kind: kind.to_string(),
            name: name.to_string(),
            from: from.to_string(),
            to: to.to_string(),
            total_bytes,
            ..ModelUpdate::default()
        }
    }

    fn newer() -> ModelUpdate {
        update(
            "spotter:newer:v5-q8_0:5e5e",
            "spotter",
            "newer_version",
            "Conrod Spotter",
            "v4-q8_0",
            "v5-q8_0",
            2_750_000_000,
        )
    }

    fn changed() -> ModelUpdate {
        ModelUpdate {
            id: "decider:changed:v4-q8_0:cc".into(),
            model: "decider".into(),
            kind: "changed".into(),
            name: "Conrod Decider".into(),
            to: "v4-q8_0".into(),
            total_bytes: 2_165_040_512,
            ..newer()
        }
    }

    fn smaller() -> ModelUpdate {
        ModelUpdate {
            id: "decider:variant:v4-q4_k_m:4b".into(),
            model: "decider".into(),
            kind: "new_variant".into(),
            name: "Conrod Decider".into(),
            to: "v4-q4_k_m".into(),
            total_bytes: 1_270_000_000,
            ..newer()
        }
    }

    #[test]
    fn tags_and_quantisations_read_as_versions_and_bits() {
        assert_eq!(
            parse_tag(Some("v4-q8_0")),
            ParsedTag {
                version: Some(4),
                quant: Some("q8_0".into())
            }
        );
        assert_eq!(
            parse_tag(Some("v12-q4_k_m")),
            ParsedTag {
                version: Some(12),
                quant: Some("q4_k_m".into())
            }
        );
        assert_eq!(
            parse_tag(Some("nonsense")),
            ParsedTag {
                version: None,
                quant: None
            }
        );
        assert_eq!(quant_bits(Some("q4_k_m")), Some(4));
        assert_eq!(quant_bits(Some("f16")), Some(16));
        assert_eq!(quant_bits(Some("weird")), None);
        assert_eq!(quant_words(Some("q8_0")), "8-bit");
    }

    #[test]
    fn each_kind_of_update_has_a_plain_headline_with_its_size() {
        assert_eq!(
            update_headline(&newer()),
            "A newer Conrod Spotter is ready (2.7 GB)"
        );
        assert_eq!(
            update_headline(&changed()),
            "A newer Conrod Decider is ready (2.1 GB)"
        );
        assert_eq!(
            update_headline(&smaller()),
            "A smaller Conrod Decider is available (1.2 GB)"
        );
        assert_eq!(
            update_headline(&ModelUpdate {
                from: "v4-q4_k_m".into(),
                to: "v4-q8_0".into(),
                ..smaller()
            }),
            "A fuller Conrod Decider is available (1.2 GB)"
        );
    }

    #[test]
    fn the_one_line_says_what_changed_without_jargon() {
        assert_eq!(
            update_what(&newer()),
            "Version 4 to version 5. Your settings stay as they are."
        );
        assert!(update_what(&changed()).contains("improved build of the version you have"));
        assert!(update_what(&smaller()).starts_with("Uses less video memory"));
        for update in [newer(), changed(), smaller()] {
            let text = format!("{} {}", update_what(&update), update_headline(&update));
            let lower = text.to_lowercase();
            for jargon in ["q8_0", "q4_k_m", "gguf", "sha"] {
                assert!(!lower.contains(jargon), "{text} names {jargon}");
            }
            assert!(!text.contains('\u{2014}'), "no em dashes");
        }
    }

    #[test]
    fn last_checked_reads_in_minutes_hours_and_days() {
        let now = 1_800_000_000_000.0;
        let at = |seconds_ago: f64| now / 1000.0 - seconds_ago;
        assert_eq!(last_checked_line(None, now), "Not checked yet");
        assert_eq!(
            last_checked_line(Some(at(20.0)), now),
            "Last checked just now"
        );
        assert_eq!(
            last_checked_line(Some(at(60.0)), now),
            "Last checked 1 minute ago"
        );
        assert_eq!(
            last_checked_line(Some(at(25.0 * 60.0)), now),
            "Last checked 25 minutes ago"
        );
        assert_eq!(
            last_checked_line(Some(at(3.0 * 3600.0 + 100.0)), now),
            "Last checked 3 hours ago"
        );
        assert_eq!(
            last_checked_line(Some(at(30.0 * 3600.0)), now),
            "Last checked yesterday"
        );
        assert_eq!(
            last_checked_line(Some(at(4.0 * 86400.0)), now),
            "Last checked 4 days ago"
        );
        assert_eq!(
            last_checked_line(Some(at(-50.0)), now),
            "Last checked just now",
            "a clock ahead is not the future"
        );
    }

    #[test]
    fn a_row_is_ready_installing_with_its_percent_waiting_on_another_download_or_failed() {
        assert_eq!(
            update_row_state(&newer(), None),
            UpdateRowState {
                state: "ready",
                pct: None,
                error: None
            }
        );
        let running = InstallInfo {
            id: "update:spotter".into(),
            done: 1_375_000_000,
            total: 2_750_000_000,
            error: None,
        };
        assert_eq!(
            update_row_state(&newer(), Some(&running)),
            UpdateRowState {
                state: "installing",
                pct: Some(50),
                error: None
            }
        );
        let other = InstallInfo {
            id: "pack:people".into(),
            done: 1,
            total: 2,
            error: None,
        };
        assert_eq!(update_row_state(&newer(), Some(&other)).state, "waiting");
        let failed_elsewhere = InstallInfo {
            error: Some("x".into()),
            ..other
        };
        assert_eq!(
            update_row_state(&newer(), Some(&failed_elsewhere)).state,
            "ready",
            "an old failure elsewhere does not block"
        );
        let failed = InstallInfo {
            error: Some("Not enough disk space".into()),
            ..running
        };
        let state = update_row_state(&newer(), Some(&failed));
        assert_eq!(state.state, "failed");
        assert_eq!(state.error.as_deref(), Some("Not enough disk space"));
        assert!(update_installing(Some(&InstallInfo {
            id: "update:decider".into(),
            done: 0,
            total: 1,
            error: None
        })));
        assert!(!update_installing(Some(&InstallInfo {
            id: "decider".into(),
            done: 0,
            total: 1,
            error: None
        })));
    }

    #[test]
    fn only_newer_and_changed_models_wait_for_a_dot_a_variant_is_just_offered() {
        assert_eq!(waiting_count(&[newer(), changed(), smaller()]), 2);
        assert_eq!(waiting_count(&[smaller()]), 0);
        assert_eq!(waiting_count(&[]), 0);
        assert!(settings_dot(Some(&Status {
            model_updates: Some(1),
            ..Status::default()
        })));
        assert!(!settings_dot(Some(&Status {
            model_updates: Some(0),
            ..Status::default()
        })));
        assert!(!settings_dot(None));
    }

    #[test]
    fn the_card_view_orders_newer_first_and_says_updated_once_the_list_is_clear() {
        let now = 1_800_000_000_000.0;
        let snapshot = ModelUpdates {
            enabled: true,
            checking: false,
            checked_at: Some(now / 1000.0 - 3.0 * 3600.0),
            error: None,
            updates: vec![smaller(), changed(), newer()],
            waiting: 2,
            updated: None,
        };
        let view = updates_view(Some(&snapshot), None, now);
        assert_eq!(
            view.rows
                .iter()
                .map(|row| row.update.kind.as_str())
                .collect::<Vec<_>>(),
            ["newer_version", "changed", "new_variant"]
        );
        assert_eq!(view.checked, "Last checked 3 hours ago");
        assert!(!view.up_to_date);
        assert_eq!(view.updated, None);
        let done = updates_view(
            Some(&ModelUpdates {
                updates: Vec::new(),
                updated: Some(ModelUpdated {
                    model: "spotter".into(),
                    name: "Conrod Spotter".into(),
                    to: "v5-q8_0".into(),
                    at: now / 1000.0 - 60.0,
                }),
                ..snapshot.clone()
            }),
            None,
            now,
        );
        assert_eq!(
            done.updated.as_deref(),
            Some("Updated to Conrod Spotter version 5.")
        );
        assert!(done.up_to_date);
        let old = updates_view(
            Some(&ModelUpdates {
                updates: Vec::new(),
                updated: Some(ModelUpdated {
                    model: "spotter".into(),
                    name: "Conrod Spotter".into(),
                    to: "v5-q8_0".into(),
                    at: now / 1000.0 - 3.0 * 86400.0,
                }),
                ..snapshot.clone()
            }),
            None,
            now,
        );
        assert_eq!(old.updated, None, "yesterday's news is not repeated");
        assert_eq!(
            updated_line(Some(&ModelUpdated {
                model: "decider".into(),
                name: "Conrod Decider".into(),
                to: "odd".into(),
                at: 0.0,
            })),
            Some("Updated to Conrod Decider.".to_string())
        );
        assert_eq!(updated_line(None), None);
        let failed = updates_view(
            Some(&ModelUpdates {
                updates: Vec::new(),
                error: Some(
                    "Could not reach Hugging Face to check for model updates (offline).".into(),
                ),
                ..snapshot.clone()
            }),
            None,
            now,
        );
        assert!(failed
            .error
            .as_deref()
            .unwrap()
            .contains("Could not reach Hugging Face"));
        assert!(!failed.up_to_date);
        assert_eq!(updates_view(None, None, now).checked, "Not checked yet");
        assert!(
            !updates_view(
                Some(&ModelUpdates {
                    enabled: false,
                    ..snapshot
                }),
                None,
                now
            )
            .enabled
        );
    }
}
