//! The Export sheet: what goes into the files of an album, and how it went.

use conrod_engine::verdict::Verdict;
use serde::Deserialize;

use crate::activity_error::split_write_failure;
use crate::engine_text::engine_text_str;
use crate::i18n::{fmt_number, t, tn};
use crate::programs::Programs;
use crate::types::Task;

/// What an export would put into each file of an album (`write_preview`).
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct Preview {
    pub photos: Vec<Photo>,
    /// How many files it changes; none while nobody has looked into them.
    pub changed: Option<usize>,
    /// How many photos get an .xmp file beside them. The others carry it inside.
    pub beside: usize,
    /// Whether stars and colour labels are written at all.
    pub stars: bool,
    pub label: bool,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
pub struct Photo {
    pub id: i64,
    /// Its path inside the album's folder.
    pub name: String,
    #[serde(default)]
    pub thumb: Option<String>,
    pub verdict: Verdict,
    #[serde(default)]
    pub stars: Option<i64>,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub keywords: Vec<String>,
    #[serde(default)]
    pub caption: Option<String>,
    /// Whether its file changes; none while nobody has looked into it.
    #[serde(default)]
    pub change: Option<bool>,
    /// What another program said there, which an export leaves alone.
    #[serde(default)]
    pub keeps: Vec<String>,
}

/// Which photos the list shows.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum View {
    /// Those whose file changes.
    Changes,
    #[default]
    All,
}

impl View {
    pub const EACH: [View; 2] = [View::Changes, View::All];

    pub fn id(self) -> &'static str {
        match self {
            View::Changes => "changes",
            View::All => "all",
        }
    }

    pub fn parse(id: &str) -> View {
        if id == "changes" {
            View::Changes
        } else {
            View::All
        }
    }
}

/// One photo as its row says it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub file: String,
    /// The stars it has, and those it does not.
    pub lit: String,
    pub unlit: String,
    pub rejected: bool,
    /// The stars in the file are another program's and stay.
    pub stars_kept: bool,
    pub label: String,
    pub label_kept: bool,
    pub words: String,
    /// All of it, for the pointer.
    pub tip: String,
}

fn count(n: usize) -> String {
    fmt_number(n as f64)
}

/// What each view is called, in [`View::EACH`]'s order: how many files change,
/// once that is known, and how many photos there are.
pub fn view_labels(changed: Option<usize>, photos: usize) -> [String; 2] {
    [
        match changed {
            Some(n) => t("To write {n}", Some(&[("n", count(n))]), None),
            None => t("To write", None, None),
        },
        t("All {n}", Some(&[("n", count(photos))]), None),
    ]
}

impl Preview {
    fn having(&self, verdict: Verdict) -> usize {
        self.photos
            .iter()
            .filter(|photo| photo.verdict == verdict)
            .count()
    }

    /// "Bathurst · 421 keepers · 77 rejected · 1,643 undecided".
    pub fn lede(&self, album: &str) -> String {
        if self.photos.is_empty() {
            return album.to_string();
        }
        let keepers = self.having(Verdict::Keeper);
        let rejected = self.having(Verdict::Rejected);
        let undecided = self.photos.len() - keepers - rejected;
        let counts = [
            tn(
                "{n} keeper",
                "{n} keepers",
                keepers as f64,
                Some(&[("n", count(keepers))]),
                None,
            ),
            t("{n} rejected", Some(&[("n", count(rejected))]), None),
            t("{n} undecided", Some(&[("n", count(undecided))]), None),
        ];
        format!("{album} · {}", counts.join(" · "))
    }

    /// The places in `photos` a view shows.
    pub fn shown(&self, view: View) -> Vec<usize> {
        let photos = self.photos.iter().enumerate();
        match view {
            View::All => photos.map(|(at, _)| at).collect(),
            View::Changes => photos
                .filter(|(_, photo)| photo.change == Some(true))
                .map(|(at, _)| at)
                .collect(),
        }
    }

    /// The button's words.
    pub fn action(&self) -> String {
        match self.changed {
            None | Some(0) => t("Export", None, None),
            Some(n) => tn(
                "Export {n} file",
                "Export {n} files",
                n as f64,
                Some(&[("n", count(n))]),
                None,
            ),
        }
    }

    /// Whether there is anything to do, as far as is known.
    pub fn worth_it(&self) -> bool {
        !self.photos.is_empty() && self.changed != Some(0)
    }

    /// Where it goes.
    pub fn place(&self) -> String {
        let inside = self.photos.len().saturating_sub(self.beside);
        if inside == 0 {
            return t(
                "Each photo gets an .xmp file beside it. The photos themselves stay as they are.",
                None,
                None,
            );
        }
        if self.beside == 0 {
            return t(
                "It goes inside each photo's own file. The pictures stay as they are.",
                None,
                None,
            );
        }
        let beside = tn(
            "One photo gets an .xmp file beside it.",
            "{n} photos get an .xmp file beside them.",
            self.beside as f64,
            Some(&[("n", count(self.beside))]),
            None,
        );
        let inside = tn(
            "One carries it inside, as JPEGs do.",
            "{n} carry it inside, as JPEGs do.",
            inside as f64,
            Some(&[("n", count(inside))]),
            None,
        );
        format!(
            "{beside} {inside} {}",
            t("The pictures stay as they are.", None, None)
        )
    }
}

impl Photo {
    fn keeps(&self, what: &str) -> bool {
        self.keeps.iter().any(|kept| kept == what)
    }

    pub fn line(&self) -> Line {
        let cut = self.name.rfind(['/', '\\']);
        let file = cut.map_or(self.name.as_str(), |cut| &self.name[cut + 1..]);
        let rejected = self.verdict == Verdict::Rejected;
        let stars = if rejected {
            0
        } else {
            self.stars.unwrap_or(0).clamp(0, 5) as usize
        };
        let words = self.keywords.join(", ");
        let mut tip = Vec::new();
        if cut.is_some() {
            tip.push(self.name.clone());
        }
        if !words.is_empty() {
            tip.push(words.clone());
        }
        if let Some(caption) = self
            .caption
            .as_deref()
            .filter(|caption| !caption.is_empty())
        {
            tip.push(t(
                "Caption: {caption}",
                Some(&[("caption", caption.to_string())]),
                None,
            ));
        }
        let kept: Vec<String> = [
            ("rating", "stars"),
            ("label", "colour label"),
            ("caption", "caption"),
            ("flag", "flag"),
        ]
        .into_iter()
        .filter(|(what, _)| self.keeps(what))
        .map(|(_, word)| t(word, None, None))
        .collect();
        if !kept.is_empty() {
            tip.push(t(
                "Set in another program, so it stays: {what}",
                Some(&[("what", kept.join(", "))]),
                None,
            ));
        }
        Line {
            file: file.to_string(),
            lit: "★".repeat(stars),
            unlit: if stars > 0 {
                "★".repeat(5 - stars)
            } else {
                String::new()
            },
            rejected,
            stars_kept: self.keeps("rating"),
            label: self
                .label
                .as_deref()
                .map(|label| t(label, None, None))
                .unwrap_or_default(),
            label_kept: self.keeps("label"),
            words,
            tip: tip.join("\n"),
        }
    }
}

/// The reason of a failure without the system's number for it.
fn plain(reason: &str) -> &str {
    match reason.rfind(" (os error ") {
        Some(at) if reason.ends_with(')') => &reason[..at],
        _ => reason,
    }
}

/// How a write of an album's files ended, and whether that is bad news.
pub fn outcome(task: &Task) -> (String, bool) {
    // "225 of 2141 files written"
    let written: usize = task
        .detail
        .split_once(" of ")
        .and_then(|(n, _)| n.trim().parse().ok())
        .unwrap_or(0);
    let files = tn(
        "{n} file written",
        "{n} files written",
        written as f64,
        Some(&[("n", count(written))]),
        None,
    );
    match task.state.as_str() {
        "failed" => {
            let error = split_write_failure(task.error.as_deref());
            // The engine names the first and counts the others.
            let others = |rest: &str| rest.split(' ').next()?.parse::<usize>().ok();
            let (reason, more) = error
                .reason
                .rsplit_once(", and ")
                .and_then(|(reason, rest)| Some((reason, others(rest)?)))
                .unwrap_or((&error.reason, 0));
            let reason = engine_text_str(plain(reason));
            if error.path.is_empty() {
                return (reason, true);
            }
            let failed = tn(
                "one could not be: {reason}",
                "{n} could not be: {reason}",
                (more + 1) as f64,
                Some(&[("n", count(more + 1)), ("reason", reason)]),
                None,
            );
            (format!("{files}, {failed}"), true)
        }
        "cancelled" => (
            t("Stopped, {files}", Some(&[("files", files)]), None),
            false,
        ),
        _ if written == 0 => (t("Every file was up to date already", None, None), false),
        _ => (files, false),
    }
}

/// What becomes of an export in the programs that read the files: each by its
/// name. `follows` is Greycard's library being kept up to date, `bridge` the
/// plug-in being in Lightroom.
pub fn readers(programs: &Programs, follows: bool, bridge: bool) -> Vec<(String, String)> {
    let mut lines = Vec::new();
    if programs.greycard.found() {
        let line = if follows && programs.greycard.cli_found {
            t(
                "Its library has it as soon as the files are written.",
                None,
                None,
            )
        } else {
            t(
                "It reads the files when it next looks at the folder.",
                None,
                None,
            )
        };
        lines.push(("Greycard".to_string(), line));
    }
    if programs.lightroom.used() {
        let line = if bridge && programs.lightroom.plugin {
            t(
                "In Lightroom, choose Library > Plug-in Extras > Get results from Conrod.",
                None,
                None,
            )
        } else {
            t(
                "Photos you import get it at once. For those it has already, choose Metadata → Read Metadata from Files.",
                None,
                None,
            )
        };
        lines.push(("Lightroom".to_string(), line));
    }
    lines
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::__reset_for_tests;
    use serde_json::{json, Value};

    fn preview(value: Value) -> Preview {
        __reset_for_tests();
        serde_json::from_value(value).expect("the engine's shape")
    }

    fn album() -> Preview {
        preview(json!({
            "photos": [
                { "id": 1, "name": "IMG_1.CR3", "thumb": "/t/1.jpg", "verdict": "keeper",
                  "stars": 4, "label": "Blue", "keywords": ["Ford", "Pick"], "caption": null,
                  "change": true, "keeps": [] },
                { "id": 2, "name": "card a/IMG_2.CR3", "thumb": null, "verdict": "rejected",
                  "stars": null, "label": "Red", "keywords": [], "caption": null,
                  "change": false, "keeps": ["rating", "label"] },
                { "id": 3, "name": "IMG_3.CR3", "thumb": null, "verdict": "undecided",
                  "stars": null, "label": null, "keywords": [], "caption": "Out lap",
                  "change": false, "keeps": [] },
            ],
            "changed": 1, "beside": 3, "stars": true, "label": true, "caption": true,
        }))
    }

    #[test]
    fn the_sheet_counts_what_the_wall_counts_and_what_an_export_changes() {
        let album = album();
        assert_eq!(
            album.lede("Bathurst"),
            "Bathurst · 1 keeper · 1 rejected · 1 undecided"
        );
        assert_eq!(
            view_labels(album.changed, 1284),
            ["To write 1", "All 1,284"]
        );
        assert_eq!(view_labels(None, 3), ["To write", "All 3"]);
        assert_eq!(album.shown(View::Changes), [0]);
        assert_eq!(album.shown(View::All), [0, 1, 2]);
        assert_eq!(album.action(), "Export 1 file");
        assert!(album.worth_it());
        // Nobody has looked into the files yet.
        let early = Preview {
            changed: None,
            ..album.clone()
        };
        assert_eq!(early.action(), "Export");
        assert!(early.worth_it());
        let done = Preview {
            changed: Some(0),
            ..album
        };
        assert!(!done.worth_it());
        assert_eq!(done.action(), "Export");
        assert!(!Preview::default().worth_it());
        assert_eq!(Preview::default().lede("Bathurst"), "Bathurst");
    }

    #[test]
    fn a_row_says_what_goes_into_the_file_and_what_stays() {
        let album = album();
        let keeper = album.photos[0].line();
        assert_eq!((keeper.lit.as_str(), keeper.unlit.as_str()), ("★★★★", "★"));
        assert_eq!(
            (keeper.label.as_str(), keeper.words.as_str()),
            ("Blue", "Ford, Pick")
        );
        assert_eq!(keeper.tip, "Ford, Pick");
        let rejected = album.photos[1].line();
        assert!(rejected.rejected && rejected.stars_kept && rejected.label_kept);
        assert_eq!(rejected.file, "IMG_2.CR3");
        assert_eq!(
            rejected.tip,
            "card a/IMG_2.CR3\nSet in another program, so it stays: stars, colour label"
        );
        let plain = album.photos[2].line();
        assert_eq!((plain.lit.as_str(), plain.unlit.as_str()), ("", ""));
        assert_eq!(plain.tip, "Caption: Out lap");
    }

    #[test]
    fn the_place_tells_sidecars_from_files_that_carry_it() {
        let mut album = album();
        assert!(album
            .place()
            .starts_with("Each photo gets an .xmp file beside it."));
        album.beside = 2;
        assert_eq!(
            album.place(),
            "2 photos get an .xmp file beside them. One carries it inside, as JPEGs do. The pictures stay as they are."
        );
        album.beside = 0;
        assert!(album
            .place()
            .starts_with("It goes inside each photo's own file."));
    }

    #[test]
    fn an_export_says_how_it_ended() {
        __reset_for_tests();
        let said = |state: &str, detail: &str, error: Option<&str>| {
            outcome(&Task {
                state: state.into(),
                detail: detail.into(),
                error: error.map(str::to_string),
                ..Task::default()
            })
        };
        assert_eq!(
            said("done", "1225 of 2141 files written", None),
            ("1,225 files written".into(), false)
        );
        assert_eq!(
            said("done", "0 of 2141 files written", None),
            ("Every file was up to date already".into(), false)
        );
        assert_eq!(
            said("cancelled", "12 of 2141 files written", None),
            ("Stopped, 12 files written".into(), false)
        );
        let one = "/p/a.CR3: Permission denied (os error 13)";
        assert_eq!(
            said("failed", "1 of 2 files written", Some(one)),
            (
                "1 file written, one could not be: Permission denied".into(),
                true
            )
        );
        let gone = "/p/a.CR3: No such file or directory (os error 2), and 24 more like it. The others were not tried";
        assert_eq!(
            said("failed", "0 of 2141 files written", Some(gone)),
            (
                "0 files written, 25 could not be: No such file or directory".into(),
                true
            )
        );
        assert_eq!(
            said("failed", "", Some("ExifTool is missing")),
            ("ExifTool is missing".into(), true)
        );
    }

    #[test]
    fn only_the_programs_that_are_there_are_spoken_of() {
        __reset_for_tests();
        let mut programs = Programs::default();
        assert!(readers(&programs, true, true).is_empty());
        programs.greycard.cli_found = true;
        assert_eq!(readers(&programs, true, false).len(), 1);
        assert!(readers(&programs, true, false)[0]
            .1
            .starts_with("Its library has it"));
        assert!(readers(&programs, false, false)[0]
            .1
            .starts_with("It reads the files"));
        programs.lightroom.asked = true;
        let lines = readers(&programs, true, false);
        assert_eq!(lines[1].0, "Lightroom");
        assert!(lines[1].1.contains("Read Metadata from Files"));
        // The bridge set on where no plug-in can be says nothing of it.
        assert!(readers(&programs, true, true)[1]
            .1
            .contains("Read Metadata from Files"));
        programs.lightroom.plugin = true;
        assert!(readers(&programs, true, true)[1]
            .1
            .contains("Get results from Conrod"));
    }
}
