//! Presets for any photo program: Conrod's own library, each program's
//! own presets on this computer, and applying one preset with one
//! program.
//!
//! A preset is a Conrod thing, not a Greycard thing. The catalogue is
//! Conrod's library (`<conrod home>/presets/`, originals kept byte for
//! byte) plus each program's own presets: Greycard's store through its
//! CLI, Lightroom's preset folders read only, darktable's own styles
//! once its io module lands. The same preset in two places is one row
//! (Lightroom: same UUID; otherwise identical bytes). Importing preset
//! files is its own feature: it works with no album open, no photo
//! chosen, and neither program installed.
//!
//! Adding a program means implementing [`PresetProgram`] once (in its
//! own file here) and adding it to [`programs`]: commands, settings and
//! the catalogue never branch on a program id. Presets are only ever
//! applied by an explicit press; nothing here runs during an import or
//! scan, edited photos are skipped unless asked (unknown counts as
//! edited), and no success is reported that was not observed.

pub(crate) mod darktable;
mod greycard;
mod lightroom;

use crate::commands::{PresetApplyArgs, PresetsAddToArgs, PresetsImportArgs, PresetsKeepArgs};
use crate::desktop::{Desktop, Result};
use crate::{err, lock};
use conrod_core::tasks::Task;
use rusqlite::params_from_iter;
use serde::Serialize;
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// The largest preset file Conrod will read. Presets are small text
/// files; a bigger file is not one, or not one worth reading whole.
pub(crate) const MAX_PRESET_BYTES: u64 = 16 * 1024 * 1024;

/// Every preset format Conrod knows, as file extensions.
const ALL_FORMATS: [&str; 4] = ["xmp", "lrtemplate", "gcp", "dtstyle"];

/// What a program's own code needs from the machine: the desktop (for
/// the library, the bridge folder and settings) plus test overrides for
/// the Greycard binary and Lightroom's folders, so tests use temp dirs
/// and a stub CLI, never the photographer's real folders.
pub(crate) struct ProgramContext<'a> {
    pub desktop: &'a Desktop,
    pub greycard_binary: Option<PathBuf>,
    pub lightroom_roots: Option<Vec<PathBuf>>,
    /// Some in tests: the CameraRaw `Settings` folder. `Some` to a
    /// path that does not exist means "no such folder here".
    pub lightroom_settings_dir: Option<PathBuf>,
    pub lightroom_ready: Option<bool>,
    /// Some in tests: darktable's config folder (its `data.db` and
    /// `library.db` live there). `Some` to a path that does not exist
    /// means no config folder was found there.
    pub darktable_config: Option<PathBuf>,
    /// Some in tests: Greycard's preset store dir for `presets_add_to`.
    pub greycard_store_dir: Option<PathBuf>,
}

impl<'a> ProgramContext<'a> {
    pub(crate) fn new(desktop: &'a Desktop) -> ProgramContext<'a> {
        ProgramContext {
            desktop,
            greycard_binary: None,
            lightroom_roots: None,
            lightroom_settings_dir: None,
            lightroom_ready: None,
            darktable_config: None,
            greycard_store_dir: None,
        }
    }
}

/// One photo program a preset can be applied with. Implementations live
/// in their own files (`greycard.rs`, `lightroom.rs`, `darktable.rs`);
/// the commands iterate [`programs`] and never match on a program id.
pub(crate) trait PresetProgram: Send + Sync {
    /// The wire id (`greycard`, `lightroom`, `darktable`).
    fn id(&self) -> &'static str;
    /// The name shown to the photographer.
    fn name(&self) -> &'static str;
    /// Whether this program can apply a preset on this computer, and
    /// when it cannot, why, in plain words.
    fn readiness(&self, ctx: &ProgramContext) -> (bool, String);
    /// Whether this program can apply a preset of `format` at all.
    fn accepts_format(&self, format: &str) -> bool;
    /// This program's own presets on this computer, and one problem line
    /// for each source that could not be read. A missing program is an
    /// empty list with no problem: readiness says why.
    fn own_presets(&self, ctx: &ProgramContext) -> (Vec<PresetFile>, Vec<String>);
    /// Apply `preset` to `files` (existing files of the scope only; the
    /// caller has already counted missing ones). `include_edited` is
    /// the caller's ask. The outcome counts only what was observed:
    /// Lightroom reports `waiting`, never `applied`.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        &self,
        ctx: &ProgramContext,
        job: i64,
        preset: &CatalogPreset,
        files: &[PathBuf],
        include_edited: bool,
        stop: &AtomicBool,
        task: &Task,
    ) -> Result<ApplyOutcome>;
}

/// Every photo program Conrod knows, in catalogue order.
pub(crate) fn programs() -> Vec<Box<dyn PresetProgram>> {
    vec![
        Box::new(lightroom::LightroomProgram),
        Box::new(greycard::GreycardProgram),
        Box::new(darktable::DarktableProgram),
    ]
}

/// One preset file found in one source (the library or a program).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PresetFile {
    pub name: String,
    pub group: String,
    pub uuid: Option<String>,
    pub format: &'static str,
    /// `library`, `greycard`, `lightroom` or `darktable`.
    pub origin: &'static str,
    pub path: PathBuf,
    pub detail: String,
    /// Hex SHA-256 of the file's bytes.
    pub sha: String,
    /// The name written inside the file, when it writes one (a folder
    /// or file name is not one). Lightroom finds presets by this.
    pub internal_name: Option<String>,
    /// The group written inside the file, when it writes one.
    pub internal_group: Option<String>,
}

impl PresetFile {
    /// The stable opaque id: the format and the UUID when the file has
    /// one, else the hash of its bytes. The same preset found in the
    /// library and in a program carries the same id in both places.
    pub(crate) fn id_key(&self) -> String {
        match &self.uuid {
            Some(uuid) if !uuid.trim().is_empty() => {
                format!("{}:{}", self.format, uuid.trim().to_lowercase())
            }
            _ => format!("{}:{}", self.format, self.sha),
        }
    }
}

/// One catalogue row: a preset from every source that holds it, merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CatalogPreset {
    pub id: String,
    pub name: String,
    pub group: String,
    pub format: &'static str,
    /// `library` when Conrod's library holds it, else the program's.
    pub origin: &'static str,
    pub path: String,
    pub detail: String,
    pub uuid: Option<String>,
    pub sha: String,
    /// Programs that can apply this format.
    pub programs: Vec<String>,
    /// Programs that already hold this preset on this computer.
    pub holders: Vec<&'static str>,
    /// The name written inside the preset file (Lightroom finds a
    /// preset by exact name and, when supplied, group).
    pub file_name: String,
    /// The group written inside the preset file. With `None` the bridge tries
    /// "User Presets" first, then a unique match across all folders.
    pub file_group: Option<String>,
    /// True only when Conrod's library holds the preset.
    pub removable: bool,
    /// False only for a remembered preset no source lists any more.
    pub available: bool,
    pub remembered: bool,
}

/// What one program's apply did, counted only as observed.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ApplyOutcome {
    pub applied: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub failed: Vec<FailedFile>,
    /// Photos in a waiting package (Lightroom), never applied here.
    pub waiting: usize,
    /// The outcome is a readiness report (Lightroom), not an apply:
    /// its words say the preset is ready for photos, never applied.
    pub ready_for: bool,
    /// Lines the task's words must carry (a restart, an import, ...).
    pub notes: Vec<String>,
}

/// One file an apply could not finish, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct FailedFile {
    pub path: String,
    pub error: String,
}

// --- reading preset files ----------------------------------------------------

/// The format a path names, by extension.
fn format_of_path(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    ALL_FORMATS.iter().find(|f| **f == ext).copied()
}

/// The format id for a wire word, or `xmp` when the word names none.
fn format_static(word: &str) -> &'static str {
    match word {
        "lrtemplate" => "lrtemplate",
        "gcp" => "gcp",
        "dtstyle" => "dtstyle",
        _ => "xmp",
    }
}

pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Why a preset file was refused, and which kind of refusal it was.
/// A file that reads fine but simply is not a preset (a profile, a
/// defaults file, one photo's sidecar) is `NotPreset`: program folders
/// are full of those beside real presets, so listing one is silent.
/// A file that cannot be opened, is too large, or is damaged is
/// `Damaged`, and a listing reports it as a problem. A file imported
/// by hand is refused either way, with its reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum RefusalKind {
    NotPreset,
    Damaged,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    kind: RefusalKind,
    message: String,
}

impl Refusal {
    pub(crate) fn not_preset(message: &str) -> Refusal {
        Refusal {
            kind: RefusalKind::NotPreset,
            message: message.to_string(),
        }
    }

    pub(crate) fn damaged(message: String) -> Refusal {
        Refusal {
            kind: RefusalKind::Damaged,
            message,
        }
    }

    pub(crate) fn reason(&self) -> &str {
        &self.message
    }

    pub(crate) fn is_not_preset(&self) -> bool {
        self.kind == RefusalKind::NotPreset
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Refusal {}

/// Decode preset bytes to text: UTF-16 (with or without a BOM, as some
/// Lightroom exports write it), a UTF-8 BOM, or plain UTF-8.
pub(crate) fn decode_text(bytes: &[u8]) -> std::result::Result<String, Refusal> {
    fn utf16(bytes: &[u8], little: bool) -> String {
        let units: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| {
                if little {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();
        char::decode_utf16(units)
            .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
            .collect()
    }
    if bytes.starts_with(&[0xff, 0xfe]) {
        return Ok(utf16(&bytes[2..], true));
    }
    if bytes.starts_with(&[0xfe, 0xff]) {
        return Ok(utf16(&bytes[2..], false));
    }
    if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
        return String::from_utf8(bytes[3..].to_vec())
            .map_err(|_| Refusal::damaged("This file is damaged or is not a preset".to_string()));
    }
    // No BOM: UTF-16 XML starts `<` then a NUL byte, in one order or the
    // other. Anything else is read as UTF-8 and refused if it is not.
    if bytes.len() >= 4 && bytes[0] != 0 && bytes[1] == 0 && bytes[3] == 0 {
        return Ok(utf16(bytes, true));
    }
    if bytes.len() >= 4 && bytes[0] == 0 && bytes[2] == 0 && bytes[1] != 0 {
        return Ok(utf16(bytes, false));
    }
    String::from_utf8(bytes.to_vec())
        .map_err(|_| Refusal::damaged("This file is damaged or is not a preset".to_string()))
}

/// Decode the XML entities preset text carries (`&amp;`, a name with an
/// accent as a number, and friends). Unknown entities are left as written.
pub(crate) fn decode_xml_entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let Some(semi) = tail.find(';') else {
            out.push('&');
            break;
        };
        let entity = &tail[..semi];
        let decoded: Option<String> = match entity {
            "amp" => Some("&".into()),
            "lt" => Some("<".into()),
            "gt" => Some(">".into()),
            "quot" => Some("\"".into()),
            "apos" => Some("'".into()),
            _ => entity
                .strip_prefix("#x")
                .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                .or_else(|| entity.strip_prefix('#').and_then(|dec| dec.parse().ok()))
                .and_then(char::from_u32)
                .map(|ch| ch.to_string()),
        };
        match decoded {
            Some(decoded) => {
                out.push_str(&decoded);
                rest = &tail[semi + 1..];
            }
            None => {
                out.push('&');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// One preset file parsed for its catalogue fields. `name` is `None`
/// when the file names none (the caller falls back to the file name);
/// `group` is empty then too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParsedPreset {
    pub name: Option<String>,
    pub group: String,
    pub uuid: Option<String>,
    pub detail: String,
    pub format: &'static str,
}

/// An `attr="value"` (either quote) from one XML tag's text.
fn xml_attr(tag: &str, attr: &str) -> Option<String> {
    let needle = format!("{attr}=");
    let at = tag.find(&needle)? + needle.len();
    let tail = &tag[at..];
    let quote = tail.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let end = tail[1..].find(quote)? + 1;
    Some(decode_xml_entities(&tail[1..end]))
}

/// The first `<rdf:li>` text inside the first `<elem>` element, and never
/// beyond that element: a preset saved without a group has an empty
/// `<rdf:li xml:lang="x-default"/>` there, which is no text.
fn rdf_alt_text(text: &str, elem: &str) -> Option<String> {
    let start = text.find(&format!("<{elem}>"))? + elem.len() + 2;
    let end = text[start..].find(&format!("</{elem}>"))? + start;
    let inner = &text[start..end];
    let li = inner.find("<rdf:li")?;
    let value_start = inner[li..].find('>')? + li + 1;
    if inner[..value_start].ends_with("/>") {
        return Some(String::new());
    }
    let value_end = inner[value_start..].find("</rdf:li>")? + value_start;
    Some(decode_xml_entities(inner[value_start..value_end].trim()))
}

/// Parse a Lightroom `.xmp` preset: the main description's UUID, name
/// and group. A photo sidecar and a Look profile are refused with a
/// reason; a real preset's nested Look reference is not itself a Look.
fn parse_xmp(text: &str) -> std::result::Result<ParsedPreset, Refusal> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let Some(desc_at) = text.find("<rdf:Description") else {
        return Err(Refusal::not_preset(
            "This file holds the edits of one photo. It is not a preset",
        ));
    };
    let tag_end = text[desc_at..].find('>').map(|at| desc_at + at);
    let tag = tag_end.map_or("", |end| &text[desc_at..end]);
    let preset_type = xml_attr(tag, "crs:PresetType");
    if preset_type
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("look"))
    {
        return Err(Refusal::not_preset(
            "This is a Lightroom profile, not a preset",
        ));
    }
    // A Look inside the preset has a name and a group of its own.
    let own = &text[..text.find("<crs:Look>").unwrap_or(text.len())];
    let name = rdf_alt_text(own, "crs:Name")
        .filter(|name| !name.trim().is_empty())
        .or_else(|| xml_attr(tag, "crs:Name"));
    let group = rdf_alt_text(own, "crs:Group")
        .filter(|group| !group.trim().is_empty())
        .or_else(|| xml_attr(tag, "crs:Cluster"))
        .unwrap_or_default()
        .trim()
        .to_string();
    // The preset's own UUID is the main description's; a nested Look
    // carries one too, later in the file, and is not this preset's.
    let uuid = xml_attr(tag, "crs:UUID")
        .or_else(|| xml_attr(own, "crs:UUID"))
        .filter(|uuid| !uuid.trim().is_empty());
    let looks_preset = preset_type
        .as_deref()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("normal"))
        || uuid.is_some()
        || rdf_alt_text(own, "crs:Name").is_some();
    if !looks_preset {
        return Err(Refusal::not_preset(if text.contains("xmpMM:DocumentID") {
            "This file holds the edits of one photo. It is not a preset"
        } else {
            "This is not a preset file"
        }));
    }
    Ok(ParsedPreset {
        name: name.map(|name| name.trim().to_string()),
        group,
        uuid,
        detail: String::new(),
        format: "xmp",
    })
}

/// One Lua string field (`key = "..."`), escapes decoded. The
/// `.lrtemplate` is data, parsed tolerantly and never executed.
fn lua_string_field(text: &str, key: &str) -> Option<String> {
    let mut search = text;
    while let Some(at) = search.find(key) {
        let before_ok = search[..at]
            .chars()
            .next_back()
            .is_none_or(|ch| !(ch.is_alphanumeric() || ch == '_'));
        let after = &search[at + key.len()..];
        let trimmed = after.trim_start();
        if before_ok {
            if let Some(rest) = trimmed.strip_prefix('=') {
                let rest = rest.trim_start();
                if let Some(body) = rest.strip_prefix('"') {
                    let mut out = String::new();
                    let mut chars = body.chars();
                    while let Some(ch) = chars.next() {
                        match ch {
                            '"' => return Some(out),
                            '\\' => match chars.next() {
                                Some('n') => out.push('\n'),
                                Some('t') => out.push('\t'),
                                Some('r') => out.push('\r'),
                                Some(other) => out.push(other),
                                None => break,
                            },
                            other => out.push(other),
                        }
                    }
                    return None;
                }
            }
        }
        search = &search[at + key.len()..];
    }
    None
}

/// Parse a Lightroom `.lrtemplate` develop preset template.
fn parse_lrtemplate(text: &str) -> std::result::Result<ParsedPreset, Refusal> {
    let title = lua_string_field(text, "title");
    let internal = lua_string_field(text, "internalName");
    let kind = lua_string_field(text, "type");
    if let Some(kind) = &kind {
        if !kind.eq_ignore_ascii_case("develop") {
            return Err(Refusal::not_preset(
                "This Lightroom file is not a preset for editing photos",
            ));
        }
    }
    let uuid = lua_string_field(text, "uuid");
    let id = lua_string_field(text, "id");
    if (title.is_none() && internal.is_none())
        || (uuid.is_none() && id.is_none() && !text.contains("settings"))
    {
        return Err(Refusal::not_preset("This is not a Lightroom preset"));
    }
    Ok(ParsedPreset {
        name: title.or(internal),
        group: String::new(),
        uuid,
        detail: String::new(),
        format: "lrtemplate",
    })
}

/// A Greycard section id as the CLI row prints it.
fn section_title(id: &str) -> String {
    match id {
        "bw" => "Black and white".to_string(),
        "mixer" => "Color mixer".to_string(),
        "grading" => "Color grading".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

/// Parse a Greycard `.gcp` preset: its JSON name and sections.
pub(crate) fn parse_gcp(text: &str) -> std::result::Result<ParsedPreset, Refusal> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| Refusal::damaged("This file is damaged or is not a preset".to_string()))?;
    let name = value
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| !name.trim().is_empty())
        .ok_or_else(|| Refusal::not_preset("This is not a Greycard preset"))?
        .trim()
        .to_string();
    let detail = value
        .get("sections")
        .and_then(Value::as_array)
        .map(|sections| {
            sections
                .iter()
                .filter_map(Value::as_str)
                .map(section_title)
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    Ok(ParsedPreset {
        name: Some(name),
        group: String::new(),
        uuid: value
            .get("uuid")
            .and_then(Value::as_str)
            .filter(|uuid| !uuid.trim().is_empty())
            .map(str::to_string),
        detail,
        format: "gcp",
    })
}

/// Read one preset file whole (bounded), returning its parse and the
/// hash of its bytes. Refusals carry their reason.
pub(crate) fn read_preset(path: &Path) -> std::result::Result<(ParsedPreset, String), Refusal> {
    let format = format_of_path(path)
        .ok_or_else(|| Refusal::not_preset("Conrod does not know this kind of file"))?;
    let len = std::fs::metadata(path)
        .map(|meta| meta.len())
        .map_err(|e| Refusal::damaged(format!("cannot read {} ({e})", path.display())))?;
    if len > MAX_PRESET_BYTES {
        return Err(Refusal::damaged(
            "This preset file is too large".to_string(),
        ));
    }
    let bytes = std::fs::read(path)
        .map_err(|e| Refusal::damaged(format!("cannot read {} ({e})", path.display())))?;
    if bytes.len() as u64 > MAX_PRESET_BYTES {
        return Err(Refusal::damaged(
            "This preset file is too large".to_string(),
        ));
    }
    let sha = sha256_hex(&bytes);
    let text = decode_text(&bytes)?;
    let parsed = match format {
        "xmp" => parse_xmp(&text)?,
        "lrtemplate" => parse_lrtemplate(&text)?,
        "gcp" => parse_gcp(&text)?,
        _ => darktable::parse_dtstyle(&text)?,
    };
    Ok((parsed, sha))
}

/// Every file under `root` (recursively, symlink loops cut by canonical
/// directory) whose extension is in `exts`, in walk order.
pub(crate) fn walk_files(root: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    fn wanted(path: &Path, exts: &[&str]) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| exts.iter().any(|want| e.eq_ignore_ascii_case(want)))
    }
    fn walk(dir: &Path, exts: &[&str], out: &mut Vec<PathBuf>, seen: &mut HashSet<PathBuf>) {
        let Ok(canonical) = dir.canonicalize() else {
            return;
        };
        if !seen.insert(canonical) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, exts, out, seen);
            } else if wanted(&path, exts) {
                out.push(path);
            }
        }
    }
    let mut seen = HashSet::new();
    walk(root, exts, out, &mut seen);
}

/// A file name safe to write on any system: no separators or reserved
/// characters, no trailing dot or space, and Windows reserveds
/// (`CON`, `NUL`, `COM1`, ...) prefixed.
pub(crate) fn sanitize_file_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let cleaned = cleaned.trim_matches([' ', '.']).to_string();
    let stem = cleaned.split('.').next().unwrap_or_default();
    const RESERVED: [&str; 22] = [
        "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
        "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
    ];
    if RESERVED.contains(&stem.to_ascii_lowercase().as_str()) {
        format!("_{cleaned}")
    } else if cleaned.is_empty() {
        "preset".to_string()
    } else {
        cleaned
    }
}

/// A group as a folder path under a preset root, each part sanitized.
pub(crate) fn sanitize_group_path(group: &str) -> PathBuf {
    let mut out = PathBuf::new();
    for part in group.split(['/', '\\']) {
        let part = part.trim();
        if part.is_empty() || part == "." || part == ".." {
            continue;
        }
        out.push(sanitize_file_name(part));
    }
    out
}

/// Conrod's own preset library: `<conrod home>/presets/`.
fn library_root(d: &Desktop) -> PathBuf {
    d.root.join("presets")
}

/// The library's presets, with the folder group a file with no group of
/// its own keeps. Unreadable files are one problem line each.
fn scan_library(root: &Path) -> (Vec<PresetFile>, Vec<String>) {
    let mut files = Vec::new();
    let mut problems = Vec::new();
    if !root.is_dir() {
        return (files, problems);
    }
    let mut found = Vec::new();
    walk_files(root, &ALL_FORMATS, &mut found);
    found.sort();
    for path in found {
        match read_preset(&path) {
            Ok((parsed, sha)) => {
                let group = if !parsed.group.trim().is_empty() {
                    parsed.group.clone()
                } else {
                    path.strip_prefix(root)
                        .ok()
                        .and_then(|rel| rel.parent())
                        .map(|parent| {
                            parent
                                .components()
                                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                                .collect::<Vec<_>>()
                                .join("/")
                        })
                        .unwrap_or_default()
                };
                let name = parsed
                    .name
                    .clone()
                    .unwrap_or_else(|| {
                        path.file_stem()
                            .map(|s| s.to_string_lossy().into_owned())
                            .unwrap_or_default()
                    })
                    .trim()
                    .to_string();
                if name.is_empty() {
                    problems.push(format!(
                        "Library preset {} could not be read: this preset has no name",
                        path.display()
                    ));
                    continue;
                }
                files.push(PresetFile {
                    name,
                    group,
                    uuid: parsed.uuid,
                    format: parsed.format,
                    origin: "library",
                    path,
                    detail: parsed.detail,
                    sha,
                    internal_name: parsed.name.clone(),
                    internal_group: (!parsed.group.trim().is_empty()).then(|| parsed.group.clone()),
                });
            }
            Err(refusal) if refusal.is_not_preset() => {
                // Readable, simply not a preset: leave it out silently.
            }
            Err(refusal) => problems.push(format!(
                "Library preset {} could not be read: {}",
                path.display(),
                refusal.reason()
            )),
        }
    }
    (files, problems)
}

/// The merged catalogue: the library first (its path and origin win),
/// then each program's own presets. Returns the rows, one problem line
/// per unreadable source, and each program's readiness.
fn build_catalogue(
    ctx: &ProgramContext,
) -> (
    Vec<CatalogPreset>,
    Vec<String>,
    Vec<(&'static str, &'static str, bool, String)>,
) {
    let programs = programs();
    let root = library_root(ctx.desktop);
    let (library, mut problems) = scan_library(&root);
    let mut sources: Vec<PresetFile> = library;
    for program in &programs {
        let (own, own_problems) = program.own_presets(ctx);
        sources.extend(own);
        problems.extend(own_problems);
    }
    let mut by_id: BTreeMap<String, CatalogPreset> = BTreeMap::new();
    for file in sources {
        let id = file.id_key();
        match by_id.get_mut(&id) {
            Some(row) => {
                if row.group.trim().is_empty() && !file.group.trim().is_empty() {
                    row.group = file.group.clone();
                }
                if row.detail.trim().is_empty() && !file.detail.trim().is_empty() {
                    row.detail = file.detail.clone();
                }
                // The in-file name and group win over any folder or
                // library spelling: Lightroom looks presets up by the
                // name and group written inside the file.
                if row.file_group.is_none() {
                    row.file_group = file.internal_group.clone();
                }
                if let Some(internal) = &file.internal_name {
                    if row.file_name == row.name {
                        row.file_name = internal.clone();
                    }
                }
                if file.origin != "library" && !row.holders.contains(&file.origin) {
                    row.holders.push(file.origin);
                }
            }
            None => {
                let holders = if file.origin == "library" {
                    Vec::new()
                } else {
                    vec![file.origin]
                };
                by_id.insert(
                    id.clone(),
                    CatalogPreset {
                        id,
                        name: file.name.clone(),
                        group: file.group.clone(),
                        format: file.format,
                        origin: file.origin,
                        path: file.path.to_string_lossy().into_owned(),
                        detail: file.detail.clone(),
                        uuid: file.uuid.clone(),
                        sha: file.sha.clone(),
                        programs: programs
                            .iter()
                            .filter(|p| p.accepts_format(file.format))
                            .map(|p| p.id().to_string())
                            .collect(),
                        holders,
                        file_name: file
                            .internal_name
                            .clone()
                            .unwrap_or_else(|| file.name.clone()),
                        file_group: file.internal_group.clone(),
                        removable: file.origin == "library",
                        available: true,
                        remembered: false,
                    },
                );
            }
        }
    }
    let mut rows: Vec<CatalogPreset> = by_id.into_values().collect();
    rows.sort_by(|a, b| {
        a.group
            .to_lowercase()
            .cmp(&b.group.to_lowercase())
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            .then_with(|| a.format.cmp(b.format))
            .then_with(|| a.id.cmp(&b.id))
    });
    let infos = programs
        .iter()
        .map(|p| {
            let (ready, note) = p.readiness(ctx);
            (p.id(), p.name(), ready, note)
        })
        .collect();
    (rows, problems, infos)
}

// --- scopes, counts, the remembered preset -----------------------------------

/// The photos one apply works on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PresetScope {
    /// Every effective keeper: a hand pick, or the engine's suggested pick
    /// when its burst has no hand pick (the UI's keeper rule, in SQL).
    Keepers,
    /// The hand picks only (`images.picked`).
    Picked,
    /// Exactly these photos, as the review screen selected them (or the one
    /// photo of a single-photo ask).
    Selected(Vec<i64>),
}

impl PresetScope {
    pub fn word(&self) -> &'static str {
        match self {
            PresetScope::Keepers => "keepers",
            PresetScope::Picked => "picked",
            PresetScope::Selected(_) => "selected",
        }
    }
}

/// The scope a command names. Word spellings are forgiving (`all` and
/// `suggested_keepers` both mean every suggested keeper); a missing scope
/// follows an `imageId`/`imageIds` when one is given and keepers otherwise.
pub(crate) fn preset_scope(
    scope: Option<&str>,
    image_ids: &[i64],
    image_id: Option<i64>,
) -> Result<PresetScope> {
    let word = scope
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase()
        .replace('-', "_");
    match word.as_str() {
        "keepers" | "keeper" | "all" | "all_keepers" | "suggested" | "suggested_keepers" => {
            Ok(PresetScope::Keepers)
        }
        "picked" | "hand_picked" | "hand_picks" => Ok(PresetScope::Picked),
        "selected" | "selection" => {
            if image_ids.is_empty() {
                return Err("Select a photo first".to_string());
            }
            Ok(PresetScope::Selected(image_ids.to_vec()))
        }
        "single" | "photo" | "image" => {
            let id = image_id
                .or_else(|| image_ids.first().copied())
                .ok_or_else(|| "Select a photo first".to_string())?;
            Ok(PresetScope::Selected(vec![id]))
        }
        "" => {
            if let Some(id) = image_id {
                Ok(PresetScope::Selected(vec![id]))
            } else if !image_ids.is_empty() {
                Ok(PresetScope::Selected(image_ids.to_vec()))
            } else {
                Ok(PresetScope::Keepers)
            }
        }
        other => Err(format!(
            "Unknown preset scope {other:?}; use keepers, picked or selected"
        )),
    }
}

/// The files a scope resolves to, in album order, and the selected photo ids
/// that are not in this album at all.
pub(crate) struct ScopedFiles {
    pub files: Vec<PathBuf>,
    pub missing_ids: Vec<i64>,
}

pub(crate) fn resolve_scope_files(
    d: &Desktop,
    job: i64,
    scope: &PresetScope,
) -> Result<ScopedFiles> {
    let reader = lock(&d.reader);
    let mut files: Vec<PathBuf> = Vec::new();
    let mut missing_ids: Vec<i64> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut take = |path: String, files: &mut Vec<PathBuf>| {
        let path = PathBuf::from(path);
        if seen.insert(path.clone()) {
            files.push(path);
        }
    };
    match scope {
        PresetScope::Keepers => {
            let sql = format!(
                "SELECT i.path FROM images i WHERE i.job_id=? \
                 AND COALESCE(i.copy_of,0)=0 AND {} ORDER BY i.id",
                crate::verdict::KEEPER
            );
            let mut stmt = reader.prepare(&sql).map_err(err)?;
            let rows = stmt
                .query_map([job], |r| r.get::<_, String>(0))
                .map_err(err)?;
            for row in rows {
                take(row.map_err(err)?, &mut files);
            }
        }
        PresetScope::Picked => {
            let mut stmt = reader
                .prepare(
                    "SELECT i.path FROM images i WHERE i.job_id=? \
                     AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.picked,0)=1 \
                     AND COALESCE(i.rejected,0)=0 ORDER BY i.id",
                )
                .map_err(err)?;
            let rows = stmt
                .query_map([job], |r| r.get::<_, String>(0))
                .map_err(err)?;
            for row in rows {
                take(row.map_err(err)?, &mut files);
            }
        }
        PresetScope::Selected(ids) => {
            if !ids.is_empty() {
                let marks = ids.iter().map(|_| "?").collect::<Vec<_>>().join(",");
                let sql = format!(
                    "SELECT i.id,i.path FROM images i WHERE i.job_id=? \
                     AND i.id IN ({marks}) ORDER BY i.id"
                );
                let mut stmt = reader.prepare(&sql).map_err(err)?;
                let params: Vec<i64> = std::iter::once(job).chain(ids.iter().copied()).collect();
                let rows = stmt
                    .query_map(params_from_iter(params.iter()), |r| {
                        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
                    })
                    .map_err(err)?;
                let mut found: HashSet<i64> = HashSet::new();
                for row in rows {
                    let (id, path) = row.map_err(err)?;
                    found.insert(id);
                    take(path, &mut files);
                }
                let mut noted: HashSet<i64> = HashSet::new();
                for id in ids {
                    if !found.contains(id) && noted.insert(*id) {
                        missing_ids.push(*id);
                    }
                }
            }
        }
    }
    Ok(ScopedFiles { files, missing_ids })
}

/// An album's picked and keeper counts, the numbers the preset picker shows
/// beside its scopes.
fn album_counts(d: &Desktop, job: i64) -> Result<(i64, i64)> {
    let reader = lock(&d.reader);
    let picked: i64 = reader
        .query_row(
            "SELECT count(*) FROM images i WHERE i.job_id=? \
             AND COALESCE(i.copy_of,0)=0 AND COALESCE(i.picked,0)=1 \
             AND COALESCE(i.rejected,0)=0",
            [job],
            |r| r.get(0),
        )
        .map_err(err)?;
    let keepers: i64 = reader
        .query_row(
            &format!(
                "SELECT count(*) FROM images i WHERE i.job_id=? \
                 AND COALESCE(i.copy_of,0)=0 AND {}",
                crate::verdict::KEEPER
            ),
            [job],
            |r| r.get(0),
        )
        .map_err(err)?;
    Ok((picked, keepers))
}

/// The preset an album itself remembers, from its own `settings_json` (not
/// the merged settings, whose global copy is only a default for new albums).
/// An album stored before the rename still carries the Greycard-only keys.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct Remembered {
    id: String,
    name: String,
    program: String,
}

impl Remembered {
    fn any(&self) -> bool {
        !self.id.is_empty() || !self.name.is_empty()
    }
}

fn remembered_preset(d: &Desktop, job: i64) -> Remembered {
    let raw: Option<String> = lock(&d.reader)
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .ok()
        .flatten();
    let map: Option<Map<String, Value>> = raw.and_then(|s| serde_json::from_str(&s).ok());
    let get = |key: &str| {
        map.as_ref()
            .and_then(|m| m.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    Remembered {
        id: get("preset"),
        name: get("preset_name"),
        program: get("preset_program"),
    }
}

fn remember_preset(d: &Desktop, job: i64, id: &str, name: &str, program: &str) -> Result<()> {
    let db = lock(&d.db);
    let current: Option<String> = db
        .query_row("SELECT settings_json FROM jobs WHERE id=?", [job], |r| {
            r.get(0)
        })
        .map_err(err)?;
    let mut map: Map<String, Value> = current
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    map.insert("preset".to_string(), Value::String(id.to_string()));
    map.insert("preset_name".to_string(), Value::String(name.to_string()));
    map.insert(
        "preset_program".to_string(),
        Value::String(program.to_string()),
    );
    let text = serde_json::to_string(&map).map_err(err)?;
    db.execute(
        "UPDATE jobs SET settings_json=? WHERE id=?",
        rusqlite::params![text, job],
    )
    .map_err(err)?;
    Ok(())
}

/// One catalogue row as the wire carries it.
fn entry_json(entry: &CatalogPreset) -> Value {
    json!({
        "id": entry.id,
        "name": entry.name,
        "group": entry.group,
        "format": entry.format,
        "origin": entry.origin,
        "path": entry.path,
        "detail": entry.detail,
        "programs": entry.programs,
        "removable": entry.removable,
        "remembered": entry.remembered,
        "available": entry.available,
    })
}

/// `presets_list` against this computer: the merged catalogue, each
/// program's readiness, the album's remembered preset (marked on its
/// row, or added unavailable when no source lists it any more), one
/// problem line per unreadable source, and the album's counts.
pub(crate) fn list_command(d: &Desktop, job: Option<i64>) -> Result<Value> {
    let ctx = ProgramContext::new(d);
    list_with(d, job, &ctx)
}

fn list_with(d: &Desktop, job: Option<i64>, ctx: &ProgramContext) -> Result<Value> {
    if let Some(job) = job {
        crate::library::require_job(d, job)?;
    }
    let (mut entries, problems, infos) = build_catalogue(ctx);
    let remembered = match job {
        Some(job) => remembered_preset(d, job),
        None => Remembered::default(),
    };
    let mut remembered_json = Value::Null;
    if remembered.any() {
        let mut matched_id: Option<String> = None;
        let mut matched_name: Option<String> = None;
        // An id remembers exactly one preset. Matching by name as well
        // could mark (and preselect) a different preset that happens to
        // share the name, so a remembered id matches by id only; when
        // the id is gone the unavailable row below stands for it.
        for entry in &mut entries {
            let by_id = !remembered.id.is_empty() && entry.id == remembered.id;
            if by_id {
                entry.remembered = true;
                matched_id = Some(entry.id.clone());
                matched_name = Some(entry.name.clone());
            }
        }
        if matched_id.is_none() {
            let format_word = remembered.id.split(':').next().unwrap_or("");
            let format = if ALL_FORMATS.contains(&format_word) {
                format_static(format_word)
            } else {
                "xmp"
            };
            let origin: &'static str = match remembered.program.as_str() {
                "greycard" => "greycard",
                "lightroom" => "lightroom",
                "darktable" => "darktable",
                _ => "library",
            };
            let name = if !remembered.name.trim().is_empty() {
                remembered.name.clone()
            } else {
                remembered.id.clone()
            };
            let programs = programs();
            entries.push(CatalogPreset {
                id: remembered.id.clone(),
                name: name.clone(),
                group: String::new(),
                format,
                origin,
                path: String::new(),
                detail: String::new(),
                uuid: None,
                sha: String::new(),
                programs: programs
                    .iter()
                    .filter(|p| p.accepts_format(format))
                    .map(|p| p.id().to_string())
                    .collect(),
                holders: Vec::new(),
                file_name: name.clone(),
                file_group: None,
                removable: false,
                available: false,
                remembered: true,
            });
            entries.sort_by(|a, b| {
                a.group
                    .to_lowercase()
                    .cmp(&b.group.to_lowercase())
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                    .then_with(|| a.format.cmp(b.format))
                    .then_with(|| a.id.cmp(&b.id))
            });
            matched_name = Some(name);
        }
        remembered_json = json!({
            "id": matched_id.unwrap_or_else(|| remembered.id.clone()),
            "name": matched_name.unwrap_or_else(|| remembered.name.clone()),
            "program": remembered.program,
        });
    }
    let (picked, keepers) = match job {
        Some(job) => album_counts(d, job)?,
        None => (0, 0),
    };
    Ok(json!({
        "presets": entries.iter().map(entry_json).collect::<Vec<_>>(),
        "programs": infos
            .iter()
            .map(|(id, name, ready, note)| json!({
                "id": id, "name": name, "ready": ready, "note": note,
            }))
            .collect::<Vec<_>>(),
        "remembered": remembered_json,
        "problems": problems,
        "pickedCount": picked,
        "keeperCount": keepers,
    }))
}

// --- import and remove -------------------------------------------------------

/// Write `bytes` to `dest` by temp file then rename, so a reader never
/// sees a partial preset. The temp file is synced before the rename;
/// on any failure the temp is removed, the error is returned, and
/// whatever was at `dest` is still there untouched.
fn write_atomic_bytes(dest: &Path, bytes: &[u8]) -> std::result::Result<(), String> {
    use std::io::Write;
    use std::sync::atomic::AtomicUsize;
    static N: AtomicUsize = AtomicUsize::new(0);
    let parent = dest.parent().unwrap_or(Path::new(""));
    std::fs::create_dir_all(parent)
        .map_err(|e| format!("cannot create {} ({e})", parent.display()))?;
    let temp = parent.join(format!(
        ".{}.tmp-{}-{}",
        dest.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "preset".to_string()),
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ));
    let write_result = (|| -> std::io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temp)?;
        file.write_all(bytes)?;
        file.sync_all()
    })();
    if let Err(e) = write_result {
        let _ = std::fs::remove_file(&temp);
        return Err(format!("cannot write {} ({e})", temp.display()));
    }
    // `rename` replaces the destination on Windows too, so there is no
    // fallback to try: a failure here keeps the original in place.
    match std::fs::rename(&temp, dest) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(format!("cannot write {} ({e})", dest.display()))
        }
    }
}

/// What importing one candidate file came to.
enum ImportOutcome {
    Imported(PresetFile),
    Unchanged(PresetFile),
    Conflict { name: String },
}

fn import_one(
    candidate: &Path,
    group_hint: &str,
    library: &Path,
    index: &mut Vec<PresetFile>,
    replace: bool,
) -> std::result::Result<ImportOutcome, String> {
    let format = format_of_path(candidate)
        .ok_or_else(|| "Conrod does not know this kind of file".to_string())?;
    let len = std::fs::metadata(candidate)
        .map(|meta| meta.len())
        .map_err(|e| format!("cannot read {} ({e})", candidate.display()))?;
    if len > MAX_PRESET_BYTES {
        return Err("This preset file is too large".to_string());
    }
    let bytes = std::fs::read(candidate)
        .map_err(|e| format!("cannot read {} ({e})", candidate.display()))?;
    if bytes.len() as u64 > MAX_PRESET_BYTES {
        return Err("This preset file is too large".to_string());
    }
    let sha = sha256_hex(&bytes);
    let text = decode_text(&bytes).map_err(|r| r.reason().to_string())?;
    // Imported by hand, every refusal is reported with its reason,
    // whatever its kind.
    let parsed = match format {
        "xmp" => parse_xmp(&text),
        "lrtemplate" => parse_lrtemplate(&text),
        "gcp" => parse_gcp(&text),
        _ => darktable::parse_dtstyle(&text),
    }
    .map_err(|r| r.reason().to_string())?;
    let name = parsed
        .name
        .clone()
        .unwrap_or_else(|| {
            candidate
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default()
        })
        .trim()
        .to_string();
    if name.is_empty() {
        return Err("This preset has no name".to_string());
    }
    let group = if !parsed.group.trim().is_empty() {
        parsed.group.clone()
    } else {
        group_hint.to_string()
    };
    // Library identity: the same UUID in the same format, else the
    // same format + group + name. Two packs can both hold a preset
    // called "01" in different formats or groups; only the match is
    // ever a conflict, an unchanged copy, or a replace target.
    let same_uuid = |a: &Option<String>, b: &Option<String>| matches!((a, b), (Some(a), Some(b)) if !a.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim()));
    let at = index
        .iter()
        .position(|file| file.format == parsed.format && same_uuid(&file.uuid, &parsed.uuid))
        .or_else(|| {
            index.iter().position(|file| {
                file.format == parsed.format
                    && file.group.trim().eq_ignore_ascii_case(group.trim())
                    && file.name.trim().eq_ignore_ascii_case(name.trim())
            })
        });
    if let Some(at) = at {
        let existing = index[at].clone();
        if existing.sha == sha {
            return Ok(ImportOutcome::Unchanged(existing));
        }
        if !replace {
            return Ok(ImportOutcome::Conflict { name });
        }
        write_atomic_bytes(&existing.path, &bytes)?;
        let updated = PresetFile {
            name: name.clone(),
            group: if parsed.group.trim().is_empty() {
                existing.group.clone()
            } else {
                group.clone()
            },
            uuid: parsed.uuid.clone(),
            format: parsed.format,
            origin: "library",
            path: existing.path.clone(),
            detail: parsed.detail.clone(),
            sha: sha.clone(),
            internal_name: parsed.name.clone(),
            internal_group: (!parsed.group.trim().is_empty())
                .then(|| parsed.group.clone())
                .or_else(|| existing.internal_group.clone()),
        };
        index[at] = updated.clone();
        return Ok(ImportOutcome::Imported(updated));
    }
    let dest_dir = library.join(sanitize_group_path(&group));
    let base = candidate
        .file_name()
        .map(|n| sanitize_file_name(&n.to_string_lossy()))
        .unwrap_or_else(|| "preset".to_string());
    let (stem, ext) = match base.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_string(), Some(ext.to_string())),
        None => (base.clone(), None),
    };
    let mut dest = dest_dir.join(&base);
    let mut counter = 0;
    while dest.exists() {
        match std::fs::read(&dest) {
            Ok(other) if sha256_hex(&other) == sha => {
                // The same bytes already sit under this name.
                if let Some(file) = index.iter().find(|f| f.path == dest) {
                    return Ok(ImportOutcome::Unchanged(file.clone()));
                }
                return Ok(ImportOutcome::Unchanged(PresetFile {
                    name: name.clone(),
                    group: group.clone(),
                    uuid: parsed.uuid.clone(),
                    format: parsed.format,
                    origin: "library",
                    path: dest,
                    detail: parsed.detail.clone(),
                    sha,
                    internal_name: parsed.name.clone(),
                    internal_group: (!parsed.group.trim().is_empty()).then(|| parsed.group.clone()),
                }));
            }
            _ => {}
        }
        counter += 1;
        if counter > 1000 {
            return Err("A different preset file with this name is already in Conrod".to_string());
        }
        dest = dest_dir.join(match &ext {
            Some(ext) => format!("{stem}_{counter}.{ext}"),
            None => format!("{stem}_{counter}"),
        });
    }
    write_atomic_bytes(&dest, &bytes)?;
    let file = PresetFile {
        name,
        group,
        uuid: parsed.uuid,
        format: parsed.format,
        origin: "library",
        path: dest,
        detail: parsed.detail.clone(),
        sha,
        internal_name: parsed.name.clone(),
        internal_group: (!parsed.group.trim().is_empty()).then(|| parsed.group.clone()),
    };
    index.push(file.clone());
    Ok(ImportOutcome::Imported(file))
}

/// `presets_import`: files and folders (searched recursively; a folder's
/// name is the group when a file names none) into the library. Same
/// name, different content is a conflict unless `replace`. One bad file
/// does not stop the others.
pub(crate) fn import_command(d: &Desktop, a: &PresetsImportArgs) -> Result<Value> {
    let root = library_root(d);
    Ok(import_into(&root, &a.paths, a.replace))
}

fn import_into(root: &Path, paths: &[String], replace: bool) -> Value {
    let (mut index, _) = scan_library(root);
    let mut imported: Vec<Value> = Vec::new();
    let mut unchanged: Vec<Value> = Vec::new();
    let mut conflicts: Vec<Value> = Vec::new();
    let mut refused: Vec<Value> = Vec::new();
    for raw in paths {
        let given = PathBuf::from(raw);
        if given.is_dir() {
            let hint = given
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut candidates = Vec::new();
            walk_files(&given, &ALL_FORMATS, &mut candidates);
            candidates.sort();
            for candidate in candidates {
                match import_one(&candidate, &hint, root, &mut index, replace) {
                    Ok(ImportOutcome::Imported(file)) => imported.push(json!({
                        "id": file.id_key(), "name": file.name,
                        "path": file.path.to_string_lossy(),
                    })),
                    Ok(ImportOutcome::Unchanged(file)) => unchanged.push(json!({
                        "id": file.id_key(), "name": file.name,
                        "path": file.path.to_string_lossy(),
                    })),
                    Ok(ImportOutcome::Conflict { name }) => conflicts.push(json!({
                        "name": name, "path": candidate.to_string_lossy(),
                    })),
                    Err(reason) => refused.push(json!({
                        "path": candidate.to_string_lossy(), "reason": reason,
                    })),
                }
            }
        } else {
            let why_missing = !given.exists();
            match import_one(&given, "", root, &mut index, replace) {
                Ok(ImportOutcome::Imported(file)) => imported.push(json!({
                    "id": file.id_key(), "name": file.name,
                    "path": file.path.to_string_lossy(),
                })),
                Ok(ImportOutcome::Unchanged(file)) => unchanged.push(json!({
                    "id": file.id_key(), "name": file.name,
                    "path": file.path.to_string_lossy(),
                })),
                Ok(ImportOutcome::Conflict { name }) => conflicts.push(json!({
                    "name": name, "path": given.to_string_lossy(),
                })),
                Err(reason) => refused.push(json!({
                    "path": given.to_string_lossy(),
                    "reason": if why_missing {
                        "This file or folder does not exist".to_string()
                    } else {
                        reason
                    },
                })),
            }
        }
    }
    json!({
        "imported": imported,
        "unchanged": unchanged,
        "conflicts": conflicts,
        "refused": refused,
    })
}

/// `presets_keep`: copy a preset belonging to Lightroom, Greycard, or
/// darktable into Conrod's own preset library so it works even if that
/// program is later removed or moved. darktable styles stored in `data.db`
/// are exported as valid `.dtstyle` XML files.
pub(crate) fn keep_command(d: &Desktop, a: &PresetsKeepArgs) -> Result<Value> {
    let ctx = ProgramContext::new(d);
    keep_with(d, &ctx, &a.id, a.replace)
}

fn keep_with(d: &Desktop, ctx: &ProgramContext, id: &str, replace: bool) -> Result<Value> {
    let (rows, _, _) = build_catalogue(ctx);
    let Some(entry) = rows.iter().find(|r| r.id == id).cloned() else {
        return Err(
            "This preset is no longer there. Close this window and open it again".to_string(),
        );
    };
    if entry.origin == "library" || entry.removable {
        return Ok(json!({
            "id": entry.id,
            "name": entry.name,
            "kept": false,
            "alreadyKept": true,
            "path": entry.path,
        }));
    }
    let root = library_root(d);
    let source = PathBuf::from(&entry.path);
    if entry.format == "dtstyle"
        && !source
            .extension()
            .is_some_and(|ext| ext.eq_ignore_ascii_case("dtstyle"))
    {
        let style = darktable::resolve_style(&entry)?;
        let xml = conrod_io::darktable::format_style(&style);
        let bytes = xml.as_bytes();
        let sha = sha256_hex(bytes);
        let dest_dir = root.join(sanitize_group_path(&entry.group));
        let dest = dest_dir.join(format!("{}.dtstyle", sanitize_file_name(&entry.name)));
        if dest.exists() {
            let same = std::fs::read(&dest)
                .map(|other| sha256_hex(&other) == sha)
                .unwrap_or(false);
            if same {
                return Ok(json!({
                    "id": entry.id,
                    "name": entry.name,
                    "kept": false,
                    "alreadyKept": true,
                    "path": dest.to_string_lossy(),
                }));
            }
            if !replace {
                return Ok(json!({
                    "id": entry.id,
                    "name": entry.name,
                    "kept": false,
                    "clash": true,
                    "existingPath": dest.to_string_lossy(),
                }));
            }
        }
        write_atomic_bytes(&dest, bytes)?;
        return Ok(json!({
            "id": format!("dtstyle:{sha}"),
            "name": entry.name,
            "kept": true,
            "alreadyKept": false,
            "path": dest.to_string_lossy(),
        }));
    }
    let (mut index, _) = scan_library(&root);
    match import_one(&source, &entry.group, &root, &mut index, replace)? {
        ImportOutcome::Imported(file) => Ok(json!({
            "id": file.id_key(),
            "name": file.name,
            "kept": true,
            "alreadyKept": false,
            "path": file.path.to_string_lossy(),
        })),
        ImportOutcome::Unchanged(file) => Ok(json!({
            "id": file.id_key(),
            "name": file.name,
            "kept": false,
            "alreadyKept": true,
            "path": file.path.to_string_lossy(),
        })),
        ImportOutcome::Conflict { name } => Ok(json!({
            "id": entry.id,
            "name": name,
            "kept": false,
            "clash": true,
        })),
    }
}

/// `presets_add_to`: install a preset into Lightroom Classic or Greycard
/// (never overwriting a same-name preset when `replace` is false), or save a
/// `.dtstyle` copy to import into darktable.
pub(crate) fn add_to_command(d: &Desktop, a: &PresetsAddToArgs) -> Result<Value> {
    let ctx = ProgramContext::new(d);
    add_to_with(d, &ctx, a)
}

fn add_to_with(d: &Desktop, ctx: &ProgramContext, a: &PresetsAddToArgs) -> Result<Value> {
    let (rows, _, _) = build_catalogue(ctx);
    let Some(entry) = rows.iter().find(|r| r.id == a.id).cloned() else {
        return Err(
            "This preset is no longer there. Close this window and open it again".to_string(),
        );
    };
    let target = a.target.trim().to_ascii_lowercase();
    match target.as_str() {
        "lightroom" => lightroom::install_into_lightroom(ctx, &entry, a.replace),
        "greycard" => greycard::install_into_greycard(
            ctx,
            &entry,
            ctx.greycard_store_dir.as_deref(),
            a.replace,
        ),
        "darktable" => {
            let fallback = d.root.join("exports").join("darktable-styles");
            darktable::save_style_copy(&entry, a.path.as_deref().map(Path::new), &fallback)
        }
        other => Err(format!(
            "Unknown preset target {other:?} (expected lightroom, greycard or darktable)."
        )),
    }
}

/// `presets_remove`: Conrod's library only. A preset that lives in a
/// program's own folder is refused, and nothing else is touched.
pub(crate) fn remove_command(d: &Desktop, id: &str) -> Result<Value> {
    let ctx = ProgramContext::new(d);
    remove_with(d, &ctx, id)
}

fn remove_with(d: &Desktop, ctx: &ProgramContext, id: &str) -> Result<Value> {
    let root = library_root(d);
    let (library, _) = scan_library(&root);
    if let Some(file) = library.iter().find(|f| f.id_key() == id) {
        let path = file.path.clone();
        std::fs::remove_file(&path)
            .map_err(|e| format!("cannot remove {} ({e})", path.display()))?;
        // Tidy empty group folders the preset left behind, never the
        // library root itself.
        let mut dir = path.parent().map(Path::to_path_buf);
        while let Some(current) = dir {
            if current == root {
                break;
            }
            if std::fs::remove_dir(&current).is_err() {
                break;
            }
            dir = current.parent().map(Path::to_path_buf);
        }
        return Ok(json!({
            "id": id,
            "removed": true,
            "path": path.to_string_lossy(),
        }));
    }
    let (rows, _, _) = build_catalogue(ctx);
    if let Some(row) = rows.iter().find(|r| r.id == id) {
        let program = programs()
            .into_iter()
            .find(|p| p.id() == row.origin)
            .map(|p| p.name().to_string())
            .unwrap_or_else(|| row.origin.to_string());
        return Err(format!(
            "This preset is in {}'s own folder and cannot be removed here",
            program
        ));
    }
    Err("This preset is no longer there. Close this window and open it again".to_string())
}

// --- applying ----------------------------------------------------------------

/// What one apply was asked to do.
pub(crate) struct ApplyPresetRequest {
    pub preset_id: String,
    pub program: String,
    pub scope: PresetScope,
    pub include_edited: bool,
    pub remember: bool,
}

/// The exact outcome of one apply. `failed` is the count; `failures` names
/// every file behind it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct ApplyReport {
    pub preset: String,
    pub program: String,
    pub program_name: String,
    pub preset_path: String,
    pub scope: String,
    pub total: usize,
    pub applied: usize,
    pub unchanged: usize,
    pub skipped: usize,
    pub waiting: usize,
    pub ready_for: bool,
    pub failed: usize,
    pub failures: Vec<FailedFile>,
    #[serde(skip_serializing)]
    pub notes: Vec<String>,
}

/// A preset name in curly quotes, as a photographer reads it. Rust's
/// `{:?}` would escape some names (`\"` and `\u{..}`), so results
/// never use it for a name.
pub(crate) fn quoted_name(name: &str) -> String {
    format!("\u{201c}{name}\u{201d}")
}

fn photo_word(count: usize) -> &'static str {
    if count == 1 {
        "photo"
    } else {
        "photos"
    }
}

fn skipped_sentence(count: usize) -> String {
    if count == 1 {
        "1 was left alone because it already has an edit".to_string()
    } else {
        format!("{count} were left alone because they already have an edit")
    }
}

impl ApplyReport {
    /// One line with every count, for the task's detail and error.
    /// The preset is named in curly quotes (a Rust `{:?}` would escape
    /// some names), and every count that is 0 is left out, except that
    /// an all-zero result still shows its primary count. `unchanged`
    /// from Greycard means the CLI reported this preset already on the
    /// file, so it reads "already had it"; Lightroom counts are
    /// readiness, never an apply.
    pub fn summary(&self) -> String {
        let name = quoted_name(&self.preset);
        let mut parts: Vec<String> = Vec::new();
        if self.ready_for {
            parts.push(format!(
                "{name} is ready for {} {} in Lightroom Classic",
                self.waiting,
                photo_word(self.waiting)
            ));
        } else if self.applied > 0 {
            parts.push(format!(
                "{name} was applied to {} {}",
                self.applied,
                photo_word(self.applied)
            ));
        }
        if self.unchanged > 0 {
            parts.push(format!("{} already had it", self.unchanged));
        }
        if self.skipped > 0 {
            parts.push(skipped_sentence(self.skipped));
        }
        if self.failed > 0 {
            parts.push(format!("{} failed", self.failed));
        }
        if parts.is_empty() {
            parts.push(if self.ready_for {
                format!("{name} is ready for 0 photos in Lightroom Classic")
            } else {
                format!("{name} was applied to 0 photos")
            });
        }
        format!("{}.", parts.join(". "))
    }

    /// The summary with the notes a program must carry (a restart, an
    /// import), for the task's ending words.
    pub fn detail_line(&self) -> String {
        if self.notes.is_empty() {
            self.summary()
        } else {
            format!("{} {}", self.summary(), self.notes.join(" "))
        }
    }

    /// The task's ending: any failure fails it, with the counts and the
    /// first failure named. Partial work already done stays done and is
    /// reported as such, never as success.
    pub fn outcome(&self) -> Result<()> {
        if self.failures.is_empty() {
            return Ok(());
        }
        // Name at most three failed photos and their reasons here; the
        // full list is already in the activity log (one note each).
        let named: Vec<String> = self
            .failures
            .iter()
            .take(3)
            .map(|f| format!("{}: {}", f.path, f.error))
            .collect();
        let mut message = format!("{} {}", self.summary(), named.join("; "));
        if self.failures.len() > 3 {
            message.push_str(&format!("; and {} more", self.failures.len() - 3));
        }
        Err(message)
    }
}

/// `preset_apply`: refuse while this album scans (the metadata write's
/// precedent), then lay the preset over in the background.
pub(crate) fn apply_command(d: &Arc<Desktop>, a: &PresetApplyArgs) -> Result<Value> {
    crate::library::require_job(d, a.job_id)?;
    if d.status()["activeJob"].as_i64() == Some(a.job_id) {
        return Err(
            "This album is still being scanned. Wait until it is done, or stop the scan, then try again"
                .to_string(),
        );
    }
    let job = a.job_id;
    let req = ApplyPresetRequest {
        preset_id: a.preset_id.clone(),
        program: a.program.clone(),
        scope: preset_scope(a.scope.as_deref(), &a.image_ids, a.image_id)?,
        include_edited: a.include_edited,
        remember: a.remember,
    };
    crate::operations::launch(d, job, "Applying preset", move |d, stop, task| {
        let ctx = ProgramContext::new(d);
        let report = apply_with(d, job, &req, &ctx, stop, task)?;
        report.outcome()
    })
}

/// Lay a preset over one album's scope with one program. Synchronous
/// core of the background command (tests drive it with stubs and temp
/// folders): hard errors are `Err` before any file is touched where
/// they can be, and everything else is reported exactly in the
/// [`ApplyReport`], failures included.
pub(crate) fn apply_with(
    d: &Desktop,
    job: i64,
    req: &ApplyPresetRequest,
    ctx: &ProgramContext,
    stop: &AtomicBool,
    task: &Task,
) -> Result<ApplyReport> {
    crate::library::require_job(d, job)?;
    let (rows, _, _) = build_catalogue(ctx);
    let Some(entry) = rows.iter().find(|r| r.id == req.preset_id).cloned() else {
        return Err(
            "This preset is no longer there. Close this window and open it again".to_string(),
        );
    };
    let all = programs();
    let Some(program) = all.iter().find(|p| p.id() == req.program) else {
        return Err(format!("Unknown photo program {:?}", req.program));
    };
    if !program.accepts_format(entry.format) {
        return Err(format!("{} cannot use this preset", program.name()));
    }
    let (ready, note) = program.readiness(ctx);
    if !ready {
        return Err(note);
    }
    let scoped = resolve_scope_files(d, job, &req.scope)?;
    let mut failures: Vec<FailedFile> = scoped
        .missing_ids
        .iter()
        .map(|id| FailedFile {
            path: format!("image {id}"),
            error: "not in this album".to_string(),
        })
        .collect();
    if scoped.files.is_empty() {
        return Err(match &req.scope {
            PresetScope::Keepers => "This album has no suggested keepers yet".to_string(),
            PresetScope::Picked => "No photos are picked in this album yet".to_string(),
            PresetScope::Selected(_) => "No photos are selected".to_string(),
        });
    }
    let total = scoped.files.len() + scoped.missing_ids.len();
    if req.remember {
        remember_preset(d, job, &entry.id, &entry.name, program.id())?;
    }

    // A ghost file would still gain a sidecar from Greycard, so a file
    // that is not there is a per-file failure here and never reaches a
    // program.
    let mut existing: Vec<PathBuf> = Vec::new();
    for file in &scoped.files {
        if file.is_file() {
            existing.push(file.clone());
        } else {
            failures.push(FailedFile {
                path: file.display().to_string(),
                error: "the photo is not there any more".to_string(),
            });
        }
    }

    task.progress(0, total as u64);
    task.detail(format!(
        "Applying preset {} in album {job}",
        quoted_name(&entry.name)
    ));

    let outcome = program.apply(ctx, job, &entry, &existing, req.include_edited, stop, task)?;
    failures.extend(outcome.failed);
    let failed = failures.len();
    let report = ApplyReport {
        preset: entry.name.clone(),
        program: program.id().to_string(),
        program_name: program.name().to_string(),
        preset_path: entry.path.clone(),
        scope: req.scope.word().to_string(),
        total,
        applied: outcome.applied,
        unchanged: outcome.unchanged,
        skipped: outcome.skipped,
        waiting: outcome.waiting,
        ready_for: outcome.ready_for,
        failed,
        failures,
        notes: outcome.notes,
    };
    task.detail(report.detail_line());
    for note in &report.notes {
        d.hub.note(note.clone());
    }
    for failure in &report.failures {
        d.hub.note(format!(
            "Preset {} failed for {}: {}",
            report.preset, failure.path, failure.error
        ));
    }
    Ok(report)
}

#[cfg(test)]
pub(crate) fn stub_greycard_cli(tag: &str) -> (PathBuf, PathBuf) {
    stub_greycard_cli_inner(tag)
}

#[cfg(test)]
fn stub_greycard_cli_inner(tag: &str) -> (PathBuf, PathBuf) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};
        static N: AtomicUsize = AtomicUsize::new(0);
        let dir = std::env::temp_dir().join(format!(
            "conrod-greycard-stub-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        for sub in [
            "store",
            "edited",
            "meta",
            "unknown",
            "corrupt",
            "corruptapply",
            "applied",
        ] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
        }
        std::fs::write(
            dir.join("store/warm-negative.gcp"),
            r#"{"version":3,"name":"Warm Negative","sections":["light","color"]}"#,
        )
        .unwrap();
        std::fs::write(
            dir.join("store/muted-slide-long-name-preset.gcp"),
            r#"{"version":3,"name":"Muted Slide Long Name Preset","sections":["light"]}"#,
        )
        .unwrap();
        let bin = dir.join("greycard");
        std::fs::write(&bin, STUB_CLI).unwrap();
        let mut perms = std::fs::metadata(&bin).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin, perms).unwrap();
        (bin, dir)
    }
    #[cfg(not(unix))]
    {
        let _ = tag;
        (PathBuf::new(), PathBuf::new())
    }
}

/// A stub greycard CLI: the real binary is never run in tests. It speaks
/// the recorded CLI shapes (verified on 0.13.1 and 0.15.0) and keeps its
/// state in marker files beside itself: `store/*.gcp` presets,
/// `edited/` and `meta/` (2-state and 1-state sidecars), `unknown/` (a
/// sidecar with no readable count), `corrupt/` (the CLI stops with an
/// error), `applied/<file>` (the preset already laid over it), and a
/// `cli.log` of every apply attempt with the raw `--apply` argument.
/// Paths carry no spaces in these fixtures, which the stub's word
/// splitting relies on. `--dir <dir>` selects the store for listing and
/// import; `--import <file>` converts an `.xmp`/`.lrtemplate`/`.gcp`
/// into a `.gcp` there, named from the file like the real CLI.
#[cfg(all(test, unix))]
const STUB_CLI: &str = r##"#!/bin/sh
D=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
name_of() { sed -n 's/.*"name"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$1" | head -n 1; }
slug_of() { printf '%s' "$1" | tr 'A-Z' 'a-z' | sed 's/[^a-z0-9][^a-z0-9]*/-/g; s/^-//; s/-$//'; }
dir=""
import=""
replace=""
preset=""
files=""
take=""
for a in "$@"; do
  if [ -n "$take" ]; then
    case "$take" in
      dir) dir="$a" ;;
      import) import="$a" ;;
      apply) preset="$a" ;;
    esac
    take=""
    continue
  fi
  case "$a" in
    --version) echo "greycard 0.13.1-stub"; exit 0 ;;
    presets) ;;
    --dir) take=dir ;;
    --import) take=import ;;
    --replace) replace=1 ;;
    --apply) take=apply ;;
    *) files="$files $a" ;;
  esac
done
store="${dir:-$D/store}"
if [ -n "$import" ]; then
  case "$import" in
    *.xmp) pname=$(sed -n 's/.*<rdf:li[^>]*>\([^<]*\)<\/rdf:li>.*/\1/p' "$import" | head -n 1) ;;
    *.lrtemplate) pname=$(sed -n 's/.*title[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' "$import" | head -n 1) ;;
    *.gcp) pname=$(name_of "$import") ;;
    *) echo "not imported  $import: not a preset" >&2; exit 1 ;;
  esac
  if [ -z "$pname" ]; then echo "not imported  $import: not a preset" >&2; exit 1; fi
  mkdir -p "$store"
  out="$store/$(slug_of "$pname").gcp"
  if [ -f "$out" ] && [ -z "$replace" ]; then
    printf 'not imported  %s: there is a preset called "%s" already; --replace writes over it\n' "$import" "$pname" >&2
    printf 'Error: 1 of 1 preset files not imported\n' >&2
    exit 1
  fi
  printf '{"version":3,"name":"%s","sections":["light","detail"]}' "$pname" > "$out"
  printf 'imported      %s (Light, Detail) into %s\n' "$pname" "$out"
  exit 0
fi
if [ -z "$preset" ] && [ -z "$files" ]; then
  printf 'store         %s\n' "$store"
  for f in $(find "$store" -name '*.gcp' 2>/dev/null | sort); do
    printf '%-13s %s (%s)\n' "$(name_of "$f")" "Light, Color, Curves" "$f"
  done
  exit 0
fi
if [ -n "$preset" ]; then
  pname=""
  if [ -f "$preset" ]; then
    pname=$(name_of "$preset")
  else
    for f in $(find "$D/store" $store -name '*.gcp' 2>/dev/null); do
      if [ "$(name_of "$f")" = "$preset" ]; then pname="$preset"; fi
    done
  fi
  if [ -z "$pname" ]; then
    echo "Error: no preset called $preset in $store" >&2
    exit 1
  fi
  for f in $files; do
    base=$(basename "$f")
    echo "applyarg $preset $f" >> "$D/cli.log"
    if [ -f "$D/corrupt/$base" ] || [ -f "$D/corruptapply/$base" ]; then
      echo "Error: corrupt sidecar at $f" >&2
      exit 1
    fi
    mkdir -p "$D/applied"
    if [ -f "$D/applied/$base" ] && [ "$(cat "$D/applied/$base")" = "$pname" ]; then
      printf 'unchanged     %s has %s already\n' "$f" "$pname"
    else
      printf '%s' "$pname" > "$D/applied/$base"
      printf 'applied       %s to %s\n' "$pname" "$f"
    fi
  done
  exit 0
fi
for f in $files; do
  base=$(basename "$f")
  if [ -f "$D/corrupt/$base" ]; then
    echo "Error: corrupt sidecar at $f" >&2
    exit 1
  fi
  if [ -f "$D/edited/$base" ]; then
    printf 'sidecar       %s\n' "$f"
    printf 'original      2 states, at "A hand edit"\n'
  elif [ -f "$D/unknown/$base" ]; then
    printf 'sidecar       %s\n' "$f"
  elif [ -f "$D/meta/$base" ]; then
    printf 'sidecar       %s\n' "$f"
    printf 'original      1 state, at "Ratings"\n'
  elif [ -f "$D/applied/$base" ]; then
    printf 'sidecar       %s\n' "$f"
    printf 'original      2 states, at "Preset: %s"\n' "$(cat "$D/applied/$base")"
  else
    printf 'no sidecar    %s\n' "$f"
  fi
done
exit 0
"##;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use serde_json::json;
    use std::fs;

    const XMP_PRESET: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
crs:PresetType=\"Normal\" crs:Cluster=\"\" crs:UUID=\"ABC-123\" crs:HasSettings=\"True\" \
crs:Exposure2012=\"+0.35\">\
<crs:Name><rdf:Alt><rdf:li xml:lang=\"x-default\">Track Warm</rdf:li></rdf:Alt></crs:Name>\
<crs:Group><rdf:Alt><rdf:li xml:lang=\"x-default\">Racing</rdf:li></rdf:Alt></crs:Group>\
</rdf:Description></rdf:RDF></x:xmpmeta>";

    const XMP_NO_GROUP: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
crs:PresetType=\"Normal\" crs:UUID=\"DEF-456\" crs:HasSettings=\"True\">\
<crs:Name><rdf:Alt><rdf:li xml:lang=\"x-default\">Track Warm</rdf:li></rdf:Alt></crs:Name>\
</rdf:Description></rdf:RDF></x:xmpmeta>";

    const XMP_SIDECAR: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
xmlns:xmpMM=\"http://ns.adobe.com/xap/1.0/mm/\" xmlns:exif=\"http://ns.adobe.com/exif/1.0/\" \
xmpMM:DocumentID=\"xmp.did:123\" crs:Version=\"15.0\" crs:Exposure2012=\"+1.0\">\
</rdf:Description></rdf:RDF></x:xmpmeta>";

    const XMP_LOOK: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
crs:PresetType=\"Look\" crs:UUID=\"LOOK-1\">\
<crs:Name><rdf:Alt><rdf:li xml:lang=\"x-default\">Some Look</rdf:li></rdf:Alt></crs:Name>\
</rdf:Description></rdf:RDF></x:xmpmeta>";

    const LRTEMPLATE: &str = "s = {\n\tid = \"AAAA-BBBB\",\n\tinternalName = \"Old Punch\",\n\
\ttitle = \"Old Punch\",\n\ttype = \"Develop\",\n\
\tvalue = { settings = { Exposure2012 = 0.2, }, uuid = \"CCCC-DDDD\", },\n\tversion = 0,\n}\n";

    fn tempdir(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("conrod-presets-test-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_ctx<'a>(
        desktop: &'a Desktop,
        greycard_binary: PathBuf,
        lightroom_roots: Vec<PathBuf>,
        lightroom_settings_dir: PathBuf,
        lightroom_ready: bool,
    ) -> ProgramContext<'a> {
        ProgramContext {
            desktop,
            greycard_binary: Some(greycard_binary),
            lightroom_roots: Some(lightroom_roots),
            lightroom_settings_dir: Some(lightroom_settings_dir),
            lightroom_ready: Some(lightroom_ready),
            darktable_config: None,
            greycard_store_dir: None,
        }
    }

    /// As Lightroom saves a preset that was made from a look and put in no
    /// group: the empty group is its own, the look's name and group are not.
    #[test]
    fn a_preset_without_a_group_does_not_borrow_the_one_of_its_look() {
        let look = "<crs:Look><rdf:Description crs:Name=\"Film\" crs:UUID=\"LOOK-1\">\
<crs:Group><rdf:Alt><rdf:li xml:lang=\"x-default\">Film Looks</rdf:li></rdf:Alt></crs:Group>\
</rdf:Description></crs:Look>";
        let empty = "<crs:Group><rdf:Alt><rdf:li xml:lang=\"x-default\"/></rdf:Alt></crs:Group>";
        for group in [empty, ""] {
            let text = XMP_NO_GROUP.replace(
                "</rdf:Description></rdf:RDF>",
                &format!("{group}{look}</rdf:Description></rdf:RDF>"),
            );
            let parsed = parse_xmp(&text).unwrap();
            assert_eq!(parsed.name.as_deref(), Some("Track Warm"));
            assert_eq!(parsed.group, "", "with {group:?}");
            assert_eq!(parsed.uuid.as_deref(), Some("DEF-456"));
        }
    }

    #[test]
    fn an_xmp_preset_parses_its_name_group_and_uuid() {
        let parsed = parse_xmp(XMP_PRESET).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("Track Warm"));
        assert_eq!(parsed.group, "Racing");
        assert_eq!(parsed.uuid.as_deref(), Some("ABC-123"));
        assert_eq!(parsed.format, "xmp");
    }

    #[test]
    fn a_preset_with_a_nested_look_is_a_preset_with_its_own_uuid() {
        // Real Lightroom presets carry a <crs:Look> for the look they
        // reference; that look's UUID and name are not the preset's.
        let text = XMP_PRESET.replace(
            "</rdf:Description>",
            "<crs:Look><rdf:Description crs:Name=\"Classic Chrome\" \
             crs:UUID=\"LOOK-9\"></rdf:Description></crs:Look></rdf:Description>",
        );
        let parsed = parse_xmp(&text).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("Track Warm"));
        assert_eq!(parsed.uuid.as_deref(), Some("ABC-123"));
    }

    #[test]
    fn a_sidecar_and_a_look_xmp_are_refused_as_presets() {
        let sidecar = parse_xmp(XMP_SIDECAR).unwrap_err();
        assert!(
            sidecar.reason().contains("holds the edits of one photo"),
            "{sidecar}"
        );
        let look = parse_xmp(XMP_LOOK).unwrap_err();
        assert!(look.reason().contains("Lightroom profile"), "{look}");
    }

    #[test]
    fn bom_and_utf16_xmp_parse() {
        // UTF-8 BOM.
        let mut bom = vec![0xef, 0xbb, 0xbf];
        bom.extend_from_slice(XMP_PRESET.as_bytes());
        let text = decode_text(&bom).unwrap();
        assert_eq!(
            parse_xmp(&text).unwrap().name.as_deref(),
            Some("Track Warm")
        );
        // UTF-16LE with BOM, and without one.
        let units: Vec<u16> = XMP_PRESET.encode_utf16().collect();
        let mut le = vec![0xff, 0xfe];
        for unit in &units {
            le.extend_from_slice(&unit.to_le_bytes());
        }
        let text = decode_text(&le).unwrap();
        assert_eq!(parse_xmp(&text).unwrap().uuid.as_deref(), Some("ABC-123"));
        let mut bare = Vec::new();
        for unit in &units {
            bare.extend_from_slice(&unit.to_le_bytes());
        }
        let text = decode_text(&bare).unwrap();
        assert_eq!(
            parse_xmp(&text).unwrap().name.as_deref(),
            Some("Track Warm")
        );
    }

    #[test]
    fn a_non_ascii_preset_name_parses() {
        let text = XMP_PRESET.replace("Track Warm", "Cafe Racer — Été");
        assert_eq!(
            parse_xmp(&text).unwrap().name.as_deref(),
            Some("Cafe Racer — Été")
        );
        // An entity-written accent decodes too.
        let text = XMP_PRESET.replace("Track Warm", "Caf&#233; Racer");
        assert_eq!(
            parse_xmp(&text).unwrap().name.as_deref(),
            Some("Café Racer")
        );
    }

    #[test]
    fn an_lrtemplate_parses_as_data_and_non_develop_is_refused() {
        let parsed = parse_lrtemplate(LRTEMPLATE).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("Old Punch"));
        assert_eq!(parsed.uuid.as_deref(), Some("CCCC-DDDD"));
        assert_eq!(parsed.format, "lrtemplate");
        let print = LRTEMPLATE.replace("\"Develop\"", "\"Print\"");
        assert!(parse_lrtemplate(&print)
            .unwrap_err()
            .reason()
            .contains("not a preset for editing photos"));
        assert!(parse_lrtemplate("hello = 1").is_err());
    }

    #[test]
    fn a_gcp_parses_its_name_and_sections() {
        let parsed = parse_gcp(
            r#"{"version":10,"name":"Track Warm","sections":["light","detail"],"edit":{}}"#,
        )
        .unwrap();
        assert_eq!(parsed.name.as_deref(), Some("Track Warm"));
        assert_eq!(parsed.detail, "Light, Detail");
        assert_eq!(parsed.format, "gcp");
        assert!(parse_gcp(r#"{"edit":{}}"#).is_err());
        assert!(parse_gcp("not json").is_err());
    }

    #[test]
    fn file_names_are_sanitized_for_any_system() {
        assert_eq!(sanitize_file_name("CON.xmp"), "_CON.xmp");
        assert_eq!(sanitize_file_name("nul"), "_nul");
        assert_eq!(sanitize_file_name("a/b:c*d?.xmp"), "a_b_c_d_.xmp");
        assert_eq!(sanitize_file_name("name. "), "name");
        assert_eq!(sanitize_file_name(""), "preset");
        assert_eq!(
            sanitize_group_path("Racing/../Evil"),
            Path::new("Racing").join("Evil")
        );
    }

    #[test]
    fn an_oversized_or_unknown_file_is_refused() {
        let dir = tempdir("large");
        let big = dir.join("big.xmp");
        let file = fs::File::create(&big).unwrap();
        file.set_len(MAX_PRESET_BYTES + 1).unwrap();
        drop(file);
        assert!(read_preset(&big)
            .unwrap_err()
            .reason()
            .contains("too large"));
        let txt = dir.join("notes.txt");
        fs::write(&txt, XMP_PRESET).unwrap();
        assert!(read_preset(&txt).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn real_lightroom_presets_parse_when_the_folder_is_named() {
        // Local check only (the folder holds the photographer's real
        // presets and is never committed): CONROD_LR_PRESET_DIR=<folder>
        // cargo test ... asserts every .xmp there parses with a name and
        // a UUID. Unset, there is nothing to check here.
        let Some(folder) = std::env::var_os("CONROD_LR_PRESET_DIR") else {
            return;
        };
        let mut paths: Vec<PathBuf> = fs::read_dir(&folder)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("xmp")))
            .collect();
        paths.sort();
        assert!(!paths.is_empty(), "the named folder holds no .xmp presets");
        for path in &paths {
            let (parsed, _) =
                read_preset(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(
                parsed.name.as_deref().is_some_and(|n| !n.trim().is_empty()),
                "{} has no name",
                path.display()
            );
            assert!(
                parsed.uuid.as_deref().is_some_and(|u| !u.trim().is_empty()),
                "{} has no uuid",
                path.display()
            );
        }
    }

    #[test]
    fn importing_a_folder_groups_conflicts_and_refuses_bad_files() {
        let lib = Lib::new("preset-import");
        let root = lib.root.join("presets");
        let incoming = tempdir("import-in");
        let racing = incoming.join("Racing");
        fs::create_dir_all(&racing).unwrap();
        fs::write(racing.join("track.xmp"), XMP_NO_GROUP).unwrap();
        fs::write(racing.join("sidecar.xmp"), XMP_SIDECAR).unwrap();
        fs::write(racing.join("notes.txt"), "hello").unwrap();

        let out = import_into(&root, &[racing.to_string_lossy().into_owned()], false);
        assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
        assert_eq!(out["refused"].as_array().unwrap().len(), 1, "{out}");
        assert!(out["refused"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("holds the edits"));
        let stored = PathBuf::from(out["imported"][0]["path"].as_str().unwrap());
        assert!(
            stored.starts_with(root.join("Racing")),
            "{}",
            stored.display()
        );
        assert_eq!(
            fs::read_to_string(&stored).unwrap(),
            XMP_NO_GROUP,
            "byte for byte"
        );

        // Again: unchanged, not a second copy.
        let out = import_into(&root, &[racing.to_string_lossy().into_owned()], false);
        assert_eq!(out["unchanged"].as_array().unwrap().len(), 1, "{out}");
        assert!(out["imported"].as_array().unwrap().is_empty());

        // Same name, different content: a conflict, then replace.
        let changed = XMP_NO_GROUP.replace("DEF-456", "DEF-457");
        fs::write(racing.join("track.xmp"), &changed).unwrap();
        let out = import_into(&root, &[racing.to_string_lossy().into_owned()], false);
        assert_eq!(out["conflicts"].as_array().unwrap().len(), 1, "{out}");
        assert_eq!(
            fs::read_to_string(&stored).unwrap(),
            XMP_NO_GROUP,
            "not overwritten"
        );
        let out = import_into(&root, &[racing.to_string_lossy().into_owned()], true);
        assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
        assert_eq!(fs::read_to_string(&stored).unwrap(), changed);

        // A missing path and an unknown format are refusals, not stops.
        let out = import_into(
            &root,
            &[
                incoming.join("gone.xmp").to_string_lossy().into_owned(),
                racing.join("notes.txt").to_string_lossy().into_owned(),
            ],
            false,
        );
        assert_eq!(out["refused"].as_array().unwrap().len(), 2, "{out}");
        assert!(out["refused"][0]["reason"]
            .as_str()
            .unwrap()
            .contains("does not exist"));
        let _ = fs::remove_dir_all(&incoming);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlink_loop_in_an_import_folder_terminates() {
        let lib = Lib::new("preset-symlink");
        let incoming = tempdir("symlink-in");
        fs::write(incoming.join("track.xmp"), XMP_PRESET).unwrap();
        std::os::unix::fs::symlink(&incoming, incoming.join("loop")).unwrap();
        let out = import_into(
            &lib.root.join("presets"),
            &[incoming.to_string_lossy().into_owned()],
            false,
        );
        assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
        let _ = fs::remove_dir_all(&incoming);
    }

    #[cfg(unix)]
    #[test]
    fn the_catalogue_merges_the_library_and_program_rows() {
        let lib = Lib::new("preset-catalogue");
        let (bin, stub_dir) = stub_greycard_cli("catalogue");
        let lr_root = tempdir("catalogue-lr");
        fs::write(lr_root.join("track.xmp"), XMP_PRESET).unwrap();
        let out = import_into(
            &lib.root.join("presets"),
            &[lr_root.join("track.xmp").to_string_lossy().into_owned()],
            false,
        );
        assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
        let mut ctx = test_ctx(
            lib.d(),
            bin,
            vec![lr_root.clone()],
            lr_root.join("Settings"),
            true,
        );
        ctx.darktable_config = Some(lib.root.join("no-darktable-config"));
        let (rows, problems, infos) = build_catalogue(&ctx);
        assert!(problems.is_empty(), "{problems:?}");
        let tracks: Vec<&CatalogPreset> = rows.iter().filter(|r| r.name == "Track Warm").collect();
        assert_eq!(tracks.len(), 1, "library and Lightroom copy are one row");
        let row = tracks[0];
        assert_eq!(row.origin, "library");
        assert!(row.removable);
        assert_eq!(row.group, "Racing");
        assert!(row.programs.iter().any(|p| p == "lightroom"));
        assert!(row.holders.contains(&"lightroom"), "Lightroom holds it too");
        assert_eq!(row.file_name, "Track Warm");
        assert_eq!(row.file_group.as_deref(), Some("Racing"));
        assert!(row.programs.iter().any(|p| p == "greycard"));
        let warm = rows.iter().find(|r| r.name == "Warm Negative").unwrap();
        assert_eq!(warm.origin, "greycard");
        assert_eq!(warm.programs, vec!["greycard".to_string()]);
        let ids: Vec<&str> = infos.iter().map(|(id, _, _, _)| *id).collect();
        assert_eq!(ids, vec!["lightroom", "greycard", "darktable"]);
        let dt = infos
            .iter()
            .find(|(id, _, _, _)| *id == "darktable")
            .unwrap();
        assert!(
            !dt.2 && dt.3.contains("darktable was not found on this computer"),
            "{infos:?}"
        );
        let _ = fs::remove_dir_all(&lr_root);
        let _ = fs::remove_dir_all(&stub_dir);
    }

    #[cfg(unix)]
    #[test]
    fn removing_a_library_preset_works_and_a_program_preset_is_refused() {
        let lib = Lib::new("preset-remove");
        let (bin, stub_dir) = stub_greycard_cli("remove");
        let incoming = tempdir("remove-in");
        fs::write(incoming.join("track.xmp"), XMP_PRESET).unwrap();
        let out = import_into(
            &lib.root.join("presets"),
            &[incoming.join("track.xmp").to_string_lossy().into_owned()],
            false,
        );
        let id = out["imported"][0]["id"].as_str().unwrap().to_string();
        let stored = PathBuf::from(out["imported"][0]["path"].as_str().unwrap());
        let removed = remove_command(lib.d(), &id).unwrap();
        assert_eq!(removed["removed"], json!(true));
        assert!(!stored.exists());
        let ctx = test_ctx(lib.d(), bin, vec![], incoming.clone(), false);
        let (rows, _, _) = build_catalogue(&ctx);
        let warm_id = rows
            .iter()
            .find(|r| r.name == "Warm Negative")
            .unwrap()
            .id
            .clone();
        let err = remove_with(lib.d(), &ctx, &warm_id).unwrap_err();
        assert!(err.contains("own folder"), "{err}");
        let err = remove_with(lib.d(), &ctx, "xmp:nope").unwrap_err();
        assert!(err.contains("no longer there"), "{err}");
        let _ = fs::remove_dir_all(&incoming);
        let _ = fs::remove_dir_all(&stub_dir);
    }

    #[test]
    fn scopes_resolve_keepers_picked_selected_and_single() {
        let lib = Lib::new("preset-scope");
        let path = |id: i64, lib: &Lib| -> String {
            lib.one::<String>("SELECT path FROM images WHERE id=?", [id])
        };
        let a = lib.frame("a.jpg", None);
        lib.sql(
            "UPDATE detections SET burst_pick=1 WHERE id=?",
            [lib.detection(a, "vehicle", 0.9)],
        );
        let b = lib.frame("b.jpg", None);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [b]);
        let c = lib.frame("c.jpg", None);
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [c]);
        let d = lib.frame("d.jpg", Some(7));
        lib.sql(
            "UPDATE detections SET burst_pick=1 WHERE id=?",
            [lib.detection(d, "vehicle", 0.9)],
        );
        let e = lib.frame("e.jpg", Some(7));
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [e]);
        let f = lib.frame("f.jpg", None);

        let files = |scope: &PresetScope| {
            resolve_scope_files(lib.d(), lib.job, scope)
                .unwrap()
                .files
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            files(&PresetScope::Keepers),
            vec![path(a, &lib), path(b, &lib), path(c, &lib), path(e, &lib)],
            "every suggested keeper, hand pick taking over its burst"
        );
        assert_eq!(
            files(&PresetScope::Picked),
            vec![path(c, &lib), path(e, &lib)]
        );
        let selected =
            resolve_scope_files(lib.d(), lib.job, &PresetScope::Selected(vec![f, a, 9999]))
                .unwrap();
        assert_eq!(
            selected.files,
            vec![PathBuf::from(path(a, &lib)), PathBuf::from(path(f, &lib))],
            "album order, not selection order"
        );
        assert_eq!(selected.missing_ids, vec![9999]);

        assert_eq!(
            preset_scope(Some("all"), &[], None).unwrap(),
            PresetScope::Keepers
        );
        assert_eq!(
            preset_scope(Some("suggested_keepers"), &[], None).unwrap(),
            PresetScope::Keepers
        );
        assert_eq!(
            preset_scope(Some("single"), &[], Some(f)).unwrap(),
            PresetScope::Selected(vec![f])
        );
        assert_eq!(
            preset_scope(None, &[a, b], None).unwrap(),
            PresetScope::Selected(vec![a, b]),
            "ids without a scope are the selection"
        );
        assert_eq!(preset_scope(None, &[], None).unwrap(), PresetScope::Keepers);
        assert!(preset_scope(Some("everything"), &[], None).is_err());
        assert!(preset_scope(Some("selected"), &[], None).is_err());
    }

    #[cfg(unix)]
    fn stub_album(tag: &str, files: &[&str]) -> (Lib, PathBuf, PathBuf) {
        let (bin, dir) = stub_greycard_cli(tag);
        let lib = Lib::new(tag);
        for file in files {
            fs::write(lib.root.join(file), b"raw").unwrap();
        }
        (lib, bin, dir)
    }

    #[cfg(unix)]
    fn keeper(lib: &Lib, file: &str) -> i64 {
        let frame = lib.frame(file, None);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [frame]);
        frame
    }

    #[cfg(unix)]
    fn apply_req(preset_id: &str, program: &str, scope: PresetScope) -> ApplyPresetRequest {
        ApplyPresetRequest {
            preset_id: preset_id.to_string(),
            program: program.to_string(),
            scope,
            include_edited: false,
            remember: false,
        }
    }

    #[cfg(unix)]
    fn apply(lib: &Lib, req: &ApplyPresetRequest, ctx: &ProgramContext) -> ApplyReport {
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test preset", 0);
        let report = apply_with(lib.d(), lib.job, req, ctx, &stop, &task).unwrap();
        task.finish();
        report
    }

    #[cfg(unix)]
    fn find_row(ctx: &ProgramContext, name: &str) -> CatalogPreset {
        let (rows, _, _) = build_catalogue(ctx);
        rows.into_iter()
            .find(|r| r.name == name)
            .expect("a catalogue row")
            .clone()
    }

    #[cfg(unix)]
    #[test]
    fn greycard_apply_converts_an_xmp_and_applies_by_gcp_path() {
        let (lib, bin, dir) = stub_album("preset-convert", &["a.jpg", "b.jpg"]);
        keeper(&lib, "a.jpg");
        keeper(&lib, "b.jpg");
        fs::write(dir.join("edited/a.jpg"), b"").unwrap();
        let incoming = tempdir("convert-in");
        fs::write(incoming.join("Warm.xmp"), XMP_PRESET).unwrap();
        let out = import_into(
            &lib.root.join("presets"),
            &[incoming.join("Warm.xmp").to_string_lossy().into_owned()],
            false,
        );
        assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
        let ctx = test_ctx(lib.d(), bin.clone(), vec![], incoming.clone(), false);
        let entry = find_row(&ctx, "Track Warm");
        let req = apply_req(&entry.id, "greycard", PresetScope::Keepers);
        let report = apply(&lib, &req, &ctx);
        assert_eq!(
            (report.applied, report.skipped, report.failed),
            (1, 1, 0),
            "{}",
            report.summary()
        );
        assert!(report.outcome().is_ok(), "{}", report.summary());
        let log = fs::read_to_string(dir.join("cli.log")).unwrap_or_default();
        // Applied by the converted .gcp path, to b.jpg only (a.jpg is edited).
        assert!(log.contains(".gcp b.jpg") || log.contains(".gcp "), "{log}");
        assert!(
            log.lines()
                .any(|l| l.contains("applyarg") && l.contains(".gcp") && l.contains("b.jpg")),
            "{log}"
        );
        assert!(
            !log.contains("a.jpg"),
            "the edited file was never handed over: {log}"
        );
        // The private conversion store is cleaned up.
        let priv_root = lib.root.join("presets-greycard");
        let left = priv_root.exists() && fs::read_dir(&priv_root).unwrap().next().is_some();
        assert!(!left, "the private store was removed");
        let _ = fs::remove_dir_all(&incoming);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn greycard_apply_fails_per_file_and_never_on_a_ghost() {
        let (lib, bin, dir) = stub_album("preset-failures", &["real.jpg"]);
        keeper(&lib, "ghost.jpg");
        keeper(&lib, "real.jpg");
        let ctx = test_ctx(lib.d(), bin, vec![], dir.clone(), false);
        let entry = find_row(&ctx, "Warm Negative");
        let req = apply_req(&entry.id, "greycard", PresetScope::Keepers);
        let report = apply(&lib, &req, &ctx);
        assert_eq!(
            (report.applied, report.failed, report.total),
            (1, 1, 2),
            "{}",
            report.summary()
        );
        assert!(
            report.failures[0].path.ends_with("ghost.jpg"),
            "{:?}",
            report.failures
        );
        assert!(report.failures[0].error.contains("not there any more"));
        let log = fs::read_to_string(dir.join("cli.log")).unwrap_or_default();
        assert!(
            !log.contains("ghost.jpg"),
            "a ghost never reaches the CLI: {log}"
        );
        assert!(report.outcome().unwrap_err().contains("1 failed"));

        // Unknown preset and program fail before any file is touched.
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test preset", 0);
        let bad = apply_req("gcp:nope", "greycard", PresetScope::Keepers);
        assert!(apply_with(lib.d(), lib.job, &bad, &ctx, &stop, &task)
            .unwrap_err()
            .contains("no longer there"));
        let bad_program = apply_req(&entry.id, "nope", PresetScope::Keepers);
        assert!(
            apply_with(lib.d(), lib.job, &bad_program, &ctx, &stop, &task)
                .unwrap_err()
                .contains("Unknown photo program")
        );
        task.fail("test");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_remembered_preset_round_trips_and_a_legacy_one_still_lists() {
        let (lib, bin, dir) = stub_album("preset-remember", &["a.jpg"]);
        let frame = keeper(&lib, "a.jpg");
        lib.sql("UPDATE images SET picked=1 WHERE id=?", [frame]);
        let ctx = test_ctx(lib.d(), bin.clone(), vec![], dir.clone(), false);
        let entry = find_row(&ctx, "Warm Negative");
        let mut req = apply_req(&entry.id, "greycard", PresetScope::Keepers);
        req.remember = true;
        let report = apply(&lib, &req, &ctx);
        assert_eq!(report.applied, 1, "{}", report.summary());

        let stored: String = lib.one("SELECT settings_json FROM jobs WHERE id=?", [lib.job]);
        let map: Map<String, Value> = serde_json::from_str(&stored).unwrap();
        assert_eq!(map["preset"], json!(entry.id));
        assert_eq!(map["preset_name"], json!("Warm Negative"));
        assert_eq!(map["preset_program"], json!("greycard"));
        assert!(!map.contains_key("greycard_preset") && !map.contains_key("greycard_preset_path"));

        let listed = list_with(lib.d(), Some(lib.job), &ctx).unwrap();
        assert_eq!(listed["remembered"]["id"], json!(entry.id));
        assert_eq!(listed["remembered"]["name"], json!("Warm Negative"));
        assert_eq!(listed["remembered"]["program"], json!("greycard"));
        assert_eq!(listed["pickedCount"], json!(1));
        assert_eq!(listed["keeperCount"], json!(1));
        let marked: Vec<&Value> = listed["presets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["remembered"] == json!(true))
            .collect();
        assert_eq!(marked.len(), 1, "{listed}");
        assert_eq!(marked[0]["available"], json!(true));

        // A remembered id no source lists any more is shown as an
        // unavailable row standing for that id.
        lib.sql(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            rusqlite::params![
                json!({
                    "preset": "gcp:gone",
                    "preset_name": "Gone Preset",
                    "preset_program": "greycard"
                })
                .to_string(),
                lib.job
            ],
        );
        let listed = list_with(lib.d(), Some(lib.job), &ctx).unwrap();
        let gone = listed["presets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["name"] == json!("Gone Preset"))
            .expect("the remembered preset is listed even when gone");
        assert_eq!(gone["id"], json!("gcp:gone"));
        assert_eq!(gone["format"], json!("gcp"));
        assert_eq!(gone["available"], json!(false));
        assert_eq!(gone["remembered"], json!(true));
        assert_eq!(listed["remembered"]["id"], json!("gcp:gone"));
        assert_eq!(listed["remembered"]["program"], json!("greycard"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn lightroom_waits_and_darktable_refuses_until_found() {
        let (lib, bin, dir) = stub_album("preset-lr-apply", &["a.jpg"]);
        let frame = keeper(&lib, "a.jpg");
        let incoming = tempdir("lr-apply-in");
        let settings = incoming.join("Settings");
        fs::create_dir_all(&settings).unwrap();
        fs::write(incoming.join("Warm.xmp"), XMP_PRESET).unwrap();
        fs::write(
            incoming.join("style.dtstyle"),
            "<?xml version=\"1.0\"?><darktable_style version=\"1.0\"><info>\
             <name>My Look</name><description>d</description></info>\
             <style><plugin><num>1</num><operation>exposure</operation></plugin></style></darktable_style>",
        )
        .unwrap();
        let out = import_into(
            &lib.root.join("presets"),
            &[
                incoming.join("Warm.xmp").to_string_lossy().into_owned(),
                incoming
                    .join("style.dtstyle")
                    .to_string_lossy()
                    .into_owned(),
            ],
            false,
        );
        assert_eq!(out["imported"].as_array().unwrap().len(), 2, "{out}");
        let ctx = test_ctx(lib.d(), bin.clone(), vec![], settings.clone(), true);
        let xmp = find_row(&ctx, "Track Warm");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test lr", 0);
        let req = apply_req(&xmp.id, "lightroom", PresetScope::Selected(vec![frame]));
        let report = apply_with(lib.d(), lib.job, &req, &ctx, &stop, &task).unwrap();
        task.finish();
        assert_eq!(report.waiting, 1);
        assert!(
            report
                .summary()
                .contains("is ready for 1 photo in Lightroom Classic"),
            "{}",
            report.summary()
        );
        assert!(
            report
                .detail_line()
                .contains("Restart Lightroom Classic so that it sees the new preset"),
            "{}",
            report.detail_line()
        );
        assert!(report.outcome().is_ok());

        // A .gcp cannot go to Lightroom; a dtstyle only goes to darktable,
        // and refuses with the plain reason where darktable is not found.
        let task = lib.d().hub.start("test lr gcp", 0);
        let warm = find_row(&ctx, "Warm Negative");
        let req = apply_req(&warm.id, "lightroom", PresetScope::Selected(vec![frame]));
        assert!(apply_with(lib.d(), lib.job, &req, &ctx, &stop, &task)
            .unwrap_err()
            .contains("cannot use this preset"));
        let style = find_row(&ctx, "My Look");
        assert_eq!(style.programs, vec!["darktable".to_string()]);
        let mut no_dt = test_ctx(lib.d(), bin.clone(), vec![], settings, true);
        no_dt.darktable_config = Some(lib.root.join("no-darktable-config"));
        let req = apply_req(&style.id, "darktable", PresetScope::Selected(vec![frame]));
        let err = apply_with(lib.d(), lib.job, &req, &no_dt, &stop, &task).unwrap_err();
        assert!(
            err.contains("darktable was not found on this computer"),
            "{err}"
        );
        task.fail("test");
        let _ = fs::remove_dir_all(&incoming);
        let _ = fs::remove_dir_all(&dir);
    }
    #[cfg(unix)]
    #[test]
    fn real_greycard_binary_lists_and_applies_when_named() {
        // Local check only: CONROD_GREYCARD_REAL_BIN=<greycard> with HOME
        // pointed at a private temp folder, so the binary's own store is
        // the seeded temp one and never the photographer's. Unset, the
        // stub tests above stand in for it.
        let Some(bin) = std::env::var_os("CONROD_GREYCARD_REAL_BIN").map(PathBuf::from) else {
            return;
        };
        if !bin.is_file() {
            return;
        }
        let Some(home) = std::env::var_os("HOME").map(PathBuf::from) else {
            return;
        };
        let store = home.join(".config/greycard/presets");
        fs::create_dir_all(&store).unwrap();
        let incoming = tempdir("real-greycard-in");
        let warm = incoming.join("Warm.xmp");
        fs::write(&warm, XMP_PRESET).unwrap();
        let seeded = std::process::Command::new(&bin)
            .args(["presets", "--dir"])
            .arg(&store)
            .args(["--import"])
            .arg(&warm)
            .output()
            .expect("run the real greycard to seed its private store");
        assert!(
            seeded.status.success(),
            "seeding failed: {}",
            String::from_utf8_lossy(&seeded.stderr)
        );

        let lib = Lib::new("preset-real-greycard");
        let frame_a = lib.frame("a.jpg", None);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [frame_a]);
        let frame_b = lib.frame("b.jpg", None);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [frame_b]);
        fs::write(lib.root.join("a.jpg"), b"raw").unwrap();
        fs::write(lib.root.join("b.jpg"), b"raw").unwrap();
        let ctx = test_ctx(lib.d(), bin, vec![], incoming.clone(), false);

        // The store preset lists with its exact name from its .gcp.
        let gcp = find_row(&ctx, "Track Warm");
        assert_eq!((gcp.format, gcp.origin), ("gcp", "greycard"));
        assert!(Path::new(&gcp.path).is_file());

        // Applying by path writes one history step beside the photo.
        let req = apply_req(&gcp.id, "greycard", PresetScope::Selected(vec![frame_a]));
        let report = apply(&lib, &req, &ctx);
        assert_eq!(report.applied, 1, "{}", report.summary());
        assert!(
            lib.root.join("a.jpg.gcd").is_file(),
            "the .gcd sidecar was written"
        );
        let mut again = apply_req(&gcp.id, "greycard", PresetScope::Selected(vec![frame_a]));
        again.include_edited = true;
        let report = apply(&lib, &again, &ctx);
        assert_eq!(report.unchanged, 1, "{}", report.summary());

        // And an .xmp only in Conrod's library converts privately, then
        // applies by the produced .gcp path.
        let out = import_into(
            &lib.root.join("presets"),
            &[warm.to_string_lossy().into_owned()],
            false,
        );
        assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
        let (rows, _, _) = build_catalogue(&ctx);
        let xmp = rows
            .iter()
            .find(|r| r.name == "Track Warm" && r.format == "xmp")
            .expect("the library xmp row")
            .clone();
        let req = apply_req(&xmp.id, "greycard", PresetScope::Selected(vec![frame_b]));
        let report = apply(&lib, &req, &ctx);
        assert_eq!(report.applied, 1, "{}", report.summary());
        assert!(lib.root.join("b.jpg.gcd").is_file());
        let _ = fs::remove_dir_all(&incoming);
    }

    #[test]
    fn import_identity_is_uuid_else_format_group_and_name() {
        // Two packs can both hold a preset called "01": different
        // formats and different groups are different presets, and
        // replacing one never writes over another's path.
        let lib = Lib::new("preset-identity");
        let root = lib.root.join("presets");
        let incoming = tempdir("identity-in");
        let pack_a = incoming.join("PackA");
        let pack_b = incoming.join("PackB");
        let pack_c = incoming.join("PackC");
        for pack in [&pack_a, &pack_b, &pack_c] {
            fs::create_dir_all(pack).unwrap();
        }
        let xmp_a = XMP_NO_GROUP
            .replace("Track Warm", "01")
            .replace("DEF-456", "AAA-111");
        let xmp_c = XMP_NO_GROUP
            .replace("Track Warm", "01")
            .replace("DEF-456", "CCC-333");
        let gcp_b = r#"{"version":3,"name":"01","sections":["light"]}"#;
        fs::write(pack_a.join("01.xmp"), &xmp_a).unwrap();
        fs::write(pack_b.join("01.gcp"), gcp_b).unwrap();
        fs::write(pack_c.join("01.xmp"), &xmp_c).unwrap();
        let paths: Vec<String> = [&pack_a, &pack_b, &pack_c]
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let out = import_into(&root, &paths, false);
        assert_eq!(out["imported"].as_array().unwrap().len(), 3, "{out}");
        assert!(out["conflicts"].as_array().unwrap().is_empty(), "{out}");
        let stored: Vec<PathBuf> = out["imported"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| PathBuf::from(v["path"].as_str().unwrap()))
            .collect();
        assert_eq!(fs::read_to_string(&stored[0]).unwrap(), xmp_a);
        assert_eq!(fs::read_to_string(&stored[1]).unwrap(), gcp_b);
        assert_eq!(fs::read_to_string(&stored[2]).unwrap(), xmp_c);

        // Changed PackB content conflicts with PackB only, and replace
        // overwrites only PackB's .gcp path.
        let gcp_b2 = r#"{"version":3,"name":"01","sections":["light","grain"]}"#;
        fs::write(pack_b.join("01.gcp"), gcp_b2).unwrap();
        let out = import_into(&root, &[pack_b.to_string_lossy().into_owned()], false);
        assert_eq!(out["conflicts"].as_array().unwrap().len(), 1, "{out}");
        assert_eq!(
            fs::read_to_string(&stored[1]).unwrap(),
            gcp_b,
            "not overwritten yet"
        );
        let out = import_into(&root, &[pack_b.to_string_lossy().into_owned()], true);
        assert_eq!(out["imported"].as_array().unwrap().len(), 1, "{out}");
        assert_eq!(fs::read_to_string(&stored[1]).unwrap(), gcp_b2);
        assert_eq!(
            fs::read_to_string(&stored[0]).unwrap(),
            xmp_a,
            "PackA untouched"
        );
        assert_eq!(
            fs::read_to_string(&stored[2]).unwrap(),
            xmp_c,
            "PackC untouched"
        );
        let _ = fs::remove_dir_all(&incoming);
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_atomic_write_keeps_the_original_and_removes_the_temp() {
        let dir = tempdir("atomic-fail");
        let dest = dir.join("preset.xmp");
        fs::create_dir_all(&dest).unwrap();
        fs::write(dest.join("keep.txt"), "keep me").unwrap();
        // Renaming a file over a non-empty directory fails; the write
        // must report it, keep what was there, and leave no temp behind.
        assert!(write_atomic_bytes(&dest, b"replacement").is_err());
        assert_eq!(
            fs::read_to_string(dest.join("keep.txt")).unwrap(),
            "keep me"
        );
        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|name| name.starts_with(".preset.xmp.tmp-"))
            .collect();
        assert!(
            leftovers.is_empty(),
            "temp files left behind: {leftovers:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn a_gone_remembered_id_does_not_mark_a_same_named_preset() {
        let lib = Lib::new("preset-remembered-id");
        let (bin, stub_dir) = stub_greycard_cli("remembered-id");
        let incoming = tempdir("remembered-id-in");
        let pack_b = incoming.join("PackB");
        fs::create_dir_all(&pack_b).unwrap();
        fs::write(incoming.join("a.xmp"), XMP_PRESET).unwrap();
        fs::write(pack_b.join("b.xmp"), XMP_NO_GROUP).unwrap();
        let out = import_into(
            &lib.root.join("presets"),
            &[
                incoming.join("a.xmp").to_string_lossy().into_owned(),
                pack_b.to_string_lossy().into_owned(),
            ],
            false,
        );
        assert_eq!(out["imported"].as_array().unwrap().len(), 2, "{out}");
        let gone_id = out["imported"][0]["id"].as_str().unwrap().to_string();
        let gone_path = PathBuf::from(out["imported"][0]["path"].as_str().unwrap());
        lib.sql(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            rusqlite::params![
                json!({
                    "preset": gone_id,
                    "preset_name": "Track Warm",
                    "preset_program": "greycard"
                })
                .to_string(),
                lib.job
            ],
        );
        fs::remove_file(&gone_path).unwrap();

        let ctx = test_ctx(lib.d(), bin, vec![], incoming.clone(), false);
        let listed = list_with(lib.d(), Some(lib.job), &ctx).unwrap();
        let marked: Vec<&Value> = listed["presets"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|p| p["remembered"] == json!(true))
            .collect();
        assert_eq!(
            marked.len(),
            1,
            "only the unavailable row is marked: {listed}"
        );
        assert_eq!(marked[0]["id"], json!(gone_id));
        assert_eq!(marked[0]["available"], json!(false));
        let survivor = listed["presets"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["available"] == json!(true) && p["name"] == json!("Track Warm"))
            .expect("the other Track Warm is still listed");
        assert_eq!(
            survivor["remembered"],
            json!(false),
            "not preselected by name"
        );
        assert_eq!(listed["remembered"]["id"], json!(gone_id));
        let _ = fs::remove_dir_all(&incoming);
        let _ = fs::remove_dir_all(&stub_dir);
    }

    #[test]
    fn legacy_greycard_preset_keys_are_ignored() {
        // Those settings were never released: a file or album carrying
        // the old keys loads with them simply ignored.
        let lib = Lib::new("preset-legacy-keys");
        let (bin, stub_dir) = stub_greycard_cli("legacy-keys");
        lib.sql(
            "UPDATE jobs SET settings_json=? WHERE id=?",
            rusqlite::params![
                json!({
                    "greycard_preset": "Gone Preset",
                    "greycard_preset_path": "/gone.gcp"
                })
                .to_string(),
                lib.job
            ],
        );
        let ctx = test_ctx(lib.d(), bin, vec![], lib.root.clone(), false);
        let listed = list_with(lib.d(), Some(lib.job), &ctx).unwrap();
        assert_eq!(listed["remembered"], json!(null), "{listed}");
        assert!(
            listed["presets"]
                .as_array()
                .unwrap()
                .iter()
                .all(|p| p["name"] != json!("Gone Preset")),
            "no unavailable row from ignored keys: {listed}"
        );
        let _ = fs::remove_dir_all(&stub_dir);
    }

    fn report(
        preset: &str,
        ready_for: bool,
        waiting: usize,
        applied: usize,
        unchanged: usize,
        skipped: usize,
        failures: Vec<FailedFile>,
    ) -> ApplyReport {
        let failed = failures.len();
        ApplyReport {
            preset: preset.to_string(),
            program: if ready_for { "lightroom" } else { "greycard" }.to_string(),
            program_name: String::new(),
            preset_path: String::new(),
            scope: "keepers".to_string(),
            total: applied + unchanged + skipped + failed + waiting,
            applied,
            unchanged,
            skipped,
            waiting,
            ready_for,
            failed,
            failures,
            notes: Vec::new(),
        }
    }

    fn failed_file(name: &str) -> FailedFile {
        FailedFile {
            path: format!("/photos/{name}"),
            error: "corrupt sidecar".to_string(),
        }
    }

    #[test]
    fn result_words_cover_plural_singular_and_zero_counts() {
        // The brief's examples, word for word. Zero counts are left
        // out, except that an all-zero result still shows its count.
        let plural = report(
            "Warm Negative",
            false,
            0,
            12,
            3,
            2,
            vec![failed_file("x.jpg")],
        );
        assert_eq!(
            plural.summary(),
            "“Warm Negative” was applied to 12 photos. 3 already had it. \
             2 were left alone because they already have an edit. 1 failed."
        );
        let singular = report("Warm Negative", false, 0, 1, 0, 1, vec![]);
        assert_eq!(
            singular.summary(),
            "“Warm Negative” was applied to 1 photo. \
             1 was left alone because it already has an edit."
        );
        let only_applied = report("Warm Negative", false, 0, 2, 0, 0, vec![]);
        assert_eq!(
            only_applied.summary(),
            "“Warm Negative” was applied to 2 photos."
        );
        let all_zero = report("Warm Negative", false, 0, 0, 0, 0, vec![]);
        assert_eq!(
            all_zero.summary(),
            "“Warm Negative” was applied to 0 photos."
        );

        // Lightroom reads as readiness, never as an apply.
        let ready = report("Track Warm", true, 12, 0, 0, 2, vec![]);
        assert_eq!(
            ready.summary(),
            "“Track Warm” is ready for 12 photos in Lightroom Classic. \
             2 were left alone because they already have an edit."
        );
        let ready_one = report("Track Warm", true, 1, 0, 0, 1, vec![]);
        assert_eq!(
            ready_one.summary(),
            "“Track Warm” is ready for 1 photo in Lightroom Classic. \
             1 was left alone because it already has an edit."
        );
        let ready_zero = report("Track Warm", true, 0, 0, 0, 0, vec![]);
        assert_eq!(
            ready_zero.summary(),
            "“Track Warm” is ready for 0 photos in Lightroom Classic."
        );
    }

    #[test]
    fn result_words_quote_names_without_escapes() {
        // A name with quotes reads as written inside curly quotes, with
        // no backslash escapes; a Japanese name reads as itself.
        let quoted = report("My \"Quoted\" Preset", false, 0, 1, 0, 0, vec![]);
        assert_eq!(
            quoted.summary(),
            "“My \"Quoted\" Preset” was applied to 1 photo."
        );
        assert!(!quoted.summary().contains('\\'), "{}", quoted.summary());
        let japanese = report("東京のプリセット", false, 0, 1, 0, 0, vec![]);
        assert_eq!(
            japanese.summary(),
            "“東京のプリセット” was applied to 1 photo."
        );
    }

    #[test]
    fn a_failed_result_names_at_most_three_photos() {
        let five = report(
            "Warm Negative",
            false,
            0,
            1,
            0,
            0,
            (1..=5).map(|n| failed_file(&format!("p{n}.jpg"))).collect(),
        );
        let err = five.outcome().unwrap_err();
        assert!(err.contains("5 failed"), "{err}");
        assert!(
            err.contains("p1.jpg") && err.contains("p2.jpg") && err.contains("p3.jpg"),
            "{err}"
        );
        assert!(!err.contains("p4.jpg") && !err.contains("p5.jpg"), "{err}");
        assert!(err.contains("and 2 more"), "{err}");

        let two = report(
            "Warm Negative",
            false,
            0,
            1,
            0,
            0,
            vec![failed_file("a.jpg"), failed_file("b.jpg")],
        );
        let err = two.outcome().unwrap_err();
        assert!(err.contains("a.jpg") && err.contains("b.jpg"), "{err}");
        assert!(!err.contains("and "), "{err}");

        let clean = report("Warm Negative", false, 0, 1, 0, 0, vec![]);
        assert!(clean.outcome().is_ok());
    }

    #[cfg(unix)]
    #[test]
    fn empty_scopes_say_so_plainly() {
        let lib = Lib::new("preset-empty-scope");
        let (bin, stub_dir) = stub_greycard_cli("empty-scope");
        let ctx = test_ctx(lib.d(), bin, vec![], lib.root.clone(), false);
        let entry = find_row(&ctx, "Warm Negative");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test empty scope", 0);
        for (scope, want) in [
            (
                PresetScope::Keepers,
                "This album has no suggested keepers yet",
            ),
            (
                PresetScope::Picked,
                "No photos are picked in this album yet",
            ),
            (PresetScope::Selected(vec![9999]), "No photos are selected"),
        ] {
            let req = apply_req(&entry.id, "greycard", scope);
            let err = apply_with(lib.d(), lib.job, &req, &ctx, &stop, &task).unwrap_err();
            assert_eq!(err, want);
        }
        task.fail("test");
        assert_eq!(
            preset_scope(Some("selected"), &[], None).unwrap_err(),
            "Select a photo first"
        );
        assert_eq!(
            preset_scope(Some("single"), &[], None).unwrap_err(),
            "Select a photo first"
        );
        let _ = fs::remove_dir_all(&stub_dir);
    }

    #[test]
    fn scan_library_leaves_non_presets_out_silently_but_reports_damage() {
        let dir = tempdir("scan-silent");
        let lib = dir.join("presets");
        fs::create_dir_all(&lib).unwrap();
        fs::write(lib.join("good.xmp"), XMP_PRESET).unwrap();
        let look = XMP_PRESET.replace("Normal", "Look");
        fs::write(lib.join("look.xmp"), look).unwrap();
        fs::write(lib.join("broken.gcp"), "{not json").unwrap();
        let (files, problems) = scan_library(&lib);
        assert_eq!(files.len(), 1, "{files:?}");
        assert_eq!(
            problems.len(),
            1,
            "only the damaged file is a problem: {problems:?}"
        );
        assert!(problems[0].contains("broken.gcp"), "{problems:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn round_trip_keep_add_to_clash_replace_and_refusals() {
        let lib = Lib::new("preset-round-trip");
        let work = tempdir("round-trip");
        let lr_settings = work.join("lr-settings");
        let lr_racing = lr_settings.join("Racing");
        let dt_cfg = work.join("dt-cfg");
        let gc_store = work.join("gc-store");
        fs::create_dir_all(&lr_racing).unwrap();
        fs::create_dir_all(&dt_cfg).unwrap();
        fs::create_dir_all(&gc_store).unwrap();

        // Seed Lightroom with a preset (and a clashing copy in Settings later).
        let lr_xmp = lr_racing.join("track.xmp");
        fs::write(&lr_xmp, XMP_PRESET).unwrap();

        // Seed darktable data.db with a user style.
        let dt_db = dt_cfg.join("data.db");
        let conn = rusqlite::Connection::open(&dt_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE styles (id INTEGER PRIMARY KEY, name VARCHAR, description VARCHAR, iop_list VARCHAR);
             CREATE TABLE style_items (styleid INTEGER, num INTEGER, module INTEGER, operation VARCHAR(256), op_params BLOB, enabled INTEGER, blendop_params BLOB, blendop_version INTEGER, multi_priority INTEGER, multi_name VARCHAR(256), multi_name_hand_edited INTEGER);
             INSERT INTO styles VALUES (1, 'Track|Punchy', 'punch it', 'rawprepare,0,exposure,0,gamma,0');
             INSERT INTO style_items VALUES (1, 0, 7, 'exposure', x'000000000000f03f', 1, NULL, 13, 0, '', 0);",
        )
        .unwrap();
        drop(conn);

        // Stub greycard CLI with its own scratch store.
        let (gc_bin, stub_dir) = stub_greycard_cli("round-trip");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: Some(gc_bin),
            lightroom_roots: Some(vec![lr_settings.clone()]),
            lightroom_settings_dir: Some(lr_settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: Some(dt_cfg.clone()),
            greycard_store_dir: Some(gc_store.clone()),
        };

        let (catalogue, problems, _) = build_catalogue(&ctx);
        assert!(problems.is_empty(), "{problems:?}");
        let lr_row = catalogue.iter().find(|r| r.origin == "lightroom").unwrap();
        let dt_row = catalogue.iter().find(|r| r.origin == "darktable").unwrap();
        let gc_row = catalogue
            .iter()
            .find(|r| r.origin == "greycard" && r.name == "Warm Negative")
            .unwrap();

        // 1. Keep in Conrod: Lightroom .xmp, Greycard .gcp, darktable DB style -> .dtstyle XML.
        let kept_lr = keep_with(lib.d(), &ctx, &lr_row.id, false).unwrap();
        assert_eq!(kept_lr["kept"], true);
        let kept_gc = keep_with(lib.d(), &ctx, &gc_row.id, false).unwrap();
        assert_eq!(kept_gc["kept"], true);
        let kept_dt = keep_with(lib.d(), &ctx, &dt_row.id, false).unwrap();
        assert_eq!(kept_dt["kept"], true);
        let dt_saved_path = PathBuf::from(kept_dt["path"].as_str().unwrap());
        assert_eq!(
            dt_saved_path.extension().and_then(|e| e.to_str()),
            Some("dtstyle")
        );
        // Remove darktable DB to prove the kept .dtstyle works independently.
        fs::remove_file(&dt_db).unwrap();
        let (parsed_dt, _) = read_preset(&dt_saved_path).unwrap();
        assert_eq!(parsed_dt.name.as_deref(), Some("Punchy"));
        assert_eq!(parsed_dt.group, "Track");
        assert_eq!(parsed_dt.detail, "punch it");

        // 2. Add to Lightroom: clash detection without replace, then confirmed replace.
        let conflict_xmp = XMP_PRESET
            .replace("ABC-123", "DIFFERENT-999")
            .replace("+0.35", "+1.25");
        let conflict_src = work.join("other-track.xmp");
        fs::write(&conflict_src, &conflict_xmp).unwrap();
        let _ = import_into(
            &library_root(lib.d()),
            &[conflict_src.to_string_lossy().into_owned()],
            true,
        );
        let (cat2, _, _) = build_catalogue(&ctx);
        let other_lr = cat2
            .iter()
            .find(|r| r.uuid.as_deref() == Some("DIFFERENT-999"))
            .unwrap();
        let lr_clash = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: other_lr.id.clone(),
                target: "lightroom".into(),
                path: None,
                replace: false,
            },
        )
        .unwrap();
        assert_eq!(lr_clash["clash"], true);
        assert!(fs::read_to_string(&lr_xmp).unwrap().contains("ABC-123"));

        let lr_replaced = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: other_lr.id.clone(),
                target: "lightroom".into(),
                path: None,
                replace: true,
            },
        )
        .unwrap();
        assert_eq!(lr_replaced["ok"], true);
        assert!(fs::read_to_string(&lr_xmp)
            .unwrap()
            .contains("DIFFERENT-999"));

        // 3. Add to Greycard: install, clash without replace, confirmed replace.
        let gc_add1 = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: other_lr.id.clone(),
                target: "greycard".into(),
                path: None,
                replace: false,
            },
        )
        .unwrap();
        assert_eq!(gc_add1["ok"], true);
        assert_eq!(gc_add1["clash"], false);
        let gc_clash = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: other_lr.id.clone(),
                target: "greycard".into(),
                path: None,
                replace: false,
            },
        )
        .unwrap();
        assert_eq!(gc_clash["clash"], true);
        let gc_replaced = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: other_lr.id.clone(),
                target: "greycard".into(),
                path: None,
                replace: true,
            },
        )
        .unwrap();
        assert_eq!(gc_replaced["ok"], true);

        // 4. Save copy for darktable returns valid .dtstyle path and instructions.
        let dt_export_dir = work.join("dt-export");
        fs::create_dir_all(&dt_export_dir).unwrap();
        let dt_copy = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: kept_dt["id"].as_str().unwrap().into(),
                target: "darktable".into(),
                path: Some(dt_export_dir.to_string_lossy().into_owned()),
                replace: false,
            },
        )
        .unwrap();
        assert_eq!(dt_copy["ok"], true);
        assert!(PathBuf::from(dt_copy["path"].as_str().unwrap()).is_file());
        assert!(dt_copy["instructions"].as_str().unwrap().contains("Styles"));

        // 5. Cross-format refusals (Limits from #66).
        let lr_refuse_dt = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: kept_dt["id"].as_str().unwrap().into(),
                target: "lightroom".into(),
                path: None,
                replace: false,
            },
        )
        .unwrap_err();
        assert!(lr_refuse_dt.contains("darktable style"));

        let gc_refuse_dt = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: kept_dt["id"].as_str().unwrap().into(),
                target: "greycard".into(),
                path: None,
                replace: false,
            },
        )
        .unwrap_err();
        assert!(gc_refuse_dt.contains("darktable style"));

        let dt_refuse_lr = add_to_with(
            lib.d(),
            &ctx,
            &PresetsAddToArgs {
                id: other_lr.id.clone(),
                target: "darktable".into(),
                path: None,
                replace: false,
            },
        )
        .unwrap_err();
        assert!(dt_refuse_lr.contains("cannot become a darktable style"));

        let _ = fs::remove_dir_all(&work);
        let _ = fs::remove_dir_all(&stub_dir);
    }
}
