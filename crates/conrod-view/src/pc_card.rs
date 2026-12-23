//! The "On this PC" card in the words it shows: one status line saying what
//! Conrod is doing right now, and one row per built-in model (Spotter and
//! Decider) with its size, one status chip and one action.
//!
//! Every fact comes from the engine's `models_status` (the model rows and the
//! `sizes` block read from the models manifest); nothing is written down here.
//! The Slint card only lays the answers out.

use serde_json::Value;

use crate::ai_card::{download_progress, pack_size_words, vram_words, DownloadProgress};
use crate::i18n::t;
use crate::model_size::{size_name, size_option, SIZES};
use crate::types::ModelSizeModel;

/// The two built-in models.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Model {
    Spotter,
    Decider,
}

impl Model {
    pub fn name(self) -> String {
        match self {
            Model::Spotter => t("Spotter", None, None),
            Model::Decider => t("Decider", None, None),
        }
    }

    pub fn role(self) -> String {
        match self {
            Model::Spotter => t("Says what each subject is", None, None),
            Model::Decider => t("Says what is happening", None, None),
        }
    }
}

/// Where a model stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    NotOut,
    Downloading,
    Failed,
    Missing,
    /// On this PC but switched off.
    Ready,
    InUse,
}

/// What one row is built from.
#[derive(Debug, Clone, Copy)]
pub struct ModelInput<'a> {
    pub model: Model,
    pub available: bool,
    /// The engine's row says its files are on this PC.
    pub downloaded: bool,
    /// Downloaded and switched on.
    pub on: bool,
    pub running: bool,
    /// The size being fetched, when the install id says which.
    pub installing: Option<&'a str>,
    pub progress: Option<&'a DownloadProgress>,
    /// Bytes per second of the running download.
    pub rate: Option<f64>,
    pub failed: Option<&'a str>,
    /// Another download is running, so a new one waits.
    pub busy: bool,
    /// Why this card cannot hold the model, when it cannot.
    pub no_room: Option<&'a str>,
    pub sizes: Option<&'a ModelSizeModel>,
    /// The size the saved choice comes to on this card.
    pub target: Option<&'a str>,
    /// The engine row's own figures, for a model with no size facts.
    pub engine_download: f64,
    pub engine_vram: f64,
}

/// The small "remove the other size" action of a row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoveView {
    pub size: &'static str,
    pub label: String,
}

/// One model row, in words.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelView {
    pub phase: Phase,
    pub name: String,
    pub role: String,
    /// The size the facts describe, lower case ("best quality"), or empty.
    pub size_word: String,
    pub detail: String,
    pub chip: String,
    /// "ok", "amber", "warn" or "off".
    pub tone: &'static str,
    /// "", "download", "retry" or "cancel".
    pub action: &'static str,
    pub action_label: String,
    pub action_disabled: bool,
    pub show_switch: bool,
    pub pct: Option<i64>,
    pub progress_known: bool,
    /// "1.10 GB of 2.62 GB · 42% · 18 MB/s".
    pub progress_text: String,
    pub rate_words: String,
    pub remove: Option<RemoveView>,
}

fn lower(text: String) -> String {
    text.to_lowercase()
}

/// "18 MB/s", "1.4 MB/s", "640 KB/s": a download speed in plain words.
pub fn rate_words(bytes_per_second: f64) -> String {
    if !bytes_per_second.is_finite() || bytes_per_second < 1.0 {
        return String::new();
    }
    let mb = bytes_per_second / 1e6;
    if mb >= 10.0 {
        t("{n} MB/s", Some(&[("n", format!("{:.0}", mb))]), None)
    } else if mb >= 1.0 {
        t("{n} MB/s", Some(&[("n", format!("{:.1}", mb))]), None)
    } else {
        t(
            "{n} KB/s",
            Some(&[("n", format!("{:.0}", bytes_per_second / 1e3))]),
            None,
        )
    }
}

/// A download's speed, smoothed over the polls the card makes.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RateTracker {
    last: Option<(String, f64, i64)>,
    bytes_per_second: Option<f64>,
}

impl RateTracker {
    /// A reading of the running install: its id, bytes done and the clock in
    /// milliseconds. A new id or a counter that went back starts over.
    pub fn sample(&mut self, id: &str, done: i64, now_ms: f64) -> Option<f64> {
        if let Some((last_id, last_ms, last_done)) = &self.last {
            if last_id == id && done >= *last_done {
                let seconds = (now_ms - last_ms) / 1000.0;
                if seconds >= 0.2 {
                    let fresh = (done - last_done) as f64 / seconds;
                    self.bytes_per_second = Some(match self.bytes_per_second {
                        Some(old) => old * 0.5 + fresh * 0.5,
                        None => fresh,
                    });
                    self.last = Some((id.to_string(), now_ms, done));
                }
                return self.bytes_per_second;
            }
        }
        self.bytes_per_second = None;
        self.last = Some((id.to_string(), now_ms, done));
        None
    }

    /// No install is running: forget the speed.
    pub fn clear(&mut self) {
        self.last = None;
        self.bytes_per_second = None;
    }

    pub fn rate(&self) -> Option<f64> {
        self.bytes_per_second
    }
}

/// Which size an install id fetches ("size:spotter:best" is "best").
pub fn installing_size(install_id: &str) -> Option<&'static str> {
    let size = install_id.strip_prefix("size:")?.split(':').nth(1)?;
    SIZES.iter().copied().find(|known| *known == size)
}

fn size_facts(download: f64, vram: f64, with_download: bool) -> Vec<String> {
    let mut parts = Vec::new();
    if with_download && download > 0.0 {
        parts.push(t(
            "{size} download",
            Some(&[("size", pack_size_words(download))]),
            None,
        ));
    }
    if vram > 0.0 {
        parts.push(t(
            "needs {size} video memory",
            Some(&[("size", vram_words(vram))]),
            None,
        ));
    }
    parts
}

/// One built-in model's row.
pub fn model_view(input: &ModelInput<'_>) -> ModelView {
    let name = input.model.name();
    let role = input.model.role();
    let sizes = input.sizes;
    let target_option = input.target.and_then(|size| size_option(sizes, size));
    let any_installed = sizes.is_some_and(|model| model.options.iter().any(|o| o.installed));
    let on_disk = input.downloaded || any_installed;

    let phase = if !input.available {
        Phase::NotOut
    } else if input.running {
        Phase::Downloading
    } else if input.failed.is_some() && !on_disk {
        Phase::Failed
    } else if !on_disk {
        Phase::Missing
    } else if input.on {
        Phase::InUse
    } else {
        Phase::Ready
    };

    let active = sizes
        .and_then(|model| model.active.as_deref())
        .filter(|size| SIZES.contains(size));
    let shown: Option<&str> = match phase {
        Phase::Downloading => input.installing.or(input.target),
        Phase::Ready | Phase::InUse => active.or(input.target),
        _ => input.target,
    };
    let option = shown.and_then(|size| size_option(sizes, size));
    let size_word = shown
        .map(|size| lower(size_name(Some(size))))
        .unwrap_or_default();

    let (download, vram) = match option {
        Some(option) => (
            crate::model_size::size_download_bytes(Some(option)),
            option.vram_bytes as f64,
        ),
        None => (input.engine_download, input.engine_vram),
    };

    let detail = match phase {
        Phase::NotOut => t("Not out yet", None, None),
        _ => {
            let mut parts: Vec<String> = Vec::new();
            if let Some(size) = shown {
                parts.push(size_name(Some(size)));
            }
            let with_download =
                matches!(phase, Phase::Missing | Phase::Downloading | Phase::Failed);
            if let (Some(reason), true) = (
                input.no_room,
                matches!(phase, Phase::Missing | Phase::Failed),
            ) {
                parts.push(reason.to_string());
            } else {
                parts.extend(size_facts(download, vram, with_download));
            }
            // A different size is what the choice asks for, and it is not here.
            if matches!(phase, Phase::Ready | Phase::InUse) {
                if let (Some(target), Some(option)) = (input.target, target_option) {
                    if Some(target) != shown && !option.installed {
                        parts.push(t(
                            "{name} not downloaded",
                            Some(&[("name", size_name(Some(target)))]),
                            None,
                        ));
                    }
                }
            }
            parts.join(" · ")
        }
    };

    let (chip, tone): (String, &'static str) = match phase {
        Phase::NotOut => (t("Not out yet", None, None), "off"),
        Phase::Downloading => (
            match input.progress.and_then(|progress| progress.pct) {
                Some(pct) => t(
                    "Downloading {pct}%",
                    Some(&[("pct", pct.to_string())]),
                    None,
                ),
                None => t("Downloading", None, None),
            },
            "amber",
        ),
        Phase::Failed => (t("Download failed", None, None), "warn"),
        Phase::Missing => (t("Not downloaded", None, None), "off"),
        Phase::Ready => (t("Ready", None, None), "off"),
        Phase::InUse => (t("In use", None, None), "ok"),
    };

    let missing_target = matches!(phase, Phase::Ready | Phase::InUse)
        && target_option.is_some_and(|option| !option.installed && option.fits != Some(false));
    let blocked = input.busy || input.no_room.is_some();
    let (action, action_label, action_disabled): (&'static str, String, bool) = match phase {
        Phase::Downloading => ("cancel", t("Cancel", None, None), false),
        Phase::Failed => ("retry", t("Try again", None, None), blocked),
        Phase::Missing => ("download", t("Download", None, None), blocked),
        _ if missing_target => ("download", t("Download", None, None), input.busy),
        _ => ("", String::new(), false),
    };

    let progress_known = input.progress.is_some_and(|progress| progress.known);
    let rate = input.rate.map(rate_words).unwrap_or_default();
    let progress_text = match input.progress {
        Some(progress) if matches!(phase, Phase::Downloading) => {
            if rate.is_empty() {
                progress.label.clone()
            } else {
                format!("{} · {}", progress.label, rate)
            }
        }
        _ => String::new(),
    };

    let remove = remove_view(sizes);

    ModelView {
        phase,
        name,
        role,
        size_word,
        detail,
        chip,
        tone,
        action,
        action_label,
        action_disabled,
        show_switch: matches!(phase, Phase::Ready | Phase::InUse),
        pct: input.progress.and_then(|progress| progress.pct),
        progress_known,
        progress_text,
        rate_words: rate,
        remove,
    }
}

/// "Remove Smaller and faster · frees 1.9 GB": only when both sizes are on
/// this PC, and never the one in use.
fn remove_view(sizes: Option<&ModelSizeModel>) -> Option<RemoveView> {
    let model = sizes?;
    if model
        .options
        .iter()
        .filter(|option| option.installed)
        .count()
        < 2
    {
        return None;
    }
    let active = model
        .active
        .as_deref()
        .filter(|active| SIZES.contains(active))?;
    let other = SIZES.iter().copied().find(|size| *size != active)?;
    let freed = size_option(Some(model), other)
        .map(|option| option.download_bytes as f64)
        .unwrap_or(0.0);
    let label = if freed > 0.0 {
        t(
            "Remove {name} · frees {size}",
            Some(&[
                ("name", size_name(Some(other))),
                ("size", pack_size_words(freed)),
            ]),
            None,
        )
    } else {
        t(
            "Remove {name}",
            Some(&[("name", size_name(Some(other)))]),
            None,
        )
    };
    Some(RemoveView { size: other, label })
}

/// The status line: what Conrod is doing right now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusLine {
    pub text: String,
    /// "ok", "amber", "warn" or "off".
    pub tone: &'static str,
}

fn model_phrase(view: &ModelView, spotter: bool) -> String {
    let name = view.name.clone();
    match view.phase {
        Phase::InUse => {
            let key = match (spotter, view.size_word.is_empty()) {
                (true, false) => "Using {name} ({size}) to find cars",
                (true, true) => "Using {name} to find cars",
                (false, false) => "Using {name} ({size}) to make the call",
                (false, true) => "Using {name} to make the call",
            };
            t(
                key,
                Some(&[("name", name), ("size", view.size_word.clone())]),
                None,
            )
        }
        Phase::Ready => t("{name} is switched off", Some(&[("name", name)]), None),
        Phase::Missing => t("{name} not downloaded", Some(&[("name", name)]), None),
        Phase::NotOut => t("{name} is not out yet", Some(&[("name", name)]), None),
        Phase::Failed => t("{name} download failed", Some(&[("name", name)]), None),
        Phase::Downloading => {
            let mut parts = vec![t("Downloading {name}", Some(&[("name", name)]), None)];
            if let Some(pct) = view.pct {
                parts.push(format!("{pct}%"));
            }
            if !view.rate_words.is_empty() {
                parts.push(view.rate_words.clone());
            }
            parts.join(" · ")
        }
    }
}

/// One line for the card: "Using Spotter (best quality) to find cars ·
/// Decider not downloaded".
pub fn status_line(spotter: &ModelView, decider: &ModelView) -> StatusLine {
    let tone = if matches!(spotter.phase, Phase::Downloading)
        || matches!(decider.phase, Phase::Downloading)
    {
        "amber"
    } else if matches!(spotter.phase, Phase::Failed) || matches!(decider.phase, Phase::Failed) {
        "warn"
    } else if matches!(spotter.phase, Phase::InUse) || matches!(decider.phase, Phase::InUse) {
        "ok"
    } else {
        "off"
    };
    let text = if matches!(spotter.phase, Phase::Missing) && matches!(decider.phase, Phase::Missing)
    {
        t(
            "Nothing downloaded yet · Download Spotter to read photos on this PC",
            None,
            None,
        )
    } else if matches!(spotter.phase, Phase::InUse) && matches!(decider.phase, Phase::InUse) {
        if spotter.size_word == decider.size_word && !spotter.size_word.is_empty() {
            t(
                "Using Spotter and Decider ({size})",
                Some(&[("size", spotter.size_word.clone())]),
                None,
            )
        } else {
            t(
                "Using {a} and {b}",
                Some(&[
                    ("a", sized_name(&spotter.name, &spotter.size_word)),
                    ("b", sized_name(&decider.name, &decider.size_word)),
                ]),
                None,
            )
        }
    } else {
        format!(
            "{} · {}",
            model_phrase(spotter, true),
            model_phrase(decider, false)
        )
    };
    StatusLine { text, tone }
}

fn sized_name(name: &str, size_word: &str) -> String {
    if size_word.is_empty() {
        name.to_string()
    } else {
        format!("{name} ({size_word})")
    }
}

/// The progress of a running install, as the card reads it.
pub fn progress_of(done: i64, total: i64) -> DownloadProgress {
    download_progress(done as f64, total as f64)
}

/// The size words under the Automatic choice: "Picks Best quality for this
/// card." The choice, then what it comes to.
pub fn size_hint(choice: &str, resolved: Option<&str>, fits: bool) -> String {
    match (choice, resolved) {
        ("auto", Some(size)) => t(
            "Picks what fits this card: {name}.",
            Some(&[("name", size_name(Some(size)))]),
            None,
        ),
        ("auto", None) => t("Neither size fits this card right now.", None, None),
        (_, Some(_)) if !fits => t(
            "Needs more video memory than this card has free.",
            None,
            None,
        ),
        _ => String::new(),
    }
}

/// The reader packs that exist, and the names of those that do not yet.
pub fn split_packs(rows: &[Value]) -> (Vec<&Value>, Vec<String>) {
    let mut out = Vec::new();
    let mut later = Vec::new();
    for row in crate::ai_card::reader_packs(rows) {
        let known = row.get("published").and_then(Value::as_bool) != Some(false)
            && row.get("available").and_then(Value::as_bool) != Some(false);
        if known {
            out.push(row);
        } else if let Some(name) = row.get("name").and_then(Value::as_str) {
            later.push(name.to_string());
        }
    }
    (out, later)
}

/// "Coming later: People, Sport, Wildlife", or nothing when every pack is out.
pub fn coming_later(names: &[String]) -> String {
    if names.is_empty() {
        return String::new();
    }
    t(
        "Coming later: {names}",
        Some(&[("names", names.join(", "))]),
        None,
    )
}

/// The updates footer: "Up to date · Last checked 9 hours ago".
pub fn updates_footer(checking: bool, up_to_date: bool, checked: &str) -> String {
    if checking {
        t("Checking for updates…", None, None)
    } else if up_to_date {
        t(
            "Up to date · {checked}",
            Some(&[("checked", checked.to_string())]),
            None,
        )
    } else {
        checked.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::ModelSizeOption;
    use serde_json::json;

    fn option(size: &str, installed: bool, download: i64, vram: i64) -> ModelSizeOption {
        ModelSizeOption {
            size: size.into(),
            installed,
            download_bytes: download,
            missing_bytes: if installed { 0 } else { download },
            vram_bytes: vram,
            fits: Some(true),
            progress_id: format!("size:x:{size}"),
        }
    }

    fn model(active: Option<&str>, best: bool, small: bool) -> ModelSizeModel {
        ModelSizeModel {
            id: "spotter".into(),
            active: active.map(str::to_string),
            recommended: Some("best".into()),
            install: Some("best".into()),
            options: vec![
                option("best", best, 2_000_000_000, 3_758_096_384),
                option("small", small, 1_900_000_000, 3_000_000_000),
            ],
        }
    }

    fn input<'a>(model: Model, sizes: Option<&'a ModelSizeModel>) -> ModelInput<'a> {
        ModelInput {
            model,
            available: true,
            downloaded: false,
            on: false,
            running: false,
            installing: None,
            progress: None,
            rate: None,
            failed: None,
            busy: false,
            no_room: None,
            sizes,
            target: Some("best"),
            engine_download: 0.0,
            engine_vram: 0.0,
        }
    }

    fn in_use(model: Model, sizes: &ModelSizeModel) -> ModelView {
        model_view(&ModelInput {
            downloaded: true,
            on: true,
            ..input(model, Some(sizes))
        })
    }

    fn missing(model: Model, sizes: &ModelSizeModel) -> ModelView {
        model_view(&input(model, Some(sizes)))
    }

    #[test]
    fn status_line_spotter_only() {
        let spot = model(Some("best"), true, false);
        let dec = model(None, false, false);
        let line = status_line(
            &in_use(Model::Spotter, &spot),
            &missing(Model::Decider, &dec),
        );
        assert_eq!(
            line.text,
            "Using Spotter (best quality) to find cars · Decider not downloaded"
        );
        assert_eq!(line.tone, "ok");
    }

    #[test]
    fn status_line_both_ready() {
        let spot = model(Some("best"), true, false);
        let dec = model(Some("best"), true, false);
        let line = status_line(
            &in_use(Model::Spotter, &spot),
            &in_use(Model::Decider, &dec),
        );
        assert_eq!(line.text, "Using Spotter and Decider (best quality)");
        assert_eq!(line.tone, "ok");

        let small = model(Some("small"), false, true);
        let line = status_line(
            &in_use(Model::Spotter, &spot),
            &in_use(Model::Decider, &small),
        );
        assert_eq!(
            line.text,
            "Using Spotter (best quality) and Decider (smaller and faster)"
        );
    }

    #[test]
    fn status_line_names_the_download_with_its_progress_and_speed() {
        let spot = model(None, false, false);
        let dec = model(None, false, false);
        let progress = progress_of(1_000, 4_000);
        let running = model_view(&ModelInput {
            running: true,
            installing: Some("best"),
            progress: Some(&progress),
            rate: Some(18_400_000.0),
            ..input(Model::Spotter, Some(&spot))
        });
        assert_eq!(running.chip, "Downloading 25%");
        assert_eq!(running.action, "cancel");
        assert_eq!(running.action_label, "Cancel");
        assert!(
            running.progress_text.ends_with("· 18 MB/s"),
            "{}",
            running.progress_text
        );
        let line = status_line(&running, &missing(Model::Decider, &dec));
        assert_eq!(
            line.text,
            "Downloading Spotter · 25% · 18 MB/s · Decider not downloaded"
        );
        assert_eq!(line.tone, "amber");
    }

    #[test]
    fn status_line_when_the_decider_is_missing_and_nothing_is_downloaded() {
        let none = model(None, false, false);
        let line = status_line(
            &missing(Model::Spotter, &none),
            &missing(Model::Decider, &none),
        );
        assert_eq!(
            line.text,
            "Nothing downloaded yet · Download Spotter to read photos on this PC"
        );
        assert_eq!(line.tone, "off");
        let spot = model(Some("small"), false, true);
        let off = model_view(&ModelInput {
            downloaded: true,
            on: false,
            ..input(Model::Spotter, Some(&spot))
        });
        assert_eq!(off.chip, "Ready");
        assert!(off.show_switch);
        let line = status_line(&off, &missing(Model::Decider, &none));
        assert_eq!(
            line.text,
            "Spotter is switched off · Decider not downloaded"
        );
    }

    #[test]
    fn a_failed_download_offers_try_again() {
        let none = model(None, false, false);
        let view = model_view(&ModelInput {
            failed: Some("No disk space"),
            ..input(Model::Decider, Some(&none))
        });
        assert_eq!(view.phase, Phase::Failed);
        assert_eq!(view.action, "retry");
        assert_eq!(view.chip, "Download failed");
        assert_eq!(view.tone, "warn");
    }

    #[test]
    fn a_row_states_the_facts_of_its_size_once() {
        let none = model(None, false, false);
        let view = missing(Model::Decider, &none);
        assert_eq!(view.chip, "Not downloaded");
        assert_eq!(view.action, "download");
        assert_eq!(
            view.detail,
            "Best quality · 2.0 GB download · needs 3.5 GB video memory"
        );
        assert!(!view.show_switch);

        let spot = model(Some("best"), true, false);
        let ready = in_use(Model::Spotter, &spot);
        assert_eq!(ready.detail, "Best quality · needs 3.5 GB video memory");
        assert_eq!(ready.action, "", "nothing to press once it is in use");
        assert!(
            ready.remove.is_none(),
            "one size on disk: nothing to remove"
        );
    }

    #[test]
    fn a_card_that_cannot_hold_the_model_says_why_and_blocks_the_download() {
        let none = model(None, false, false);
        let view = model_view(&ModelInput {
            no_room: Some("Needs 3.5 GB of video memory, has 2.0 GB."),
            ..input(Model::Spotter, Some(&none))
        });
        assert!(view.action_disabled);
        assert!(view.detail.contains("has 2.0 GB"), "{}", view.detail);
    }

    #[test]
    fn the_other_size_is_removable_only_with_both_on_disk() {
        let both = model(Some("best"), true, true);
        let view = in_use(Model::Spotter, &both);
        let remove = view.remove.expect("both sizes are on this PC");
        assert_eq!(remove.size, "small");
        assert_eq!(remove.label, "Remove Smaller and faster · frees 1.9 GB");
    }

    #[test]
    fn a_choice_that_is_not_on_disk_offers_its_download_beside_the_size_in_use() {
        let small_only = model(Some("small"), false, true);
        let view = in_use(Model::Spotter, &small_only);
        assert_eq!(view.chip, "In use");
        assert_eq!(view.action, "download");
        assert!(
            view.detail.starts_with("Smaller and faster"),
            "{}",
            view.detail
        );
        assert!(
            view.detail.ends_with("Best quality not downloaded"),
            "{}",
            view.detail
        );
    }

    #[test]
    fn a_model_with_no_source_is_not_out_yet() {
        let view = model_view(&ModelInput {
            available: false,
            ..input(Model::Decider, None)
        });
        assert_eq!(view.chip, "Not out yet");
        assert_eq!(view.action, "");
    }

    #[test]
    fn rate_is_smoothed_and_resets_with_a_new_download() {
        let mut tracker = RateTracker::default();
        assert_eq!(tracker.sample("size:spotter:best", 0, 0.0), None);
        let first = tracker
            .sample("size:spotter:best", 20_000_000, 1000.0)
            .unwrap();
        assert!((first - 20_000_000.0).abs() < 1.0);
        let second = tracker
            .sample("size:spotter:best", 30_000_000, 2000.0)
            .unwrap();
        assert!((second - 15_000_000.0).abs() < 1.0, "{second}");
        assert_eq!(tracker.sample("pack:vehicles", 10, 3000.0), None);
        assert_eq!(rate_words(18_400_000.0), "18 MB/s");
        assert_eq!(rate_words(1_460_000.0), "1.5 MB/s");
        assert_eq!(rate_words(640_000.0), "640 KB/s");
        assert_eq!(rate_words(0.0), "");
    }

    #[test]
    fn install_ids_name_their_size() {
        assert_eq!(installing_size("size:spotter:best"), Some("best"));
        assert_eq!(installing_size("size:decider:small"), Some("small"));
        assert_eq!(installing_size("pack:vehicles"), None);
        assert_eq!(installing_size("builtin-vision"), None);
    }

    #[test]
    fn unreleased_packs_collapse_into_one_coming_later_line() {
        let rows = vec![
            json!({"id": "pack:vehicles", "pack": "vehicles", "name": "Cars and bikes", "published": true}),
            json!({"id": "pack:people", "pack": "people", "name": "People", "published": false}),
            json!({"id": "pack:sport", "pack": "sport", "name": "Sport", "available": false}),
            json!({"id": "pack:wildlife", "pack": "wildlife", "name": "Wildlife", "published": false}),
        ];
        let (out, later) = split_packs(&rows);
        assert_eq!(out.len(), 1);
        assert_eq!(
            coming_later(&later),
            "Coming later: People, Sport, Wildlife"
        );
        assert_eq!(coming_later(&[]), "", "every pack out: no line");
    }

    #[test]
    fn the_updates_footer_is_one_short_line() {
        assert_eq!(
            updates_footer(false, true, "Last checked 9 hours ago"),
            "Up to date · Last checked 9 hours ago"
        );
        assert_eq!(updates_footer(true, true, "x"), "Checking for updates…");
        assert_eq!(
            updates_footer(false, false, "Last checked 9 hours ago"),
            "Last checked 9 hours ago"
        );
    }

    #[test]
    fn the_size_hint_says_what_automatic_picked() {
        assert_eq!(
            size_hint("auto", Some("best"), true),
            "Picks what fits this card: Best quality."
        );
        assert_eq!(size_hint("best", Some("best"), true), "");
        assert!(size_hint("best", Some("best"), false).starts_with("Needs more video memory"));
    }
}
