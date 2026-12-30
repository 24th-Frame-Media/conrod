//! What Conrod writes into a photo's file, and what it leaves alone.
//!
//! A RAW file gets a sidecar (`.xmp` beside it): that is where Greycard,
//! Lightroom and Bridge look, and the original stays untouched. A JPEG carries
//! its words inside, with the older IPTC and EXIF ones so that Photo Mechanic
//! sees them too.
//!
//! One rule goes for both: Conrod may replace what Conrod wrote, and what
//! anybody else wrote stands. [`Written`] is how a write tells the two apart.
//! It is kept with the photo's path and comes back with the next write.

use std::fs::{self, OpenOptions};
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::xmp::{self, Packet, Prop, Say};

/// `IMAGE_SUFFIXES`'s JPEG half, from `conrod/config.py`.
pub const JPEG_SUFFIXES: [&str; 2] = ["jpg", "jpeg"];

fn is_jpeg(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| JPEG_SUFFIXES.contains(&e.to_lowercase().as_str()))
}

/// The sidecar's name by Lightroom's convention: `IMG_1234.xmp`, not
/// `IMG_1234.CR3.xmp`.
pub fn sidecar_for(image: &Path) -> PathBuf {
    image.with_extension("xmp")
}

/// The sidecar that is there, whichever way its ending is written.
fn sidecar_there(image: &Path) -> Option<PathBuf> {
    ["xmp", "XMP"]
        .into_iter()
        .map(|ending| image.with_extension(ending))
        .find(|path| path.exists())
}

// --- what to say, and what may be said ---------------------------------------

/// What Conrod has to say of one photo.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Values {
    /// 1 to 5 stars, or -1 for a rejected photo.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rating: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub keywords: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
    /// Greycard's flag: `pick` or `reject`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub flag: Option<String>,
    /// The stars, or the reject, are the photographer's own, given in Conrod.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub by_hand: bool,
}

/// The values a file has one of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Rating,
    Label,
    Caption,
    Flag,
}

impl Kind {
    const ALL: [Kind; 4] = [Kind::Rating, Kind::Label, Kind::Caption, Kind::Flag];

    fn prop(self) -> Prop {
        match self {
            Kind::Rating => Prop::Rating,
            Kind::Label => Prop::Label,
            Kind::Caption => Prop::Caption,
            Kind::Flag => Prop::Flag,
        }
    }
}

impl Values {
    /// The value as a file has it; empty for none.
    fn of(&self, kind: Kind) -> String {
        match kind {
            Kind::Rating => self.rating.map(|r| r.to_string()).unwrap_or_default(),
            Kind::Label => self.label.clone().unwrap_or_default(),
            Kind::Caption => self.caption.clone().unwrap_or_default(),
            Kind::Flag => self.flag.clone().unwrap_or_default(),
        }
    }

    fn set(&mut self, kind: Kind, value: String) {
        let value = Some(value).filter(|value| !value.is_empty());
        match kind {
            Kind::Rating => self.rating = value.and_then(|value| value.parse().ok()),
            Kind::Label => self.label = value,
            Kind::Caption => self.caption = value,
            Kind::Flag => self.flag = value,
        }
    }
}

/// What may be done about one kind of value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    /// Conrod does not write it, and leaves what is there.
    Off,
    /// Written where the file has none, and over Conrod's own.
    Fill,
    /// Written over anybody's.
    Replace,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rules {
    pub rating: Rule,
    pub label: Rule,
    pub caption: Rule,
    pub flag: Rule,
    /// A RAW file's words go beside it rather than inside. Off, only a Canon
    /// RAW is written into: see [`Rules::beside`].
    pub sidecar: bool,
}

impl Rules {
    fn of(&self, kind: Kind) -> Rule {
        match kind {
            Kind::Rating => self.rating,
            Kind::Label => self.label,
            Kind::Caption => self.caption,
            Kind::Flag => self.flag,
        }
    }

    /// Whether this photo's words go into an XMP file beside it. A RAW of a
    /// maker other than Canon always has them there, whatever the settings say:
    /// writing inside one has not been shown to be safe.
    pub fn beside(&self, image: &Path) -> bool {
        let other_raw = crate::raw::is_raw(image) && !crate::raw::is_canon_raw(image);
        (self.sidecar || other_raw) && !is_jpeg(image)
    }
}

/// What the last write said, and which of it did not get into the file because
/// somebody else's word stands there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Written {
    #[serde(flatten)]
    pub said: Values,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept: Vec<Kind>,
    /// Keywords that were there before Conrod's, or were taken out after.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub kept_keywords: Vec<String>,
    /// When the file changed last, as that write left it, in Unix seconds.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub seen: Option<f64>,
}

impl Written {
    /// Whether writing `wanted` now would find nothing to do in a file that
    /// nobody has touched since.
    fn stands(&self, wanted: &Values, rules: &Rules) -> bool {
        self.said.keywords == wanted.keywords
            && Kind::ALL.into_iter().all(|kind| {
                let same = self.said.of(kind) == wanted.of(kind);
                let kept = self.kept.contains(&kind);
                match rules.of(kind) {
                    Rule::Off => true,
                    Rule::Fill if kept => kind != Kind::Rating || !self.is_older(wanted),
                    Rule::Fill => same,
                    Rule::Replace => same && (!kept || wanted.of(kind).is_empty()),
                }
            })
    }

    /// Whether the photographer gave the stars in `wanted` after this.
    fn is_older(&self, wanted: &Values) -> bool {
        wanted.by_hand && !(self.said.by_hand && self.said.rating == wanted.rating)
    }
}

/// What is known of the file from before.
#[derive(Debug, Clone, Default)]
pub struct Before {
    pub written: Option<Written>,
    /// When a Conrod that kept no [`Written`] last wrote it, in Unix seconds.
    pub at: Option<f64>,
    /// The stars the scan found on the photo, which Conrod has shown since.
    pub star: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Outcome {
    /// Where the words are: the sidecar, or the photo itself.
    pub target: PathBuf,
    /// Whether that file had to change.
    pub changed: bool,
    pub written: Written,
    /// Trouble carrying this write's marks into darktable's sidecar, when
    /// the photo has one of Conrod's making there: the write itself stands
    /// either way, and the record is exactly as it would be without
    /// darktable. Callers surface this once per photo.
    pub warning: Option<String>,
}

/// The marks a packet says, as darktable's sidecar is to carry them.
fn marks_of(packet: &Packet) -> crate::darktable::Marks {
    let rating = there(packet, Kind::Rating);
    let label = there(packet, Kind::Label);
    crate::darktable::Marks {
        rating: (!rating.is_empty()).then_some(rating),
        label: (!label.is_empty()).then_some(label),
        keywords: packet.keywords.clone().unwrap_or_default(),
        paths: packet.paths.clone().unwrap_or_default(),
    }
}

/// One value: what the file is to say now, if that is something else, and
/// whether somebody else's word stands.
struct Settling<'a> {
    rule: Rule,
    now: &'a str,
    wanted: &'a str,
    /// What the last write said, and whether that got into the file.
    was: Option<&'a str>,
    kept: bool,
    /// The value is the photographer's own and newer than the last write;
    /// the one the scan found in the file is older too.
    newer: bool,
    found: Option<&'a str>,
}

impl Settling<'_> {
    fn settle(&self) -> (Option<String>, bool) {
        let say = || (self.now != self.wanted).then(|| self.wanted.to_string());
        let ours = (!self.kept && self.was == Some(self.now))
            || (self.newer && self.found == Some(self.now));
        match self.rule {
            Rule::Off => (None, self.kept),
            Rule::Replace if !self.wanted.is_empty() => (say(), false),
            // Nothing to put in its place, so only Conrod's own goes.
            Rule::Replace => (say().filter(|_| ours), self.kept),
            Rule::Fill if self.now.is_empty() => {
                let taken_out = self.kept || self.was.is_some_and(|was| !was.is_empty());
                if taken_out && !self.newer {
                    (None, true)
                } else {
                    (say(), false)
                }
            }
            Rule::Fill if ours => (say(), false),
            Rule::Fill => (None, true),
        }
    }
}

/// The keywords: Conrod's old ones it no longer says go, its new ones come
/// after what is there.
fn settle_keywords(now: &[String], wanted: &[String], last: &Written) -> Vec<String> {
    let mine =
        |word: &String| last.said.keywords.contains(word) && !last.kept_keywords.contains(word);
    let mut list: Vec<String> = now
        .iter()
        .filter(|word| wanted.contains(word) || !mine(word))
        .cloned()
        .collect();
    for word in wanted {
        // One the last write put in and that is gone was taken out by hand.
        if !list.contains(word) && !last.said.keywords.contains(word) {
            list.push(word.clone());
        }
    }
    list
}

/// What to change in a file that says `now`, and what to remember of it.
fn plan(
    now: &Packet,
    wanted: &Values,
    rules: &Rules,
    last: Option<&Written>,
    star: Option<i64>,
) -> (Vec<(Prop, Say)>, Written) {
    let mut say = Vec::new();
    let mut next = Written {
        said: Values {
            keywords: wanted.keywords.clone(),
            by_hand: match (rules.rating, last) {
                (Rule::Off, Some(last)) => last.said.by_hand,
                _ => wanted.by_hand,
            },
            ..Values::default()
        },
        ..Written::default()
    };
    let found = star.map(|star| star.to_string());
    for kind in Kind::ALL {
        let was = last.map(|last| last.said.of(kind));
        let rule = rules.of(kind);
        let there = there(now, kind);
        let rating = kind == Kind::Rating;
        // A pick or a reject that goes against the stars somebody else gave is
        // left unsaid: Greycard would take the flag's word over theirs.
        let against = kind == Kind::Flag
            && next.kept.contains(&Kind::Rating)
            && (self::there(now, Kind::Rating) == "-1") != (wanted.rating == Some(-1));
        let say_now = if against {
            String::new()
        } else {
            wanted.of(kind)
        };
        let (value, keep) = Settling {
            rule,
            now: &there,
            wanted: &say_now,
            was: was.as_deref(),
            kept: last.is_some_and(|last| last.kept.contains(&kind)),
            newer: rating && last.map_or(wanted.by_hand, |last| last.is_older(wanted)),
            found: found.as_deref().filter(|_| rating),
        }
        .settle();
        if let Some(value) = value {
            let word = match kind {
                // How a file says that it has no stars, and Greycard no flag.
                Kind::Rating if value.is_empty() => "0".into(),
                Kind::Flag if value.is_empty() => "none".into(),
                _ => value,
            };
            say.push((kind.prop(), Say::Text(word)));
        }
        if keep {
            next.kept.push(kind);
        }
        next.said.set(
            kind,
            match rule {
                Rule::Off => was.unwrap_or_default(),
                _ => say_now,
            },
        );
    }

    let last = last.cloned().unwrap_or_default();
    let flat = now.keywords.clone().unwrap_or_default();
    let list = settle_keywords(&flat, &wanted.keywords, &last);
    next.kept_keywords = wanted
        .keywords
        .iter()
        .filter(|word| {
            let mine = last.said.keywords.contains(word) && !last.kept_keywords.contains(word);
            !list.contains(word) || (flat.contains(word) && !mine)
        })
        .cloned()
        .collect();
    if list != flat {
        say.push((Prop::Keywords, Say::List(list)));
    }
    let paths = now.paths.clone().unwrap_or_default();
    let list = settle_keywords(&paths, &wanted.keywords, &last);
    // A word that stands among the plain keywords needs no second place here.
    let list: Vec<String> = list
        .into_iter()
        .filter(|word| paths.contains(word) || !next.kept_keywords.contains(word))
        .collect();
    if list != paths {
        say.push((Prop::Paths, Say::List(list)));
    }
    (say, next)
}

/// The value a file has now; empty for none. Zero stars are none.
fn there(now: &Packet, kind: Kind) -> String {
    let value = match kind {
        Kind::Rating => {
            let stars = now
                .rating
                .as_deref()
                .and_then(|r| r.trim().parse::<f64>().ok());
            return stars
                .map(|stars| stars.round() as i64)
                .filter(|stars| *stars != 0)
                .map(|stars| stars.to_string())
                .unwrap_or_default();
        }
        Kind::Label => &now.label,
        Kind::Caption => &now.caption,
        Kind::Flag => &now.flag,
    };
    let value = value.as_deref().unwrap_or_default().trim();
    if kind == Kind::Flag && value.eq_ignore_ascii_case("none") {
        return String::new();
    }
    value.to_string()
}

/// A sidecar from before Conrod remembered what it wrote, if all in it is
/// Conrod's: the very packet it makes, or that packet as ExifTool wrote it
/// anew, with nothing touched since. How it looks is not enough by itself:
/// Greycard changes a star in place and leaves every other byte.
fn all_ours(text: &str, now: &Packet, at: Option<f64>, modified: Option<f64>) -> Option<Written> {
    let untouched = at
        .zip(modified)
        .is_some_and(|(at, modified)| modified <= at + 2.0);
    if !untouched || !looks_ours(text, now) {
        return None;
    }
    let mut said = Values {
        keywords: now.keywords.clone().unwrap_or_default(),
        ..Values::default()
    };
    for kind in Kind::ALL {
        said.set(kind, there(now, kind));
    }
    Some(Written {
        said,
        ..Written::default()
    })
}

fn looks_ours(text: &str, now: &Packet) -> bool {
    !now.has_others() && (now.toolkit.starts_with("Image::ExifTool") || now.text() == text)
}

/// Whether the stars a scan found on a photo are Conrod's own measurement, read
/// back, and not the photographer's word. Then: what is to be known of the file
/// from now on.
pub fn own_stars(image: &Path, star: i64, before: &Before) -> Option<Written> {
    let sidecar = || {
        let target = sidecar_there(image)?;
        let text = fs::read_to_string(&target).ok()?;
        let now = xmp::read(&text).ok()?;
        Some((target, text, now))
    };
    let Some(last) = &before.written else {
        before.at?;
        let (target, text, now) = sidecar()?;
        return all_ours(&text, &now, before.at, modified(&target))
            .filter(|own| own.said.rating == Some(star));
    };
    if last.said.by_hand || last.said.rating != Some(star) {
        return None;
    }
    let mut own = last.clone();
    if own.kept.contains(&Kind::Rating) {
        // Stars that an older Conrod wrote, which kept no record, passed for
        // somebody else's at the first write after a reset.
        let (_, text, now) = sidecar()?;
        if !looks_ours(&text, &now) {
            return None;
        }
        own.kept
            .retain(|kind| there(&now, *kind) != own.said.of(*kind));
    }
    Some(own)
}

/// What a look at the file's time alone can say: it is as the last write left
/// it, and that is what it is to say now.
fn settled(target: &Path, wanted: &Values, rules: &Rules, before: &Before) -> Option<Outcome> {
    let last = before.written.as_ref()?;
    let untouched = last.seen.is_some() && last.seen == modified(target);
    (untouched && last.stands(wanted, rules)).then(|| Outcome {
        target: target.to_path_buf(),
        changed: false,
        written: last.clone(),
        warning: None,
    })
}

fn modified(path: &Path) -> Option<f64> {
    let time = fs::metadata(path).ok()?.modified().ok()?;
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_secs_f64())
}

// --- the writer --------------------------------------------------------------

/// What a write of one sidecar comes to.
struct Beside {
    target: PathBuf,
    /// The whole file as it is to be; nothing when it stays as it is.
    text: Option<String>,
    /// There is a file there now, and it holds another program's things.
    shared: bool,
    fresh: bool,
    written: Written,
    /// The marks the sidecar now says.
    marks: crate::darktable::Marks,
}

/// Work out one photo's sidecar without touching it. `Err` when there is one
/// that cannot be read.
fn beside(image: &Path, wanted: &Values, rules: &Rules, before: &Before) -> io::Result<Beside> {
    let Some(target) = sidecar_there(image) else {
        if !image.exists() {
            return Err(not_there());
        }
        // The stars a photographer gave in the camera are inside the photo,
        // and a sidecar without them would hide them.
        let star = before.star.and_then(|_| crate::raw::embedded_rating(image));
        let mut now = Packet {
            rating: star.map(|star| star.to_string()),
            ..Packet::default()
        };
        // A sidecar that is gone took everything in it along.
        let (say, written) = plan(&now, wanted, rules, None, before.star);
        let anything = !say.is_empty();
        for (prop, say) in say {
            now.put(prop, say);
        }
        return Ok(Beside {
            target: sidecar_for(image),
            text: anything.then(|| now.text()),
            shared: false,
            fresh: true,
            written,
            marks: marks_of(&now),
        });
    };
    let text = String::from_utf8(fs::read(&target)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let invalid = |e: String| io::Error::new(io::ErrorKind::InvalidData, e);
    let mut now = xmp::read(&text).map_err(invalid)?;
    let own = all_ours(&text, &now, before.at, modified(&target));
    let whole = own.is_some() && !now.has_others();
    let last = before.written.clone().or(own);
    let (say, written) = plan(&now, wanted, rules, last.as_ref(), before.star);
    let shared = now.has_others();
    let mut settled = now.clone();
    for (prop, say) in &say {
        settled.put(*prop, say.clone());
    }
    let marks = marks_of(&settled);
    let text = if say.is_empty() {
        None
    } else if whole {
        for (prop, say) in say {
            now.put(prop, say);
        }
        Some(now.text())
    } else {
        Some(xmp::changed(&text, &say).map_err(invalid)?)
    };
    Ok(Beside {
        target,
        text,
        shared,
        fresh: false,
        written,
        marks,
    })
}

fn not_there() -> io::Error {
    io::Error::new(io::ErrorKind::NotFound, "The photo is not there")
}

/// Put `text` in the place of `path` in one step, so that nobody ever finds
/// half a file.
fn swap_in(path: &Path, text: &str, careful: bool) -> io::Result<()> {
    // Of a link, the file it points to: the rename would take the link's place.
    let path = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let mut temporary = path.clone().into_os_string();
    temporary.push(".conrod");
    let temporary = PathBuf::from(temporary);
    let put = || -> io::Result<()> {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(text.as_bytes())?;
        if careful {
            file.sync_all()?;
        }
        drop(file);
        if let Ok(meta) = fs::metadata(&path) {
            let _ = fs::set_permissions(&temporary, meta.permissions());
        }
        fs::rename(&temporary, &path)
    };
    put().inspect_err(|_| {
        let _ = fs::remove_file(&temporary);
    })
}

/// Writes photos' files. ExifTool is started only for a photo that needs it: a
/// JPEG, a RAW file written into, or a sidecar this crate cannot read.
pub struct MetadataWriter {
    executable: String,
    tool: Option<ExifTool>,
}

impl MetadataWriter {
    /// Use the supplied ExifTool executable, usually a bundled absolute path.
    pub fn new(executable: impl Into<String>) -> Self {
        Self {
            executable: executable.into(),
            tool: None,
        }
    }

    /// Have a photo's file say `wanted`, as far as `rules` allow.
    ///
    /// When the photo has a sidecar of Conrod's making in darktable's name
    /// (`IMG_1.CR3.xmp`, and darktable has not written it since), the marks
    /// this write settled are carried into it too — darktable reads that
    /// file, not this one, and would otherwise never see stars, label or
    /// keywords written after its sidecar was made. A sidecar darktable
    /// itself wrote is never touched. The carry costs one look for the
    /// sidecar when there is none, and trouble with it never fails the
    /// write nor touches the record: it comes back as a warning on the
    /// outcome instead.
    pub fn write(
        &mut self,
        image: &Path,
        wanted: &Values,
        rules: &Rules,
        before: &Before,
    ) -> io::Result<Outcome> {
        let (mut outcome, marks) = match Self::settled(image, wanted, rules, before) {
            Some(outcome) => (outcome, Self::settled_marks(image, rules)),
            None => self.write_out(image, wanted, rules, before)?,
        };
        outcome.written.seen = modified(&outcome.target);
        if let Some(marks) = marks {
            if let Err(e) = crate::darktable::carry_marks(image, &marks) {
                outcome.warning = Some(e);
            }
        }
        Ok(outcome)
    }

    fn settled(image: &Path, wanted: &Values, rules: &Rules, before: &Before) -> Option<Outcome> {
        let target = if rules.beside(image) {
            sidecar_there(image)?
        } else {
            image.to_path_buf()
        };
        settled(&target, wanted, rules, before)
    }

    /// The marks the target says now, for carrying when a write found
    /// nothing to change there: read back from the sidecar beside a RAW,
    /// or from a JPEG's embedded packet. Marks written inside a RAW by
    /// ExifTool cannot be read back here, so those are not carried on a
    /// settled write.
    fn settled_marks(image: &Path, rules: &Rules) -> Option<crate::darktable::Marks> {
        if rules.beside(image) {
            let target = sidecar_there(image)?;
            let text = fs::read_to_string(&target).ok()?;
            let packet = xmp::read(&text).ok()?;
            Some(marks_of(&packet))
        } else if is_jpeg(image) {
            let text = crate::raw::embedded_xmp_text(image)?;
            let packet = xmp::read(&text).ok()?;
            Some(marks_of(&packet))
        } else {
            None
        }
    }

    fn write_out(
        &mut self,
        image: &Path,
        wanted: &Values,
        rules: &Rules,
        before: &Before,
    ) -> io::Result<(Outcome, Option<crate::darktable::Marks>)> {
        if !rules.beside(image) {
            let (outcome, marks) = self.inside(image, image, wanted, rules, before)?;
            return Ok((outcome, Some(marks)));
        }
        let plan = match beside(image, wanted, rules, before) {
            Ok(plan) => plan,
            // ExifTool reads more than this crate does, and refuses what is
            // broken rather than writing over it.
            Err(e) if e.kind() == io::ErrorKind::InvalidData => {
                let target = sidecar_there(image).unwrap_or_else(|| sidecar_for(image));
                let (outcome, marks) = self.inside(image, &target, wanted, rules, before)?;
                return Ok((outcome, Some(marks)));
            }
            Err(e) => return Err(e),
        };
        if let Some(text) = &plan.text {
            if plan.fresh {
                // `create_new` makes the look and the making one step. If
                // another program makes one in between, merge into that.
                let made = OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&plan.target)
                    .and_then(|mut file| {
                        file.write_all(text.as_bytes()).inspect_err(|_| {
                            let _ = fs::remove_file(&plan.target);
                        })
                    });
                match made {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        return self.write_out(image, wanted, rules, before);
                    }
                    made => made?,
                }
            } else {
                swap_in(&plan.target, text, plan.shared)?;
            }
        }
        let marks = plan.marks;
        Ok((
            Outcome {
                changed: plan.text.is_some(),
                target: plan.target,
                warning: None,
                written: plan.written,
            },
            Some(marks),
        ))
    }

    /// What [`MetadataWriter::write`] would come to, without touching the
    /// file. `None` where only ExifTool could tell.
    pub fn look(image: &Path, wanted: &Values, rules: &Rules, before: &Before) -> Option<Outcome> {
        if let Some(outcome) = Self::settled(image, wanted, rules, before) {
            return Some(outcome);
        }
        if !rules.beside(image) {
            return None;
        }
        let mut plan = beside(image, wanted, rules, before).ok()?;
        plan.written.seen = modified(&plan.target);
        Some(Outcome {
            changed: plan.text.is_some(),
            target: plan.target,
            warning: None,
            written: plan.written,
        })
    }

    fn tool(&mut self) -> io::Result<&mut ExifTool> {
        if self.tool.is_none() {
            let tool = ExifTool::spawn(&self.executable)
                .map_err(|e| io::Error::other(format!("ExifTool could not be started: {e}")))?;
            self.tool = Some(tool);
        }
        Ok(self.tool.as_mut().expect("ExifTool was just started"))
    }

    /// The same with the words inside `target`, by way of ExifTool.
    fn inside(
        &mut self,
        image: &Path,
        target: &Path,
        wanted: &Values,
        rules: &Rules,
        before: &Before,
    ) -> io::Result<(Outcome, crate::darktable::Marks)> {
        let jpeg = target == image && is_jpeg(image);
        // Greycard keeps its flag beside a photo, and ExifTool does not know it.
        let rules = Rules {
            flag: Rule::Off,
            ..*rules
        };
        if !target.exists() {
            return Err(not_there());
        }
        let (now, iptc) = self.said_inside(target)?;
        let (say, written) = plan(&now, wanted, &rules, before.written.as_ref(), before.star);
        let mut settled = now.clone();
        for (prop, say) in &say {
            settled.put(*prop, say.clone());
        }
        let marks = marks_of(&settled);
        let mut args = Vec::new();
        for (prop, say) in &say {
            args.extend(change_args(*prop, say, jpeg));
        }
        if jpeg {
            // Photo Mechanic and older catalogues still read legacy IPTC.
            let last = before.written.clone().unwrap_or_default();
            let list = settle_keywords(&iptc, &wanted.keywords, &last);
            if list != iptc {
                args.extend(list_args("IPTC:Keywords", &list));
            }
        }
        let changed = !args.is_empty();
        if changed {
            let mut command = vec![
                "-overwrite_original".to_string(),
                "-charset".into(),
                "filename=utf8".into(),
            ];
            command.append(&mut args);
            command.push(path_str(target));
            let output = self.tool()?.execute(&command)?;
            if !wrote_one(&output) {
                // The summary on stdout ("0 image files updated") says only
                // that it failed; why is on stderr ("Error creating file:
                // ..."), which used to be thrown away.
                let from_tool = self
                    .tool()
                    .ok()
                    .and_then(|tool| first_error_line(&tool.last_stderr).map(str::to_string));
                let reason = from_tool
                    .or_else(|| {
                        output
                            .lines()
                            .map(str::trim)
                            .find(|line| !line.is_empty())
                            .map(str::to_string)
                    })
                    .unwrap_or_else(|| "ExifTool could not write to it".to_string());
                return Err(io::Error::other(reason));
            }
        }
        Ok((
            Outcome {
                target: target.to_path_buf(),
                changed,
                warning: None,
                written,
            },
            marks,
        ))
    }

    /// What `target` says now, with its IPTC keywords.
    fn said_inside(&mut self, target: &Path) -> io::Result<(Packet, Vec<String>)> {
        let mut args: Vec<String> = [
            "-j",
            "-G1",
            "-charset",
            "filename=utf8",
            "-XMP-xmp:Rating",
            "-XMP-xmp:Label",
            "-XMP-dc:Subject",
            "-XMP-lr:HierarchicalSubject",
            "-XMP-dc:Description",
            "-IPTC:Keywords",
            "-EXIF:Rating",
        ]
        .map(str::to_string)
        .to_vec();
        args.push(path_str(target));
        let output = self.tool()?.execute(&args)?;
        let parsed = serde_json::from_str::<Value>(&output)
            .ok()
            .and_then(|all| all.get(0).cloned());
        let Some(said) = parsed else {
            let detail = self
                .tool
                .as_ref()
                .and_then(|tool| first_error_line(&tool.last_stderr));
            return Err(io::Error::other(match detail {
                Some(detail) => format!("ExifTool could not read it: {detail}"),
                None => "ExifTool could not read it".to_string(),
            }));
        };
        let word = |value: &Value| match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        let one = |tag: &str| said.get(tag).map(word);
        let list = |tag: &str| {
            said.get(tag).map(|value| match value {
                Value::Array(items) => items.iter().map(word).collect(),
                one => vec![word(one)],
            })
        };
        let packet = Packet {
            keywords: list("XMP-dc:Subject"),
            paths: list("XMP-lr:HierarchicalSubject"),
            caption: one("XMP-dc:Description"),
            rating: one("XMP-xmp:Rating").or_else(|| one("IFD0:Rating")),
            label: one("XMP-xmp:Label"),
            ..Packet::default()
        };
        Ok((packet, list("IPTC:Keywords").unwrap_or_default()))
    }
}

/// ExifTool replaces a list by all the values one command gives for it.
fn list_args(tag: &str, items: &[String]) -> Vec<String> {
    if items.is_empty() {
        return vec![format!("-{tag}=")];
    }
    items.iter().map(|item| format!("-{tag}={item}")).collect()
}

/// The arguments that have ExifTool say this inside a file.
fn change_args(prop: Prop, say: &Say, jpeg: bool) -> Vec<String> {
    match (prop, say) {
        (Prop::Keywords, Say::List(items)) => list_args("XMP-dc:Subject", items),
        (Prop::Paths, Say::List(items)) => list_args("XMP-lr:HierarchicalSubject", items),
        (Prop::Rating, Say::Text(rating)) => {
            let mut args = vec![format!("-XMP-xmp:Rating={rating}")];
            if jpeg {
                // EXIF has no reject, only stars.
                let stars = rating.parse::<i64>().unwrap_or(0).max(0);
                args.push(format!("-EXIF:Rating={stars}"));
            }
            args
        }
        (Prop::Label, Say::Text(label)) => vec![format!("-XMP-xmp:Label={label}")],
        (Prop::Caption, Say::Text(caption)) => {
            let mut args = vec![format!("-XMP-dc:Description={caption}")];
            if jpeg {
                args.push(format!("-IPTC:Caption-Abstract={caption}"));
            }
            args
        }
        _ => Vec::new(),
    }
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// --- ExifTool ------------------------------------------------------------------

/// A persistent exiftool process (`-stay_open True -@ -`).
///
/// Spawning exiftool per file costs ~300ms on Windows because it is Perl,
/// which would dominate a run over a whole shoot; `-stay_open` amortises
/// that one process over every write.
///
/// Stderr is piped and drained by a thread of its own: the reason a write
/// fails (a read-only folder: "Error creating file: ...") is written there,
/// while stdout carries only the summary ("0 image files updated"). Leaving
/// stderr unread would also deadlock once it filled the pipe.
pub struct ExifTool {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<std::process::ChildStdout>,
    /// One completed stderr chunk per command, from the drain thread.
    stderr_rx: Receiver<String>,
    /// The chunk of the last [`ExifTool::execute`].
    last_stderr: String,
}

const SENTINEL: &str = "{ready}";

/// Echoed to stderr after each command's processing completes (`-echo4`).
/// Its arrival — not stdout's `{ready}`, which is a different pipe — ends
/// a command's stderr.
const END_MARKER: &str = "conrod-exiftool-end-9f27c4";

/// How long to wait for that marker once stdout has said `{ready}`. It is
/// emitted at the same completion, so this is scheduling slack, not a
/// processing budget; a tool that misses it is killed as unusable.
const END_MARKER_TIMEOUT: Duration = Duration::from_secs(10);

/// Which stderr lines are worth keeping: the first error and the first
/// warning of a command. Everything else is volume a bounded payload
/// should not carry.
fn keep_stderr_line(line: &str, kept: &mut Vec<String>) {
    let line = line.trim();
    let first_of_kind =
        |kind: &str, kept: &[String]| !kept.iter().any(|kept| kept.starts_with(kind));
    if (line.starts_with("Error") && first_of_kind("Error", kept))
        || (line.starts_with("Warning") && first_of_kind("Warning", kept))
    {
        kept.push(line.to_string());
    }
}

/// The drain thread's work: read stderr bytewise (bad UTF-8 must not stop
/// the draining), keep the lines above, and hand one completed chunk per
/// command to `execute` when its end marker arrives. EOF drops the sender,
/// which `execute` sees as a disconnect.
fn drain_stderr(stderr: std::process::ChildStderr, completed: Sender<String>) {
    let mut reader = BufReader::new(stderr);
    let mut kept: Vec<String> = Vec::new();
    loop {
        let mut bytes = Vec::new();
        match reader.read_until(b'\n', &mut bytes) {
            Ok(0) | Err(_) => return,
            Ok(_) => {
                let line = String::from_utf8_lossy(&bytes);
                if line.trim() == END_MARKER {
                    if completed.send(kept.join("\n")).is_err() {
                        return;
                    }
                    kept.clear();
                } else {
                    keep_stderr_line(&line, &mut kept);
                }
            }
        }
    }
}

/// The first error a tool reported, else its first line. Warnings may come
/// first but are not why a write failed.
fn first_error_line(text: &str) -> Option<&str> {
    let mut first: Option<&str> = None;
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with("Error") {
            return Some(line);
        }
        first.get_or_insert(line);
    }
    first
}

impl ExifTool {
    pub fn spawn(executable: &str) -> io::Result<Self> {
        let mut cmd = Command::new(executable);
        cmd.args(["-stay_open", "True", "-@", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        // A windowed build has no console, so each exiftool spawn would
        // otherwise flash a black window.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }
        let mut child = cmd.spawn()?;
        let stdin = child.stdin.take().expect("stdin was piped");
        let stdout = BufReader::new(child.stdout.take().expect("stdout was piped"));
        let stderr = child.stderr.take().expect("stderr was piped");
        let (completed_tx, completed_rx) = std::sync::mpsc::channel();
        // Detached on purpose: the thread ends at EOF when the process
        // exits (Drop kills it first), and joining here could only hang.
        std::thread::spawn(move || drain_stderr(stderr, completed_tx));
        Ok(ExifTool {
            child,
            stdin,
            stdout,
            stderr_rx: completed_rx,
            last_stderr: String::new(),
        })
    }

    pub fn execute(&mut self, args: &[String]) -> io::Result<String> {
        self.last_stderr.clear();
        for arg in args {
            writeln!(self.stdin, "{}", sanitize_arg(arg))?;
        }
        // End this command's stderr on its own pipe, after processing.
        writeln!(self.stdin, "-echo4")?;
        writeln!(self.stdin, "{END_MARKER}")?;
        writeln!(self.stdin, "-execute")?;
        self.stdin.flush()?;
        let mut out = String::new();
        loop {
            let mut line = String::new();
            let n = self.stdout.read_line(&mut line)?;
            if n == 0 {
                // No chunk from a previous command may be mistaken for
                // this one's.
                while self.stderr_rx.try_recv().is_ok() {}
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "exiftool exited unexpectedly",
                ));
            }
            if line.trim_start().starts_with(SENTINEL) {
                break;
            }
            out.push_str(&line);
        }
        // Stdout and stderr are separate pipes: `{ready}` does not say the
        // drain thread has seen this command's end marker yet. Wait for its
        // one chunk, with a bound: a tool that misses the marker is killed
        // as unusable rather than trusted half-finished, and a closed
        // stderr is an explicit disconnect. Neither side needs more from
        // stdin meanwhile, so this cannot deadlock.
        match self.stderr_rx.recv_timeout(END_MARKER_TIMEOUT) {
            Ok(stderr) => self.last_stderr = stderr,
            Err(RecvTimeoutError::Timeout) => {
                let _ = self.child.kill();
                let _ = self.child.wait();
                while self.stderr_rx.try_recv().is_ok() {}
                self.last_stderr.clear();
                return Err(io::Error::other(format!(
                    "ExifTool did not end its stderr within {END_MARKER_TIMEOUT:?} (no end marker)"
                )));
            }
            Err(RecvTimeoutError::Disconnected) => {
                self.last_stderr.clear();
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "ExifTool stderr closed before its end-of-command marker",
                ));
            }
        }
        Ok(out)
    }
}

/// Each arg is written on its own line to exiftool's `-stay_open` stdin, so a
/// `\n` or `\r` inside a VLM-derived keyword/caption would otherwise inject
/// an extra argument. Flatten both to a space at this one choke point.
fn sanitize_arg(arg: &str) -> String {
    arg.replace(['\r', '\n'], " ")
}

impl Drop for ExifTool {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "-stay_open");
        let _ = writeln!(self.stdin, "False");
        let _ = self.stdin.flush();
        // Give exiftool a chance to exit on its own before killing it.
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match self.child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => {
                    std::thread::sleep(Duration::from_millis(20))
                }
                _ => {
                    let _ = self.child.kill();
                    break;
                }
            }
        }
    }
}

fn wrote_one(output: &str) -> bool {
    // ExifTool's summary is the only reliable result on the stay-open pipe;
    // warnings may precede it and the wording is plural even for one file.
    // Parse the count instead of depending on one exact capitalization or
    // on the old two literal strings.
    output.lines().any(|line| {
        let mut words = line.split_whitespace();
        let Some(count) = words.next().and_then(|word| word.parse::<u64>().ok()) else {
            return false;
        };
        let rest: Vec<_> = words.map(|word| word.to_ascii_lowercase()).collect();
        // "1 files weren't updated due to errors" counts the ones that failed.
        count > 0
            && !rest.iter().any(|word| word == "weren't")
            && rest
                .iter()
                .any(|word| word == "image" || word == "output" || word == "files")
            && rest
                .iter()
                .any(|word| word == "updated" || word == "created")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILL: Rules = Rules {
        rating: Rule::Fill,
        label: Rule::Fill,
        caption: Rule::Fill,
        flag: Rule::Fill,
        sidecar: true,
    };

    fn words(list: &[&str]) -> Vec<String> {
        list.iter().map(|word| word.to_string()).collect()
    }

    fn values(rating: i64, label: &str, keywords: &[&str], flag: &str) -> Values {
        let mut out = Values {
            keywords: words(keywords),
            ..Values::default()
        };
        out.rating = Some(rating).filter(|rating| *rating != 0);
        out.set(Kind::Label, label.into());
        out.set(Kind::Flag, flag.into());
        out
    }

    /// A folder with one RAW file in it, and a writer whose ExifTool is not
    /// there: a sidecar must never need it.
    struct Shot {
        folder: PathBuf,
        image: PathBuf,
        writer: MetadataWriter,
    }

    impl Shot {
        fn new(name: &str) -> Shot {
            let folder = std::env::temp_dir()
                .join(format!("conrod-io-writer-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            let image = folder.join("frame.CR3");
            fs::write(&image, b"raw").unwrap();
            Shot {
                folder,
                image,
                writer: MetadataWriter::new("exiftool-that-does-not-exist"),
            }
        }

        fn write(&mut self, wanted: &Values, rules: &Rules, last: Option<&Written>) -> Outcome {
            let before = Before {
                written: last.cloned(),
                ..Before::default()
            };
            self.writer
                .write(&self.image, wanted, rules, &before)
                .unwrap()
        }

        fn text(&self) -> String {
            fs::read_to_string(sidecar_for(&self.image)).unwrap()
        }

        fn packet(&self) -> Packet {
            xmp::read(&self.text()).unwrap()
        }

        /// Somebody else changes the sidecar.
        fn edit(&self, from: &str, to: &str) {
            let text = self.text();
            assert!(text.contains(from), "{from} is in it:\n{text}");
            save_later(&sidecar_for(&self.image), &text.replace(from, to));
        }
    }

    /// Another program saves the file, a minute after the last write: the
    /// clock on Windows can give two writes in a row the same time.
    fn save_later(path: &Path, text: &str) {
        let time = fs::metadata(path).unwrap().modified().unwrap();
        fs::write(path, text).unwrap();
        let file = OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(time + Duration::from_secs(60)).unwrap();
    }

    impl Drop for Shot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    #[test]
    fn exiftool_summary_accepts_success_variants() {
        assert!(wrote_one("Warning: harmless\n1 image files updated\n"));
        assert!(wrote_one("1 output files created\n"));
        assert!(wrote_one("1 IMAGE FILES UPDATED\n"));
        assert!(!wrote_one("0 image files updated\n"));
        assert!(!wrote_one("Error: nothing written\n"));
        assert!(!wrote_one(
            "    0 image files updated\n    1 files weren't updated due to errors\n"
        ));
    }

    #[test]
    fn only_the_first_error_and_first_warning_are_kept() {
        let mut kept: Vec<String> = Vec::new();
        for line in [
            "noise",
            "Warning: one",
            "Error: first",
            "Error: second",
            "Warning: two",
        ] {
            keep_stderr_line(line, &mut kept);
        }
        assert_eq!(kept, ["Warning: one", "Error: first"]);
        assert_eq!(
            first_error_line(&kept.join("\n")),
            Some("Error: first"),
            "the error is why a write failed, not the warning before it"
        );
        assert_eq!(first_error_line("Warning: only"), Some("Warning: only"));
        assert_eq!(first_error_line(""), None);
    }

    #[test]
    fn sanitize_arg_strips_newlines_that_would_inject_args() {
        assert_eq!(sanitize_arg("Ferrari\n-execute\n"), "Ferrari -execute ");
        assert_eq!(sanitize_arg("caption\r\nmore"), "caption  more");
        assert_eq!(sanitize_arg("no newlines"), "no newlines");
    }

    #[test]
    fn a_new_sidecar_says_it_all_without_exiftool() {
        let mut shot = Shot::new("new");
        let said = values(4, "Blue", &["Porsche", "Pick"], "pick");
        let out = shot.write(&said, &FILL, None);
        assert!(out.changed);
        assert_eq!(out.target, sidecar_for(&shot.image));
        assert_eq!(out.written.said, said);
        assert!(out.written.kept.is_empty() && out.written.kept_keywords.is_empty());
        let packet = shot.packet();
        assert_eq!(packet.rating.as_deref(), Some("4"));
        assert_eq!(packet.label.as_deref(), Some("Blue"));
        assert_eq!(packet.keywords, Some(words(&["Porsche", "Pick"])));
        assert_eq!(packet.flag.as_deref(), Some("pick"));
        // Nothing new to say, nothing touched.
        assert!(!shot.write(&said, &FILL, Some(&out.written)).changed);
        assert!(out.written.stands(&said, &FILL));
        assert!(!out
            .written
            .stands(&values(5, "Blue", &["Porsche", "Pick"], "pick"), &FILL));
    }

    /// A darktable sidecar of Conrod's making: darktable's version marker,
    /// none of the timestamps or hashes only darktable writes.
    fn our_dt_sidecar() -> &'static str {
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
         <rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" \
         darktable:xmp_version=\"5\" darktable:history_end=\"1\">\
         <darktable:history><rdf:Seq>\
         <rdf:li darktable:num=\"0\" darktable:operation=\"exposure\" darktable:enabled=\"1\" \
         darktable:modversion=\"7\" darktable:params=\"00\" darktable:multi_name=\"\" \
         darktable:multi_name_hand_edited=\"0\" darktable:multi_priority=\"0\" \
         darktable:blendop_version=\"13\" darktable:blendop_params=\"\"/>\
         </rdf:Seq></darktable:history></rdf:Description></rdf:RDF></x:xmpmeta>"
    }

    fn dt_sidecar_text(image: &Path) -> String {
        fs::read_to_string(crate::darktable::sidecar_for(image)).unwrap()
    }

    #[test]
    fn marks_follow_through_a_style_applied_between_writes() {
        let mut shot = Shot::new("dt-order");
        let first = shot.write(&values(3, "Blue", &["Ford"], ""), &FILL, None);
        assert_eq!(first.warning, None);
        // The style lands in between, carrying the 3 stars with it.
        let style = crate::darktable::parse_style(
            "<darktable_style version=\"1.0\"><info><name>Warm</name></info><style>\
             <plugin><num>0</num><module>7</module><operation>exposure</operation>\
             <op_params>000000000000f03f0000000000000000</op_params><enabled>1</enabled>\
             <blendop_params></blendop_params><blendop_version>13</blendop_version>\
             <multi_priority>0</multi_priority><multi_name></multi_name>\
             <multi_name_hand_edited>0</multi_name_hand_edited></plugin></style></darktable_style>",
        )
        .unwrap();
        assert_eq!(
            crate::darktable::apply_style(&shot.image, &style),
            Ok(crate::darktable::Applied::Written)
        );
        let dt = crate::darktable::sidecar_for(&shot.image);
        assert!(
            dt_sidecar_text(&shot.image).contains("xmp:Rating=\"3\""),
            "{}",
            dt_sidecar_text(&shot.image)
        );
        // Re-rate in Conrod: darktable's sidecar follows to 5.
        let second = shot.write(
            &values(5, "Blue", &["Ford"], ""),
            &FILL,
            Some(&first.written),
        );
        assert_eq!(second.warning, None);
        assert!(
            dt_sidecar_text(&shot.image).contains("xmp:Rating=\"5\""),
            "{}",
            dt_sidecar_text(&shot.image)
        );
        // Undo is writing the earlier values again: both files go back.
        let _ = shot.write(
            &values(3, "Blue", &["Ford"], ""),
            &FILL,
            Some(&second.written),
        );
        assert_eq!(shot.packet().rating.as_deref(), Some("3"));
        assert!(
            dt_sidecar_text(&shot.image).contains("xmp:Rating=\"3\""),
            "{}",
            dt_sidecar_text(&shot.image)
        );
        let _ = dt;
    }

    #[test]
    fn a_sidecar_darktable_wrote_is_never_touched() {
        let mut shot = Shot::new("dt-written");
        let dt = crate::darktable::sidecar_for(&shot.image);
        // As darktable 5.6.2 itself wrote this sidecar (imported, then
        // written back): timestamps, a hash, its own keywords.
        fs::write(&dt, DT_WRITTEN).unwrap();
        let out = shot.write(&values(5, "Red", &["Ford"], "pick"), &FILL, None);
        assert_eq!(out.warning, None);
        assert_eq!(shot.packet().rating.as_deref(), Some("5"));
        assert_eq!(
            fs::read(&dt).unwrap(),
            DT_WRITTEN.as_bytes(),
            "byte for byte as darktable left it"
        );
    }

    /// A sidecar as darktable 5.6.2 wrote it after importing the photo
    /// this test uses and writing its sidecar back.
    const DT_WRITTEN: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/" x:xmptk="XMP Core 4.4.0-Exiv2">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""
    xmlns:exif="http://ns.adobe.com/exif/1.0/"
    xmlns:xmp="http://ns.adobe.com/xap/1.0/"
    xmlns:xmpMM="http://ns.adobe.com/xap/1.0/mm/"
    xmlns:darktable="http://darktable.sf.net/"
    xmlns:dc="http://purl.org/dc/elements/1.1/"
    xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
   exif:DateTimeOriginal="2026:10:06 18:01:48.620"
   xmp:Rating="1"
   xmpMM:DerivedFrom="r.CR3"
   darktable:import_timestamp="63934127913640498"
   darktable:change_timestamp="63934128042000895"
   darktable:export_timestamp="-1"
   darktable:print_timestamp="-1"
   darktable:xmp_version="5"
   darktable:raw_params="0"
   darktable:auto_presets_applied="0"
   darktable:history_end="1"
   darktable:iop_order_version="1"
   darktable:history_current_hash="e41db9dac93b71d1610496850eb6d37d">
   <darktable:masks_history>
    <rdf:Seq/>
   </darktable:masks_history>
   <darktable:history>
    <rdf:Seq>
     <rdf:li
      darktable:num="0"
      darktable:operation="colorequal"
      darktable:enabled="1"
      darktable:modversion="4"
      darktable:params="gz03eJw7e+aMLQNDgz0DGIDoA/YgmhHKl10+w75ebZf9iafb7SHyyJiB4XVgzEFGBv5DBsZyhxgwALp6TP0Ab8EZ3Q=="
      darktable:multi_name="autumn colors"
      darktable:multi_name_hand_edited="1"
      darktable:multi_priority="0"
      darktable:blendop_version="13"
      darktable:blendop_params="gz08eJxjYGBgYAFiCQYYOOHEgAZY0QWAgBGLGANDgz0Ej1Q+dlAx68oBEMbFxwX+AwGIBgCbGCeh"/>
    </rdf:Seq>
   </darktable:history>
   <dc:subject>
    <rdf:Bag>
     <rdf:li>autumn</rdf:li>
     <rdf:li>changed</rdf:li>
     <rdf:li>colors</rdf:li>
     <rdf:li>cr3</rdf:li>
     <rdf:li>darktable</rdf:li>
     <rdf:li>examples</rdf:li>
     <rdf:li>format</rdf:li>
     <rdf:li>style</rdf:li>
    </rdf:Bag>
   </dc:subject>
   <lr:hierarchicalSubject>
    <rdf:Bag>
     <rdf:li>darktable|changed</rdf:li>
     <rdf:li>darktable|format|cr3</rdf:li>
     <rdf:li>darktable|style|darktable|examples|colors|autumn</rdf:li>
    </rdf:Bag>
   </lr:hierarchicalSubject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
"#;

    #[test]
    fn trouble_with_the_darktable_sidecar_warns_and_the_write_stands() {
        let mut shot = Shot::new("dt-trouble");
        let dt = crate::darktable::sidecar_for(&shot.image);
        fs::write(&dt, our_dt_sidecar()).unwrap();
        let first = shot.write(&values(4, "Blue", &["Ford"], ""), &FILL, None);
        assert_eq!(first.warning, None);
        assert!(dt_sidecar_text(&shot.image).contains("xmp:Rating=\"4\""));
        // The darktable sidecar becomes unwritable (a directory stands
        // where the file was): the write still stands and warns, and the
        // record records the new stars as Conrod's own.
        fs::remove_file(&dt).unwrap();
        fs::create_dir(&dt).unwrap();
        let second = shot.write(
            &values(5, "Blue", &["Ford"], ""),
            &FILL,
            Some(&first.written),
        );
        assert_eq!(shot.packet().rating.as_deref(), Some("5"));
        assert_eq!(second.written.said.rating, Some(5));
        let warning = second.warning.expect("the trouble is reported, separately");
        assert!(warning.contains("frame.CR3.xmp"), "{warning}");
        // Once it can be written again, the next re-rate lands there too:
        // nothing about the failed carry turned Conrod's 5 into a word it
        // must not touch.
        fs::remove_dir(&dt).unwrap();
        fs::write(&dt, our_dt_sidecar()).unwrap();
        let third = shot.write(
            &values(2, "Blue", &["Ford"], ""),
            &FILL,
            Some(&second.written),
        );
        assert_eq!(third.warning, None);
        assert!(
            dt_sidecar_text(&shot.image).contains("xmp:Rating=\"2\""),
            "{}",
            dt_sidecar_text(&shot.image)
        );
    }

    #[test]
    fn a_settled_write_still_brings_the_sidecar_up_to_date() {
        let mut shot = Shot::new("dt-settled");
        let dt = crate::darktable::sidecar_for(&shot.image);
        fs::write(&dt, our_dt_sidecar()).unwrap();
        let first = shot.write(&values(4, "Blue", &["Ford"], ""), &FILL, None);
        assert!(dt_sidecar_text(&shot.image).contains("xmp:Rating=\"4\""));
        // The darktable sidecar falls behind (edited by hand); IMG_1.xmp
        // is untouched since, so the next write is settled there — and
        // still carries.
        save_later(
            &dt,
            &dt_sidecar_text(&shot.image).replace("xmp:Rating=\"4\"", "xmp:Rating=\"1\""),
        );
        let again = shot.write(
            &values(4, "Blue", &["Ford"], ""),
            &FILL,
            Some(&first.written),
        );
        assert!(!again.changed, "IMG_1.xmp itself needed nothing");
        assert!(
            dt_sidecar_text(&shot.image).contains("xmp:Rating=\"4\""),
            "{}",
            dt_sidecar_text(&shot.image)
        );
    }

    #[test]
    fn conrods_own_stars_are_told_from_the_photographers() {
        let mut shot = Shot::new("own-stars");
        let mine = values(4, "Blue", &["Pick"], "");
        let first = shot.write(&mine, &FILL, None).written;
        let known = |written: &Written| Before {
            written: Some(written.clone()),
            ..Before::default()
        };
        assert_eq!(
            own_stars(&shot.image, 4, &known(&first)),
            Some(first.clone())
        );
        assert_eq!(
            own_stars(&shot.image, 5, &known(&first)),
            None,
            "changed since"
        );
        let mut hand = first.clone();
        hand.said.by_hand = true;
        assert_eq!(
            own_stars(&shot.image, 4, &known(&hand)),
            None,
            "given in Conrod by hand"
        );

        // An older Conrod's file whose proof a reset took: the next write took
        // the stars for somebody else's.
        let taken = shot.write(&mine, &FILL, None).written;
        assert!(taken.kept.contains(&Kind::Rating));
        let own = own_stars(&shot.image, 4, &known(&taken)).expect("Conrod's own look");
        assert!(!own.kept.contains(&Kind::Rating));
        let next = shot.write(&values(2, "Red", &["Pick"], ""), &FILL, Some(&own));
        assert!(
            next.changed,
            "and a new measurement gets into the file again"
        );
        assert_eq!(shot.packet().rating.as_deref(), Some("2"));

        // The same stars in another program's sidecar are the photographer's.
        let sidecar = sidecar_for(&shot.image);
        let text = fs::read_to_string(&sidecar).unwrap().replace(
            "xmlns:x=\"adobe:ns:meta/\"",
            "xmlns:x=\"adobe:ns:meta/\" x:xmptk=\"Adobe XMP Core 9.1\"",
        );
        fs::write(&sidecar, text).unwrap();
        let theirs = shot
            .write(&values(2, "Red", &["Pick"], ""), &FILL, None)
            .written;
        assert_eq!(own_stars(&shot.image, 2, &known(&theirs)), None);
        assert_eq!(
            own_stars(&shot.image, 2, &Before::default()),
            None,
            "nothing is known"
        );
    }

    #[test]
    fn conrod_changes_its_mind_about_its_own_words() {
        let mut shot = Shot::new("mind");
        let first = shot.write(
            &values(4, "Blue", &["Porsche", "GT3", "Pick"], "pick"),
            &FILL,
            None,
        );
        // The name was wrong, and the photo is no pick any more.
        let second = shot.write(
            &values(3, "", &["Porsche", "Cayman"], ""),
            &FILL,
            Some(&first.written),
        );
        assert!(second.changed);
        let packet = shot.packet();
        assert_eq!(packet.rating.as_deref(), Some("3"));
        assert_eq!(packet.keywords, Some(words(&["Porsche", "Cayman"])));
        assert_eq!(packet.paths, Some(words(&["Porsche", "Cayman"])));
        assert_eq!(
            packet.label.as_deref(),
            Some(""),
            "empty, so that a reader drops it"
        );
        assert_eq!(packet.flag.as_deref(), Some("none"));
        assert!(second.written.kept.is_empty());
        let third = shot.write(
            &values(-1, "Red", &[], "reject"),
            &FILL,
            Some(&second.written),
        );
        let packet = shot.packet();
        assert_eq!(packet.rating.as_deref(), Some("-1"));
        assert_eq!(packet.label.as_deref(), Some("Red"));
        assert_eq!(packet.keywords, Some(vec![]));
        assert_eq!(packet.flag.as_deref(), Some("reject"));
        assert!(third.written.kept.is_empty());
    }

    #[test]
    fn what_the_photographer_says_stands() {
        let mut shot = Shot::new("theirs");
        let first = shot.write(
            &values(4, "Blue", &["Porsche", "Pick"], "pick"),
            &FILL,
            None,
        );
        // In another program: five stars, no label, a word gone and one more.
        shot.edit("<xmp:Rating>4<", "<xmp:Rating>5<");
        shot.edit("<xmp:Label>Blue</xmp:Label>", "<xmp:Label></xmp:Label>");
        shot.edit(
            "    <rdf:li>Pick</rdf:li>\n",
            "    <rdf:li>Bathurst</rdf:li>\n",
        );
        let wanted = values(2, "Yellow", &["Porsche", "Cayman", "Pick"], "");
        let second = shot.write(&wanted, &FILL, Some(&first.written));
        let packet = shot.packet();
        assert_eq!(packet.rating.as_deref(), Some("5"));
        assert_eq!(packet.label.as_deref(), Some(""));
        assert_eq!(
            packet.keywords,
            Some(words(&["Porsche", "Bathurst", "Cayman"]))
        );
        assert_eq!(
            packet.flag.as_deref(),
            Some("none"),
            "the flag was Conrod's own"
        );
        assert_eq!(second.written.kept, vec![Kind::Rating, Kind::Label]);
        assert_eq!(second.written.kept_keywords, words(&["Pick"]));
        assert!(second.written.stands(&wanted, &FILL), "nothing left to do");

        // And goes on standing, however often Conrod changes its mind.
        let later = values(1, "Red", &["Porsche", "Pick"], "");
        let third = shot.write(&later, &FILL, Some(&second.written));
        assert_eq!(shot.packet().rating.as_deref(), Some("5"));
        assert_eq!(
            shot.packet().keywords,
            Some(words(&["Porsche", "Bathurst"]))
        );

        // Only the switch for it writes over their stars.
        let over = Rules {
            rating: Rule::Replace,
            ..FILL
        };
        assert!(!third.written.stands(&later, &over));
        let fourth = shot.write(&later, &over, Some(&third.written));
        assert_eq!(shot.packet().rating.as_deref(), Some("1"));
        assert_eq!(
            fourth.written.kept,
            vec![Kind::Label],
            "the label they took out stays out"
        );
    }

    #[test]
    fn a_word_that_was_there_first_is_never_taken_away() {
        let mut shot = Shot::new("first");
        let theirs = Packet {
            keywords: Some(words(&["Porsche", "Bathurst"])),
            ..Packet::default()
        }
        .text()
        .replace(
            "</rdf:Description>",
            "<x:own xmlns:x=\"urn:x\">1</x:own></rdf:Description>",
        );
        fs::write(sidecar_for(&shot.image), theirs).unwrap();
        let first = shot.write(&values(0, "", &["Porsche", "Cayman"], ""), &FILL, None);
        assert_eq!(first.written.kept_keywords, words(&["Porsche"]));
        assert_eq!(
            shot.packet().keywords,
            Some(words(&["Porsche", "Bathurst", "Cayman"]))
        );
        assert_eq!(shot.packet().paths, Some(words(&["Cayman"])));
        // Conrod no longer thinks it is a Porsche; the photographer did say so.
        shot.write(&values(0, "", &[], ""), &FILL, Some(&first.written));
        assert_eq!(
            shot.packet().keywords,
            Some(words(&["Porsche", "Bathurst"]))
        );
        assert!(shot.text().contains("<x:own xmlns:x=\"urn:x\">1</x:own>"));
    }

    #[test]
    fn a_kind_that_is_off_is_left_alone_and_remembered() {
        let mut shot = Shot::new("off");
        let first = shot.write(&values(4, "Blue", &[], ""), &FILL, None);
        let off = Rules {
            rating: Rule::Off,
            ..FILL
        };
        let second = shot.write(&values(2, "Red", &[], ""), &off, Some(&first.written));
        assert_eq!(shot.packet().rating.as_deref(), Some("4"));
        assert_eq!(shot.packet().label.as_deref(), Some("Red"));
        assert_eq!(second.written.said.rating, Some(4), "still Conrod's own");
        shot.write(&values(2, "Red", &[], ""), &FILL, Some(&second.written));
        assert_eq!(shot.packet().rating.as_deref(), Some("2"));
    }

    #[test]
    fn older_sidecars_of_conrods_own_are_known_by_their_look() {
        let mut shot = Shot::new("older");
        let sidecar = sidecar_for(&shot.image);
        let with = |at: f64| Before {
            at: Some(at),
            ..Before::default()
        };
        shot.write(
            &values(4, "Green", &["12", "#12", "Car 12"], ""),
            &FILL,
            None,
        );
        // No record of it, only the time, as from a Conrod that kept none.
        let at = modified(&sidecar).unwrap();
        let wanted = values(2, "Red", &["14"], "");
        let out = shot
            .writer
            .write(&shot.image, &wanted, &FILL, &with(at))
            .unwrap();
        assert!(out.written.kept.is_empty());
        assert_eq!(shot.packet().rating.as_deref(), Some("2"));
        assert_eq!(shot.packet().keywords, Some(words(&["14"])));

        // As ExifTool wrote it anew for that Conrod.
        let exiftool = "<?xpacket begin='\u{feff}' id='W5M0MpCehiHzreSzNTczkc9d'?>\n\
<x:xmpmeta xmlns:x='adobe:ns:meta/' x:xmptk='Image::ExifTool 13.64'>\n\
<rdf:RDF xmlns:rdf='http://www.w3.org/1999/02/22-rdf-syntax-ns#'>\n\
 <rdf:Description rdf:about=''\n  xmlns:xmp='http://ns.adobe.com/xap/1.0/'>\n  <xmp:Label>Blue</xmp:Label>\n  <xmp:Rating>4</xmp:Rating>\n </rdf:Description>\n\
</rdf:RDF>\n</x:xmpmeta>\n<?xpacket end='w'?>";
        fs::write(&sidecar, exiftool).unwrap();
        let at = modified(&sidecar).unwrap();
        let wanted = values(2, "Red", &[], "");
        // Touched after Conrod's last write: somebody else's.
        let later = shot
            .writer
            .write(&shot.image, &wanted, &FILL, &with(at - 60.0))
            .unwrap();
        assert!(!later.changed);
        assert_eq!(later.written.kept, vec![Kind::Rating, Kind::Label]);
        let ours = shot
            .writer
            .write(&shot.image, &wanted, &FILL, &with(at))
            .unwrap();
        assert!(ours.changed && ours.written.kept.is_empty());
        assert_eq!(shot.packet().rating.as_deref(), Some("2"));
    }

    #[test]
    fn a_look_says_what_a_write_does_and_touches_nothing() {
        let mut shot = Shot::new("ahead");
        let wanted = values(4, "Blue", &["Porsche"], "pick");
        let before = Before::default();
        let look =
            |image: &Path, before: &Before| MetadataWriter::look(image, &wanted, &FILL, before);
        let ahead = look(&shot.image, &before).unwrap();
        assert!(ahead.changed);
        assert!(!sidecar_for(&shot.image).exists());
        let done = shot.write(&wanted, &FILL, None);
        assert_eq!(done.written.said, ahead.written.said);
        let after = Before {
            written: Some(done.written.clone()),
            ..Before::default()
        };
        assert!(!look(&shot.image, &after).unwrap().changed);
        assert_eq!(
            fs::read_dir(&shot.folder).unwrap().count(),
            2,
            "no file left behind"
        );
        let jpeg = shot.folder.join("frame.jpg");
        assert_eq!(look(&jpeg, &before), None);
    }

    /// Thousands of files on a slow drive: what the last write left behind is
    /// known by its time and never opened again.
    #[test]
    fn a_file_nobody_touched_is_not_even_opened() {
        let mut shot = Shot::new("untouched");
        let wanted = values(4, "Blue", &["Porsche"], "");
        let first = shot.write(&wanted, &FILL, None);
        let sidecar = sidecar_for(&shot.image);
        let time = fs::metadata(&sidecar).unwrap().modified().unwrap();
        let as_it_was = |text: &str| {
            fs::write(&sidecar, text).unwrap();
            let file = OpenOptions::new().write(true).open(&sidecar).unwrap();
            file.set_modified(time).unwrap();
        };
        as_it_was("cannot be read");
        assert!(!shot.write(&wanted, &FILL, Some(&first.written)).changed);
        // Another word to say, or another time on the file, and it is.
        let before = Before {
            written: Some(first.written.clone()),
            ..Before::default()
        };
        let other = values(3, "Blue", &["Porsche"], "");
        assert!(shot
            .writer
            .write(&shot.image, &other, &FILL, &before)
            .is_err());
        save_later(&sidecar, "cannot be read");
        assert!(shot
            .writer
            .write(&shot.image, &wanted, &FILL, &before)
            .is_err());
    }

    #[test]
    fn a_star_given_in_conrod_is_the_photographers_too() {
        let mut shot = Shot::new("hand");
        let camera = |by_hand: bool, rating: i64| {
            let mut said = values(rating, "", &[], "");
            said.by_hand = by_hand;
            said
        };
        let theirs = Packet {
            rating: Some("3".into()),
            ..Packet::default()
        }
        .text();
        fs::write(sidecar_for(&shot.image), &theirs).unwrap();
        let mut before = Before {
            star: Some(3),
            ..Before::default()
        };
        // What was measured never goes over the star the scan found.
        let first = shot
            .writer
            .write(&shot.image, &camera(false, 5), &FILL, &before)
            .unwrap();
        assert_eq!(first.written.kept, vec![Kind::Rating]);
        assert_eq!(shot.packet().rating.as_deref(), Some("3"));
        // One given since does.
        before.written = Some(first.written);
        let second = shot
            .writer
            .write(&shot.image, &camera(true, 5), &FILL, &before)
            .unwrap();
        assert_eq!(shot.packet().rating.as_deref(), Some("5"));
        assert!(second.written.kept.is_empty());
        // Taken out in another program afterwards, it stays out...
        shot.edit("<xmp:Rating>5<", "<xmp:Rating>0<");
        before.written = Some(second.written);
        let third = shot
            .writer
            .write(&shot.image, &camera(true, 5), &FILL, &before)
            .unwrap();
        assert!(!third.changed);
        // ...until there is another one.
        before.written = Some(third.written);
        let fourth = shot
            .writer
            .write(&shot.image, &camera(true, 2), &FILL, &before)
            .unwrap();
        assert_eq!(shot.packet().rating.as_deref(), Some("2"));
        // The one the scan found, put back by hand, is the newer one now.
        shot.edit("<xmp:Rating>2<", "<xmp:Rating>3<");
        before.written = Some(fourth.written);
        for _ in 0..2 {
            let back = shot
                .writer
                .write(&shot.image, &camera(true, 2), &FILL, &before)
                .unwrap();
            assert!(!back.changed);
            before.written = Some(back.written);
        }
        let fourth = shot
            .writer
            .write(&shot.image, &camera(true, 1), &FILL, &before)
            .unwrap();
        assert_eq!(shot.packet().rating.as_deref(), Some("1"));
        // One given elsewhere since could be the newer of the two.
        shot.edit("<xmp:Rating>1<", "<xmp:Rating>4<");
        before.written = Some(fourth.written);
        let fifth = shot
            .writer
            .write(&shot.image, &camera(true, 2), &FILL, &before)
            .unwrap();
        assert!(!fifth.changed);
        assert_eq!(fifth.written.kept, vec![Kind::Rating]);
    }

    /// Greycard goes by its flag before any stars.
    #[test]
    fn a_flag_never_goes_against_the_stars_of_somebody_else() {
        let mut shot = Shot::new("against");
        for (stars, wanted) in [
            ("4", values(-1, "", &[], "reject")),
            ("-1", values(5, "", &[], "pick")),
        ] {
            let theirs = Packet {
                rating: Some(stars.into()),
                ..Packet::default()
            }
            .text();
            fs::write(sidecar_for(&shot.image), &theirs).unwrap();
            let out = shot.write(&wanted, &FILL, None);
            assert!(!out.changed, "{}", shot.text());
            assert_eq!(out.written.said.flag, None);
        }
        let theirs = Packet {
            rating: Some("4".into()),
            ..Packet::default()
        }
        .text();
        fs::write(sidecar_for(&shot.image), &theirs).unwrap();
        shot.write(&values(5, "", &[], "pick"), &FILL, None);
        assert_eq!(
            shot.packet().flag.as_deref(),
            Some("pick"),
            "four stars or five, a pick is a pick"
        );
    }

    #[test]
    fn no_sidecar_is_made_for_nothing_or_for_a_photo_that_is_gone() {
        let mut shot = Shot::new("nothing");
        assert!(!shot.write(&Values::default(), &FILL, None).changed);
        assert!(!sidecar_for(&shot.image).exists());
        fs::remove_file(&shot.image).unwrap();
        let gone = shot.writer.write(
            &shot.image,
            &values(4, "", &[], ""),
            &FILL,
            &Before::default(),
        );
        assert_eq!(gone.unwrap_err().kind(), io::ErrorKind::NotFound);
        assert!(!sidecar_for(&shot.image).exists());
    }

    #[test]
    fn a_broken_sidecar_is_an_error_and_stays() {
        let mut shot = Shot::new("broken");
        fs::write(sidecar_for(&shot.image), "<x:xmpmeta").unwrap();
        let out = shot.writer.write(
            &shot.image,
            &values(4, "", &[], ""),
            &FILL,
            &Before::default(),
        );
        assert!(out.is_err());
        assert_eq!(shot.text(), "<x:xmpmeta");
    }

    /// Embedding is Canon's alone: the settings (or the Export sheet) may ask
    /// for it, and another maker's RAW still stays as it is.
    #[test]
    fn no_raw_but_canons_is_ever_written_into() {
        let mut shot = Shot::new("other-makers");
        let inside = Rules {
            sidecar: false,
            ..FILL
        };
        assert!(
            !inside.beside(&shot.image),
            "a Canon RAW takes them when asked"
        );
        for ext in ["NEF", "arw", "raf", "orf", "rw2", "rwl", "pef", "srw"] {
            shot.image = shot.folder.join(format!("{ext}.{ext}"));
            fs::write(&shot.image, b"raw").unwrap();
            let out = shot.write(&values(4, "", &["Porsche"], ""), &inside, None);
            assert_eq!(out.target, sidecar_for(&shot.image));
            assert_eq!(shot.packet().rating.as_deref(), Some("4"));
            assert_eq!(fs::read(&shot.image).unwrap(), b"raw", "{ext}");
            assert_eq!(crate::raw::file_rating(&shot.image), Some(4), "{ext}");
        }
    }

    /// With ExifTool on the PATH: a JPEG carries it all inside.
    #[test]
    fn a_jpeg_takes_its_words_inside_by_the_same_rule() {
        if Command::new("exiftool").arg("-ver").output().is_err() {
            return;
        }
        let shot = Shot::new("jpeg");
        let jpeg = shot.folder.join("frame.jpg");
        image::RgbImage::new(16, 16).save(&jpeg).unwrap();
        let mut writer = MetadataWriter::new("exiftool");
        let mut write = |wanted: &Values, last: Option<&Written>| {
            let before = Before {
                written: last.cloned(),
                ..Before::default()
            };
            writer.write(&jpeg, wanted, &FILL, &before).unwrap()
        };
        let mut wanted = values(4, "Blue", &["Porsche", "66"], "pick");
        wanted.caption = Some("A Porsche".into());
        let first = write(&wanted, None);
        assert!(first.changed);
        assert_eq!(first.target, jpeg);
        assert_eq!(
            first.written.said.flag, None,
            "Greycard's flag stands beside a photo only"
        );
        assert!(!write(&wanted, Some(&first.written)).changed);
        let read = |tool: &mut MetadataWriter| tool.said_inside(&jpeg).unwrap();
        let mut look = MetadataWriter::new("exiftool");
        let (packet, iptc) = read(&mut look);
        assert_eq!(packet.rating.as_deref(), Some("4"));
        assert_eq!(packet.caption.as_deref(), Some("A Porsche"));
        assert_eq!(packet.keywords, Some(words(&["Porsche", "66"])));
        assert_eq!(iptc, words(&["Porsche", "66"]));
        let second = write(
            &values(-1, "Red", &["Porsche"], "reject"),
            Some(&first.written),
        );
        assert!(second.changed);
        let (packet, iptc) = read(&mut look);
        assert_eq!(packet.rating.as_deref(), Some("-1"));
        assert_eq!(packet.label.as_deref(), Some("Red"));
        assert_eq!(packet.caption, None);
        assert_eq!(packet.keywords, Some(words(&["Porsche"])));
        assert_eq!(iptc, words(&["Porsche"]));
    }

    /// A temp folder that becomes writable again when it goes away, however
    /// the test ended.
    #[cfg(unix)]
    struct TempDir(PathBuf);

    #[cfg(unix)]
    impl TempDir {
        fn new(name: &str) -> TempDir {
            let folder = std::env::temp_dir()
                .join(format!("conrod-io-writer-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            TempDir(folder)
        }
    }

    #[cfg(unix)]
    impl Drop for TempDir {
        fn drop(&mut self) {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
            }
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// Read-only folder: ExifTool cannot create its working file there, and
    /// the write must say so — from stderr — instead of reporting the stdout
    /// summary. The same stay-open writer then writes fine once the folder
    /// is writable again.
    #[cfg(unix)]
    #[test]
    #[ignore = "needs a working ExifTool ($EXIFTOOL or on PATH) and a non-root POSIX user, so a 0555 folder binds; run explicitly with --ignored"]
    fn a_write_into_a_read_only_folder_says_why_and_recovers() {
        let exe = std::env::var("EXIFTOOL")
            .ok()
            .filter(|exe| !exe.is_empty())
            .unwrap_or_else(|| "exiftool".to_string());
        assert!(
            Command::new(&exe)
                .arg("-ver")
                .output()
                .is_ok_and(|out| out.status.success()),
            "needs a working ExifTool at {exe} (set EXIFTOOL)"
        );
        use std::os::unix::fs::PermissionsExt;
        let dir = TempDir::new("readonly");
        let jpeg = dir.0.join("frame.jpg");
        image::RgbImage::new(16, 16).save(&jpeg).unwrap();
        let mut writer = MetadataWriter::new(exe);
        let wanted = values(4, "Blue", &["Porsche"], "");
        let before = Before::default();

        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o555)).unwrap();
        // Permissions that do not bind (a root runner) prove nothing.
        let probe = dir.0.join("probe");
        assert!(
            OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&probe)
                .is_err(),
            "a 0555 folder must bind; run as a non-root POSIX user"
        );
        let failed = writer.write(&jpeg, &wanted, &FILL, &before).unwrap_err();
        let message = failed.to_string();
        assert!(
            message.contains("Error creating file"),
            "stderr's reason, not the summary: {message}"
        );
        // The stay-open process is unharmed: it still reads the file.
        let (packet, _) = writer.said_inside(&jpeg).unwrap();
        assert_eq!(packet.rating, None);

        fs::set_permissions(&dir.0, fs::Permissions::from_mode(0o755)).unwrap();
        let done = writer.write(&jpeg, &wanted, &FILL, &before).unwrap();
        assert!(done.changed);
        let (packet, _) = writer.said_inside(&jpeg).unwrap();
        assert_eq!(packet.rating.as_deref(), Some("4"));
        assert_eq!(packet.label.as_deref(), Some("Blue"));
    }
}
