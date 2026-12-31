//! darktable styles, and the sidecar darktable itself would write.
//!
//! A darktable style (`.dtstyle`, or a row of its `data.db`) is applied the
//! way darktable's own sidecar says so: `<photo>.xmp` beside the photo, by
//! its full name (`IMG_1.CR3.xmp`). The file carries the history stack that
//! renders the photo, so writing one field for field from a style renders
//! pixel-identical to darktable's own `--style` (verified on 5.6.2).
//!
//! Onto a photo darktable has already edited, a style lands on top of the
//! history that is in force: steps past `history_end` (undone) go, the rest
//! stands byte for byte, and each style item either takes the place of the
//! instance it names or becomes a new instance of its module. That is the
//! merge darktable's style application does (`styles.c`'s
//! `_styles_apply_to_image_ext`, `history.c`'s
//! `dt_history_merge_module_into_history`, `_ioppr_update_for_entries` in
//! `iop_order.c`), expressed in the sidecar alone. Everything that is not a
//! darktable history property — rating and tags darktable keeps there, masks,
//! and what other programs wrote — is left exactly as it was.
//!
//! One hazard shapes the fresh sidecar: darktable looks for a Lightroom
//! sidecar (`IMG_1.xmp`, the name Conrod writes) only when no darktable
//! sidecar exists (`image.c`, `dt_image_import_internal`: the Lightroom
//! import runs only when no `.xmp` of darktable's was read), and a darktable
//! sidecar supersedes a JPEG's embedded XMP just as completely. Creating
//! `IMG_1.CR3.xmp` would therefore silently drop the rating, colour label
//! and keywords Conrod and Lightroom keep in `IMG_1.xmp` (or in the JPEG).
//! A new sidecar carries them over, in the form darktable itself writes.
//! [`carry_marks`] keeps them carried afterwards, when Conrod writes its
//! marks into `IMG_1.xmp` on a photo that already has a darktable sidecar.
//!
//! A photo already in darktable's library keeps the library's own version
//! of it — its database history, not the sidecar beside the file — until
//! the photographer loads the sidecar again: in darktable 5.6 that is the
//! **"load sidecar file..."** button of the history module (`src/libs/
//! copy_history.c` in tag `release-5.6.2`, tooltip "open an XMP sidecar
//! file and apply it to selected images"; `po/darktable.pot` at the same
//! tag writes the words out). Writing the sidecar therefore never changes
//! what darktable shows for a photo it already holds, and wording that
//! says a style was applied must say it is waiting in the sidecar.
//! For the same reason marks are carried only into a sidecar darktable has
//! not taken over yet ([`carry_marks`]): once darktable has written the
//! sidecar (its timestamps and hashes are the sign), Conrod leaves it
//! byte for byte alone, and the photographer is told to select the photo
//! in darktable and choose "load sidecar file..." there.

use std::collections::{HashMap, HashSet};
use std::fmt::Write as _;
use std::io::{self, Write as _};
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use roxmltree::{Document, Node};
use rusqlite::{Connection, OpenFlags};

const DT: &str = "http://darktable.sf.net/";
const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// One module's settings in a style: what darktable puts in one history
/// entry. `op_params` and `blendop_params` are the text darktable writes in
/// the sidecar — compressed (`gz` plus base64) or plain hex, either way byte
/// for byte what the style held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleItem {
    pub operation: String,
    /// The module version the parameters belong to (`darktable:modversion`).
    pub module: i64,
    pub op_params: String,
    pub enabled: bool,
    pub blendop_params: Option<String>,
    pub blendop_version: i64,
    pub multi_priority: i64,
    pub multi_name: String,
    pub multi_name_hand_edited: bool,
}

/// A darktable style: its name as darktable shows it, and its modules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Style {
    pub name: String,
    pub description: String,
    /// The module order the style was made with, as darktable writes it
    /// (`rawprepare,0,...,gamma,0`), when it has one.
    pub iop_list: Option<String>,
    pub items: Vec<StyleItem>,
}

/// What applying a style came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    /// The sidecar was written.
    Written,
    /// The style was already the last thing in the history: nothing changed.
    Unchanged,
}

/// Whether darktable has edited a photo beyond its automatic modules.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Edited {
    No,
    Yes,
    /// It cannot be told. Callers must treat this as edited.
    Unknown,
}

/// The modules darktable itself switches on with no say from the
/// photographer: an enabled history entry for anything else is an edit.
/// This is the list `_image_altered_deprecated` in `exif.cc` exempts,
/// without `basecurve`, which that code exempts only in the
/// display-referred workflow Conrod cannot know from the file: calling a
/// hand-set basecurve automatic could apply a style over an edit unseen.
const AUTOMATIC: [&str; 9] = [
    "flip",
    "dither",
    "highlights",
    "rawprepare",
    "colorin",
    "colorout",
    "gamma",
    "demosaic",
    "temperature",
];

/// darktable's sidecar for `image`: its full file name plus `.xmp`, as
/// `IMG_1.CR3.xmp` (not `IMG_1.xmp`, which is Lightroom's name and Conrod's).
pub fn sidecar_for(image: &Path) -> PathBuf {
    let mut name = image
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(".xmp");
    image.with_file_name(name)
}

// --- small text helpers ---------------------------------------------------------

/// `value` as it stands in an XML attribute. XML 1.0 cannot carry most
/// control characters, so those are left out (as `xmp.rs` does).
fn escaped_attribute(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            _ => out.push(character),
        }
    }
    out
}

/// `value` as it stands in XML text.
fn escaped_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for character in value.chars() {
        match character {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '\u{0}'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' => {}
            _ => out.push(character),
        }
    }
    out
}

/// A name the way darktable shows it: the `_l10n_` markers that wrap its
/// factory names for translation come off, the `|` group separators stay
/// (`dt_util_localize_segmented_name`, without the translating).
fn tidy(name: &str) -> String {
    name.split('|')
        .map(|segment| segment.strip_prefix("_l10n_").unwrap_or(segment))
        .collect::<Vec<_>>()
        .join("|")
}

/// A description the same way: one leading marker if it has one.
fn tidy_description(description: &str) -> String {
    description
        .strip_prefix("_l10n_")
        .unwrap_or(description)
        .to_string()
}

/// The encoding a sidecar's bytes were in, so a rewrite goes back in the
/// same one and every other byte of the file stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Encoding {
    Utf8,
    Utf16Le,
    Utf16Be,
}

impl Encoding {
    fn decode(bytes: &[u8]) -> Option<(String, Encoding)> {
        if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
            utf16_text(rest, true).map(|text| (text, Encoding::Utf16Le))
        } else if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
            utf16_text(rest, false).map(|text| (text, Encoding::Utf16Be))
        } else if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
            std::str::from_utf8(rest)
                .ok()
                .map(|text| (text.to_string(), Encoding::Utf8))
        } else {
            std::str::from_utf8(bytes)
                .ok()
                .map(|text| (text.to_string(), Encoding::Utf8))
        }
    }

    fn encode(&self, text: &str) -> Vec<u8> {
        match self {
            Encoding::Utf8 => text.as_bytes().to_vec(),
            Encoding::Utf16Le => {
                let mut out = vec![0xFF, 0xFE];
                out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
                out
            }
            Encoding::Utf16Be => {
                let mut out = vec![0xFE, 0xFF];
                out.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
                out
            }
        }
    }
}

fn utf16_text(bytes: &[u8], little_endian: bool) -> Option<String> {
    if !bytes.len().is_multiple_of(2) {
        return None;
    }
    let units: Vec<u16> = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| {
            if little_endian {
                u16::from_le_bytes(*pair)
            } else {
                u16::from_be_bytes(*pair)
            }
        })
        .collect();
    String::from_utf16(&units).ok()
}

/// `bytes` as darktable's XMP encoder writes them when it does not compress:
/// plain lowercase hex (`dt_exif_xmp_encode_internal` in `exif.cc`, the
/// branch its decoder accepts back). Database blobs are raw, so this is how
/// they go into a sidecar.
fn hex_of(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 15) as usize] as char);
    }
    out
}

/// The bytes a parameter text stands for, darktable's two spellings of them:
/// `gz` plus two digits plus base64 of the zlib stream, or plain hex
/// (`dt_exif_xmp_decode`). `None` for anything else, as darktable reads it.
fn decoded_params(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    use std::io::Read as _;
    let text = text.trim();
    if let Some(rest) = text.strip_prefix("gz") {
        let body = rest.get(2..)?;
        let compressed = base64::engine::general_purpose::STANDARD
            .decode(body)
            .ok()?;
        let mut out = Vec::new();
        flate2::read::ZlibDecoder::new(&compressed[..])
            .read_to_end(&mut out)
            .ok()?;
        Some(out)
    } else {
        if !text.len().is_multiple_of(2)
            || !text
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return None;
        }
        (0..text.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&text[at..at + 2], 16).ok())
            .collect()
    }
}

/// Whether two parameter texts stand for the same bytes, however spelled:
/// darktable writes some compressed and some plain, so the spelling alone
/// must not hide that a style is already applied.
fn same_params(one: &str, other: &str) -> bool {
    one == other
        || matches!((decoded_params(one), decoded_params(other)), (Some(a), Some(b)) if a == b)
}

/// Whether two optional parameter texts stand for the same bytes; absent and
/// empty are the same parameters.
fn same_blendop(one: &Option<String>, other: &Option<String>) -> bool {
    let empty = String::new();
    same_params(
        one.as_ref().unwrap_or(&empty),
        other.as_ref().unwrap_or(&empty),
    )
}

/// The module order list as pairs, or why it cannot be read the way
/// darktable reads it (`dt_ioppr_deserialize_text_iop_order_list`).
fn iop_pairs(text: &str) -> Result<Vec<(String, i64)>, String> {
    let tokens: Vec<&str> = text.split(',').collect();
    if tokens.len() < 2 || !tokens.len().is_multiple_of(2) {
        return Err(format!("The module order list cannot be read: {text:?}"));
    }
    let mut pairs = Vec::with_capacity(tokens.len() / 2);
    for pair in tokens.chunks(2) {
        let instance: i64 = pair[1]
            .trim()
            .parse()
            .map_err(|_| format!("The module order list cannot be read: {text:?}"))?;
        if pair[0].trim().is_empty() || instance < 0 {
            return Err(format!("The module order list cannot be read: {text:?}"));
        }
        pairs.push((pair[0].trim().to_string(), instance));
    }
    Ok(pairs)
}

/// Whether a list is a whole module order, rawprepare first and gamma last,
/// which is the sanity check darktable itself makes before trusting one.
fn iop_sane(pairs: &[(String, i64)]) -> bool {
    pairs.first().is_some_and(|(op, _)| op == "rawprepare")
        && pairs.last().is_some_and(|(op, _)| op == "gamma")
}

fn iop_text(pairs: &[(String, i64)]) -> String {
    let mut out = String::new();
    for (at, (op, instance)) in pairs.iter().enumerate() {
        if at > 0 {
            out.push(',');
        }
        let _ = write!(out, "{op},{instance}");
    }
    out
}

// --- reading a .dtstyle -----------------------------------------------------------

fn flag(text: &str, what: &str) -> Result<bool, String> {
    match text.trim() {
        "1" | "true" => Ok(true),
        "0" | "false" | "" => Ok(false),
        other => Err(format!("The style's {what} is {other:?}, not a flag")),
    }
}

fn number(text: &str, what: &str) -> Result<i64, String> {
    text.trim()
        .parse::<i64>()
        .map_err(|_| format!("The style's {what} is {:?}, not a number", text.trim()))
}

/// The text of the first element named `name` under `under`, trimmed.
fn field(under: Node, name: &str) -> String {
    under
        .descendants()
        .find(|node| node.is_element() && node.tag_name().name() == name)
        .map(|node| {
            node.descendants()
                .filter(Node::is_text)
                .filter_map(|text| text.text())
                .collect::<String>()
                .trim()
                .to_string()
        })
        .unwrap_or_default()
}

/// Serialize a [`Style`] as a `.dtstyle` XML file that darktable (and
/// [`parse_style`]) can import back directly.
pub fn format_style(style: &Style) -> String {
    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<darktable_style version=\"1.0\">\n  <info>\n",
    );
    let _ = writeln!(out, "    <name>{}</name>", escaped_text(&style.name));
    let _ = writeln!(
        out,
        "    <description>{}</description>",
        escaped_text(&style.description)
    );
    if let Some(iop_list) = style.iop_list.as_deref().filter(|s| !s.trim().is_empty()) {
        let _ = writeln!(out, "    <iop_list>{}</iop_list>", escaped_text(iop_list));
    }
    out.push_str("  </info>\n  <style>\n");
    for (num, item) in style.items.iter().enumerate() {
        out.push_str("    <plugin>\n");
        let _ = writeln!(out, "      <num>{num}</num>");
        let _ = writeln!(out, "      <module>{}</module>", item.module);
        let _ = writeln!(
            out,
            "      <operation>{}</operation>",
            escaped_text(&item.operation)
        );
        let _ = writeln!(
            out,
            "      <op_params>{}</op_params>",
            escaped_text(&item.op_params)
        );
        let _ = writeln!(
            out,
            "      <enabled>{}</enabled>",
            if item.enabled { 1 } else { 0 }
        );
        let _ = writeln!(
            out,
            "      <blendop_params>{}</blendop_params>",
            escaped_text(item.blendop_params.as_deref().unwrap_or(""))
        );
        let _ = writeln!(
            out,
            "      <blendop_version>{}</blendop_version>",
            item.blendop_version
        );
        let _ = writeln!(
            out,
            "      <multi_priority>{}</multi_priority>",
            item.multi_priority
        );
        let _ = writeln!(
            out,
            "      <multi_name>{}</multi_name>",
            escaped_text(&item.multi_name)
        );
        let _ = writeln!(
            out,
            "      <multi_name_hand_edited>{}</multi_name_hand_edited>",
            if item.multi_name_hand_edited { 1 } else { 0 }
        );
        out.push_str("    </plugin>\n");
    }
    out.push_str("  </style>\n</darktable_style>\n");
    out
}

/// Parse a darktable style file (`.dtstyle`).
///
/// darktable's own importer reads `<darktable_style>` with `<info>` (name,
/// description, iop_list) and one `<plugin>` per module under `<style>`
/// (`styles.c`, `dt_styles_import_from_file`). Anything else — an XMP
/// packet, a Lightroom preset, a photo's sidecar — is refused with the
/// reason, as is a style with no name or no modules.
pub fn parse_style(text: &str) -> Result<Style, String> {
    let doc = Document::parse(text).map_err(|e| format!("The style cannot be read: {e}"))?;
    let root = doc.root_element();
    if root.tag_name().name() != "darktable_style" {
        return Err("This is not a darktable style file (.dtstyle)".to_string());
    }
    let info = root
        .children()
        .find(|node| node.is_element() && node.tag_name().name() == "info")
        .ok_or("The style has no name or description")?;
    let name = tidy(&field(info, "name"));
    if name.is_empty() {
        return Err("The style has no name".to_string());
    }
    let description = tidy_description(&field(info, "description"));
    let iop_list = {
        let raw = field(info, "iop_list");
        if raw.is_empty() {
            None
        } else {
            let pairs = iop_pairs(&raw)?;
            if !iop_sane(&pairs) {
                return Err(
                    "The style's module order does not start with rawprepare or end with gamma"
                        .to_string(),
                );
            }
            Some(iop_text(&pairs))
        }
    };
    let mut items: Vec<(i64, StyleItem)> = Vec::new();
    for plugin in root
        .descendants()
        .filter(|node| node.is_element() && node.tag_name().name() == "plugin")
    {
        let operation = field(plugin, "operation");
        if operation.is_empty() {
            return Err("The style has a module with no operation".to_string());
        }
        let num_text = field(plugin, "num");
        let num = if num_text.is_empty() {
            items.len() as i64
        } else {
            number(&num_text, "module number")?
        };
        let blendop = field(plugin, "blendop_params");
        items.push((
            num,
            StyleItem {
                operation,
                module: number(&field(plugin, "module"), "module version").unwrap_or(0),
                op_params: field(plugin, "op_params"),
                enabled: flag(&field(plugin, "enabled"), "enabled")?,
                blendop_version: number(&field(plugin, "blendop_version"), "blend version")
                    .unwrap_or(0),
                blendop_params: Some(blendop).filter(|blend| !blend.is_empty()),
                multi_priority: number(&field(plugin, "multi_priority"), "multi priority")
                    .unwrap_or(0),
                multi_name: field(plugin, "multi_name"),
                multi_name_hand_edited: flag(
                    &field(plugin, "multi_name_hand_edited"),
                    "multi_name_hand_edited",
                )?,
            },
        ));
    }
    if items.is_empty() {
        return Err("The style has no modules".to_string());
    }
    items.sort_by_key(|(num, _)| *num);
    Ok(Style {
        name,
        description,
        iop_list,
        items: items.into_iter().map(|(_, item)| item).collect(),
    })
}

// --- styles in darktable's database -------------------------------------------------

/// Open a darktable database read only: no journal appears or is left, and
/// darktable may hold the database open on the same machine while this
/// reads. A database that is locked or is not one does not open.
fn open_read_only(path: &Path) -> rusqlite::Result<Connection> {
    let conn = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    conn.busy_timeout(std::time::Duration::from_secs(1))?;
    conn.pragma_update(None, "query_only", "ON")?;
    Ok(conn)
}

/// The photographer's own styles from darktable's `data.db` (`styles` and
/// `style_items`), opened read only.
///
/// darktable's factory styles are left out: every name under
/// `_l10n_darktable|` (its camera styles and its examples). Parameters in
/// the database are raw blobs; they go out as plain hex, which darktable's
/// XMP reader accepts exactly as the compressed spelling.
pub fn styles_in(data_db: &Path) -> Result<Vec<Style>, String> {
    let conn = open_read_only(data_db)
        .map_err(|e| format!("The darktable database cannot be read: {e}"))?;
    let mut stmt = conn
        .prepare("SELECT id, name, description, iop_list FROM styles ORDER BY name")
        .map_err(|e| format!("The darktable database cannot be read: {e}"))?;
    let headers = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1).unwrap_or_default(),
                row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                row.get::<_, Option<String>>(3)?,
            ))
        })
        .map_err(|e| format!("The darktable database cannot be read: {e}"))?;
    let mut styles = Vec::new();
    for header in headers {
        let (id, raw_name, description, iop_list) =
            header.map_err(|e| format!("The darktable database cannot be read: {e}"))?;
        if raw_name.starts_with("_l10n_darktable|") {
            continue;
        }
        let mut items_stmt = conn
            .prepare(
                "SELECT module, operation, op_params, enabled, blendop_params, \
                 blendop_version, multi_priority, multi_name, multi_name_hand_edited \
                 FROM style_items WHERE styleid = ?1 ORDER BY num",
            )
            .map_err(|e| format!("The darktable database cannot be read: {e}"))?;
        let rows = items_stmt
            .query_map([id], |row| {
                let params: Option<Vec<u8>> = row.get(2)?;
                let blendop: Option<Vec<u8>> = row.get(4)?;
                Ok(StyleItem {
                    module: row.get::<_, Option<i64>>(0)?.unwrap_or(0),
                    operation: row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                    op_params: params.as_deref().map(hex_of).unwrap_or_default(),
                    enabled: row.get::<_, Option<i64>>(3)?.unwrap_or(0) != 0,
                    blendop_params: blendop
                        .as_deref()
                        .filter(|blend| !blend.is_empty())
                        .map(hex_of),
                    blendop_version: row.get::<_, Option<i64>>(5)?.unwrap_or(0),
                    multi_priority: row.get::<_, Option<i64>>(6)?.unwrap_or(0),
                    multi_name: row.get::<_, Option<String>>(7)?.unwrap_or_default(),
                    multi_name_hand_edited: row.get::<_, Option<i64>>(8)?.unwrap_or(0) != 0,
                })
            })
            .map_err(|e| format!("The darktable database cannot be read: {e}"))?;
        let mut items = Vec::new();
        for item in rows {
            items.push(item.map_err(|e| format!("The darktable database cannot be read: {e}"))?);
        }
        styles.push(Style {
            name: tidy(&raw_name),
            description: tidy_description(&description),
            iop_list: iop_list.filter(|list| !list.trim().is_empty()),
            items,
        });
    }
    Ok(styles)
}

// --- what a sidecar says ------------------------------------------------------------

/// The blocks that hold a packet's properties.
fn descriptions<'a, 'input>(doc: &'a Document<'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    doc.descendants()
        .filter(|node| node.has_tag_name((RDF, "RDF")))
        .flat_map(|rdf| rdf.children())
        .filter(|node| node.has_tag_name((RDF, "Description")))
}

/// A darktable history entry as the sidecar states it.
#[derive(Debug, Clone)]
struct Entry {
    num: i64,
    operation: String,
    module: i64,
    params: String,
    enabled: bool,
    blendop_version: i64,
    blendop_params: Option<String>,
    multi_priority: i64,
    multi_name: String,
    hand_edited: bool,
    /// Where the `<rdf:li>` stands in the file.
    range: Range<usize>,
}

impl Entry {
    /// Whether a style item says the same as this entry, the instance
    /// number and the history number aside.
    fn says(&self, item: &StyleItem) -> bool {
        self.operation == item.operation
            && self.module == item.module
            && self.enabled == item.enabled
            && same_params(&self.params, &item.op_params)
            && self.blendop_version == item.blendop_version
            && same_blendop(&self.blendop_params, &item.blendop_params)
            && self.multi_name == item.multi_name
            && self.hand_edited == item.multi_name_hand_edited
    }
}

/// The `<rdf:Seq>` of darktable's history, and the description holding it.
fn history_seq<'a, 'input>(
    doc: &'a Document<'input>,
) -> Option<(Node<'a, 'input>, Node<'a, 'input>)> {
    let history = doc
        .descendants()
        .find(|node| node.has_tag_name((DT, "history")))?;
    let seq = history
        .children()
        .find(|node| node.has_tag_name((RDF, "Seq")))?;
    let description = doc
        .descendants()
        .filter(|node| {
            node.has_tag_name((RDF, "Description"))
                && node.range().start <= history.range().start
                && history.range().end <= node.range().end
        })
        .min_by_key(|node| node.range().end - node.range().start)
        .unwrap_or_else(|| doc.root_element());
    Some((description, seq))
}

/// The history entries in `seq`, in the order they stand. `Err` when one
/// does not state its operation the way darktable's entries do.
fn entries_of(seq: Node) -> Result<Vec<Entry>, String> {
    let mut out = Vec::new();
    for (at, li) in seq
        .children()
        .filter(|node| node.has_tag_name((RDF, "li")))
        .enumerate()
    {
        let get = |name: &str| li.attribute((DT, name)).map(str::to_string);
        let operation = get("operation").ok_or("A history entry has no operation")?;
        let text = |name: &str| get(name).unwrap_or_default();
        out.push(Entry {
            num: get("num")
                .and_then(|num| num.trim().parse().ok())
                .unwrap_or(at as i64),
            operation,
            module: text("modversion").trim().parse().unwrap_or(0),
            params: text("params"),
            enabled: text("enabled").trim() != "0",
            blendop_version: text("blendop_version").trim().parse().unwrap_or(0),
            blendop_params: get("blendop_params").filter(|params| !params.is_empty()),
            multi_priority: text("multi_priority").trim().parse().unwrap_or(0),
            multi_name: text("multi_name"),
            hand_edited: text("multi_name_hand_edited").trim() == "1",
            range: li.range(),
        });
    }
    Ok(out)
}

/// A darktable attribute's value, from whichever description states it.
fn darktable_attr(doc: &Document, name: &str) -> Option<String> {
    descriptions(doc).find_map(|block| block.attribute((DT, name)).map(str::to_string))
}

/// What a sidecar's hashes say, `basic`, `auto` and `current`. darktable
/// compares the decoded bytes (`dt_history_hash_get_status` in
/// `history.c`): unchanged-from-basic or unchanged-from-auto is untouched,
/// a current hash matching neither is a hand edit.
fn hash_status(basic: Option<&str>, auto: Option<&str>, current: Option<&str>) -> Option<Edited> {
    let current = current?;
    let same = |hash: Option<&str>| match hash {
        Some(hash) => same_params(hash, current),
        None => false,
    };
    if same(basic) || same(auto) {
        Some(Edited::No)
    } else {
        // `basic_hash == current_hash` false, `auto_hash == current_hash`
        // false, and a missing hash counts as not equal there too.
        Some(Edited::Yes)
    }
}

fn edited_in_sidecar(text: &str) -> Edited {
    let Ok(doc) = Document::parse(text) else {
        return Edited::Unknown;
    };
    let version = darktable_attr(&doc, "xmp_version");
    let has_history = doc
        .descendants()
        .any(|node| node.has_tag_name((DT, "history")));
    if version.is_none() && !has_history {
        // A sidecar in no way darktable's: it may sit where darktable would
        // read its own, and nothing in it says whether darktable edited
        // the photo.
        return Edited::Unknown;
    }
    let basic = darktable_attr(&doc, "history_basic_hash");
    let auto = darktable_attr(&doc, "history_auto_hash");
    let current = darktable_attr(&doc, "history_current_hash");
    if let Some(status) = hash_status(basic.as_deref(), auto.as_deref(), current.as_deref()) {
        return status;
    }
    let Some((_, seq)) = history_seq(&doc) else {
        // darktable's own properties but no history at all: nothing was
        // done to the photo beyond what those properties record.
        return Edited::No;
    };
    let Ok(entries) = entries_of(seq) else {
        return Edited::Unknown;
    };
    let end = darktable_attr(&doc, "history_end")
        .and_then(|end| end.trim().parse::<i64>().ok())
        .unwrap_or(entries.len() as i64);
    let altered = entries.iter().any(|entry| {
        entry.enabled && entry.num < end && !AUTOMATIC.contains(&entry.operation.as_str())
    });
    if !altered {
        return Edited::No;
    }
    // Entries an auto preset switched on look exactly like hand edits in
    // the list, so with `auto_presets_applied` set the entry scan alone
    // cannot tell; the hashes darktable writes with them can, and they are
    // absent here.
    if darktable_attr(&doc, "auto_presets_applied").as_deref() == Some("1") {
        return Edited::Unknown;
    }
    Edited::Yes
}

/// How a library folder stands to this photo's folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FolderMatch {
    /// The same folder, however written.
    Same,
    /// Plausibly the same folder under another drive letter: it cannot be
    /// told from this photo, nor told apart from it.
    Alias,
    /// A clearly different folder: that row is another photo.
    Different,
}

fn normalize_folder(folder: &str) -> String {
    let mut folder = folder.replace('\\', "/");
    // The long-path spellings Windows hands out (`\\?\C:\…`, `\\?\UNC\s\…`).
    if let Some(rest) = folder.strip_prefix("//?/UNC/") {
        folder = format!("//{rest}");
    } else if let Some(rest) = folder.strip_prefix("//?/") {
        folder = rest.to_string();
    }
    while folder.len() > 1 && folder.ends_with('/') {
        folder.pop();
    }
    folder
}

fn strip_drive(folder: &str) -> &str {
    let bytes = folder.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        &folder[2..]
    } else {
        folder
    }
}

fn folder_match(db_folder: &str, parent: &Path) -> FolderMatch {
    let want = normalize_folder(&parent.to_string_lossy());
    let have = normalize_folder(db_folder);
    if have == want || have.to_lowercase() == want.to_lowercase() {
        return FolderMatch::Same;
    }
    if let (Ok(have), Ok(want)) = (std::fs::canonicalize(&have), std::fs::canonicalize(parent)) {
        if have == want {
            return FolderMatch::Same;
        }
    }
    if strip_drive(&have).to_lowercase() == strip_drive(&want).to_lowercase() {
        return FolderMatch::Alias;
    }
    FolderMatch::Different
}

/// `Yes` if either says so, else `Unknown` if either does, else `No`.
fn combine(one: Edited, other: Edited) -> Edited {
    if one == Edited::Yes || other == Edited::Yes {
        Edited::Yes
    } else if one == Edited::Unknown || other == Edited::Unknown {
        Edited::Unknown
    } else {
        Edited::No
    }
}

fn edited_in_library(image: &Path, library_db: &Path) -> Edited {
    let Ok(conn) = open_read_only(library_db) else {
        return Edited::Unknown;
    };
    let basename = image
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = image.parent().unwrap_or_else(|| Path::new(""));
    let mut stmt = match conn.prepare(
        "SELECT i.id, i.history_end, f.folder FROM images i \
         JOIN film_rolls f ON f.id = i.film_id WHERE i.filename = ?1",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Edited::Unknown,
    };
    let rows = stmt.query_map([&basename], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, Option<i64>>(1)?,
            row.get::<_, Option<String>>(2)?.unwrap_or_default(),
        ))
    });
    let Ok(rows) = rows else {
        return Edited::Unknown;
    };
    let mut found: Vec<(i64, Option<i64>, String)> = Vec::new();
    for row in rows {
        match row {
            Ok(row) => found.push(row),
            Err(_) => return Edited::Unknown,
        }
    }
    // darktable has never seen this photo: Conrod usually meets photos
    // first, and an unseen photo is an untouched one.
    if found.is_empty() {
        return Edited::No;
    }
    // The library names photos by file name within their folder, and file
    // names repeat from folder to folder (cameras restart their numbering):
    // only rows in this photo's folder are this photo. Several versions of
    // it may stand there; it is edited if any of them is.
    let mut verdict = Edited::No;
    let mut matched = false;
    let mut alias = false;
    for (id, history_end, folder) in &found {
        match folder_match(folder, parent) {
            FolderMatch::Same => {
                matched = true;
                verdict = combine(verdict, library_verdict(&conn, *id, *history_end));
            }
            FolderMatch::Alias => alias = true,
            FolderMatch::Different => {}
        }
    }
    if matched {
        verdict
    } else if alias {
        Edited::Unknown
    } else {
        Edited::No
    }
}

fn library_verdict(conn: &Connection, id: i64, history_end: Option<i64>) -> Edited {
    let mut hash_stmt = match conn
        .prepare("SELECT basic_hash, auto_hash, current_hash FROM history_hash WHERE imgid = ?1")
    {
        Ok(stmt) => stmt,
        Err(_) => return Edited::Unknown,
    };
    let hashes = hash_stmt.query_row([id], |row| {
        Ok((
            row.get::<_, Option<Vec<u8>>>(0)?,
            row.get::<_, Option<Vec<u8>>>(1)?,
            row.get::<_, Option<Vec<u8>>>(2)?,
        ))
    });
    if let Ok((basic, auto, Some(current))) = hashes {
        let same = |hash: &Option<Vec<u8>>| hash.as_ref() == Some(&current);
        return if same(&basic) || same(&auto) {
            Edited::No
        } else {
            Edited::Yes
        };
    }
    let end = history_end.unwrap_or(0);
    let mut stmt = match conn.prepare(
        "SELECT 1 FROM history WHERE imgid = ?1 AND num < ?2 AND enabled = 1 \
         AND operation NOT IN ('flip', 'dither', 'highlights', 'rawprepare', \
         'colorin', 'colorout', 'gamma', 'demosaic', 'temperature') LIMIT 1",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return Edited::Unknown,
    };
    match stmt.exists(rusqlite::params![id, end]) {
        Ok(true) => Edited::Yes,
        Ok(false) => Edited::No,
        Err(_) => Edited::Unknown,
    }
}

/// Whether darktable's library holds this photo at all — a row for its
/// file name in its folder (versions and drive-letter aliases counted),
/// whatever state that row is in. Read only, like [`edited`]; a database
/// that cannot be read holds no photo we can name.
pub fn in_library(image: &Path, library_db: &Path) -> bool {
    let Ok(conn) = open_read_only(library_db) else {
        return false;
    };
    let basename = image
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parent = image.parent().unwrap_or_else(|| Path::new(""));
    let mut stmt = match conn.prepare(
        "SELECT f.folder FROM images i JOIN film_rolls f ON f.id = i.film_id \
         WHERE i.filename = ?1",
    ) {
        Ok(stmt) => stmt,
        Err(_) => return false,
    };
    let Ok(rows) = stmt.query_map([&basename], |row| row.get::<_, Option<String>>(0)) else {
        return false;
    };
    let folders: Vec<String> = rows.filter_map(Result::ok).flatten().collect();
    folders
        .iter()
        .any(|folder| folder_match(folder, parent) != FolderMatch::Different)
}

/// Whether darktable has edited `image` beyond its automatic modules.
///
/// Both places darktable keeps an edit are asked when both are given, and
/// the answers combine: `Yes` if either says yes, else `Unknown` if either
/// is unknown, else `No`. Neither outranks the other — darktable can be set
/// to write sidecars only on import, leaving its library newer than the
/// file beside the photo, which alone would say less.
///
/// The sidecar's history hashes say untouched-from-basic or
/// untouched-from-auto plainly (`dt_history_hash_get_status`), and without
/// hashes the enabled entries in force are scanned the way
/// `_image_altered_deprecated` in `exif.cc` scans them.
/// `auto_presets_applied` with no hashes leaves the scan unable to tell an
/// automatic preset from a hand edit, which is `Unknown`, as is anything
/// unreadable or locked. The library (`library.db`, opened read only) is
/// asked the same way, by folder as well as file name; a photo that is not
/// in it, and a library file that is not there, both say `No` — Conrod
/// usually meets photos before darktable does.
pub fn edited(image: &Path, library_db: Option<&Path>) -> Edited {
    let sidecar = sidecar_for(image);
    let mut verdict = match std::fs::read(&sidecar) {
        Ok(bytes) => match Encoding::decode(&bytes) {
            Some((text, _)) => edited_in_sidecar(&text),
            None => Edited::Unknown,
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => Edited::No,
        Err(_) => Edited::Unknown,
    };
    if let Some(db) = library_db {
        let library = match std::fs::symlink_metadata(db) {
            Ok(_) => edited_in_library(image, db),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Edited::No,
            Err(_) => Edited::Unknown,
        };
        verdict = combine(verdict, library);
    }
    verdict
}

// --- splicing a sidecar --------------------------------------------------------------

/// `range` with the white space before it, so that what is cut out leaves no
/// gap behind (as in `xmp.rs`).
fn with_gap(text: &str, range: Range<usize>) -> Range<usize> {
    let kept = text[..range.start].trim_end().len();
    kept..range.end
}

/// The start tag of the element that begins `source`, without its closing
/// `>` or `/>`.
fn start_tag(source: &str) -> &str {
    let mut quote = None;
    for (at, character) in source.char_indices() {
        match (quote, character) {
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if open == character => quote = None,
            (None, '>') => return source[..at].trim_end_matches('/').trim_end(),
            _ => {}
        }
    }
    source
}

/// The position just after the `>` of the start tag beginning at `start`.
fn after_start_tag(text: &str, start: usize) -> usize {
    let mut quote = None;
    for (at, character) in text[start..].char_indices() {
        match (quote, character) {
            (None, '"' | '\'') => quote = Some(character),
            (Some(open), _) if open == character => quote = None,
            (None, '>') => return start + at + 1,
            _ => {}
        }
    }
    text.len()
}

/// Apply `cuts` to `text`, refusing two that overlap.
fn splice(text: &str, mut cuts: Vec<(Range<usize>, String)>) -> Result<String, String> {
    cuts.sort_by_key(|(range, _)| (range.start, range.end));
    let returns = text.contains("\r\n");
    let mut out = String::with_capacity(text.len() + 256);
    let mut at = 0;
    for (range, words) in &cuts {
        if range.start < at {
            return Err("The sidecar has two history properties in one place".to_string());
        }
        out.push_str(&text[at..range.start]);
        if returns {
            out.push_str(&words.replace('\n', "\r\n"));
        } else {
            out.push_str(words);
        }
        at = range.end;
    }
    out.push_str(&text[at..]);
    Ok(out)
}

/// One history entry as a `<rdf:li>` in the sidecar, its number and instance
/// already settled.
fn li_text(li_tag: &str, dt: &str, num: i64, item: &StyleItem, priority: i64) -> String {
    format!(
        "<{li_tag} {dt}:num=\"{num}\" {dt}:operation=\"{}\" {dt}:enabled=\"{}\" \
         {dt}:modversion=\"{}\" {dt}:params=\"{}\" {dt}:multi_name=\"{}\" \
         {dt}:multi_name_hand_edited=\"{}\" {dt}:multi_priority=\"{priority}\" \
         {dt}:blendop_version=\"{}\" {dt}:blendop_params=\"{}\"/>",
        escaped_attribute(&item.operation),
        if item.enabled { 1 } else { 0 },
        item.module,
        escaped_attribute(&item.op_params),
        escaped_attribute(&item.multi_name),
        if item.multi_name_hand_edited { 1 } else { 0 },
        item.blendop_version,
        escaped_attribute(item.blendop_params.as_deref().unwrap_or("")),
    )
}

/// A darktable attribute of `node` with its place in the file, for the
/// attributes that are to be cut out or rewritten.
fn dt_attribute<'a, 'input>(
    node: Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Attribute<'a, 'input>> {
    node.attributes()
        .find(|attribute| attribute.namespace() == Some(DT) && attribute.name() == name)
}

/// Where each style item lands among its module's instances, the merge
/// darktable's style application makes (`_ioppr_update_for_entries` with
/// append off, and `dt_history_merge_module_into_history`): an item takes
/// the place of the instance in its position, except that an item carrying
/// a name no existing instance of its module carries becomes a new instance
/// instead — the existing one stands, and both run. Instances are counted
/// over the modules themselves, so an operation with no entry in the
/// history still has its first instance to take the place of.
fn priorities(kept: &[Entry], style: &Style) -> Vec<i64> {
    struct Op {
        /// Instance numbers there are, in the order they stand.
        have: Vec<i64>,
        /// Names of the instances there are, beside `have`.
        names: Vec<String>,
        used: HashSet<i64>,
        /// How many items of this operation have taken a place so far.
        cursor: usize,
        /// Next fresh instance number.
        fresh: i64,
    }
    let mut ops: HashMap<String, Op> = HashMap::new();
    for entry in kept {
        let op = ops.entry(entry.operation.clone()).or_insert_with(|| Op {
            have: Vec::new(),
            names: Vec::new(),
            used: HashSet::new(),
            cursor: 0,
            fresh: 0,
        });
        if !op.have.contains(&entry.multi_priority) {
            op.have.push(entry.multi_priority);
            op.names.push(entry.multi_name.clone());
        }
    }
    for op in ops.values_mut() {
        if op.have.is_empty() {
            op.have.push(0);
            op.names.push(String::new());
        }
        op.fresh = op.have.iter().max().copied().unwrap_or(0) + 1;
    }
    let mut assigned = Vec::with_capacity(style.items.len());
    for item in &style.items {
        let op = ops.entry(item.operation.clone()).or_insert_with(|| Op {
            have: vec![0],
            names: vec![String::new()],
            used: HashSet::new(),
            cursor: 0,
            fresh: 1,
        });
        // darktable drops an instance's name unless it is numbered or the
        // name was edited by hand (`_styles_apply_to_image_ext`).
        let named =
            !item.multi_name.is_empty() && (item.multi_priority > 0 || item.multi_name_hand_edited);
        let same_name = named.then(|| {
            op.names
                .iter()
                .zip(op.have.iter())
                .find(|(name, have)| **name == item.multi_name && !op.used.contains(have))
                .map(|(_, have)| *have)
        });
        let priority = match same_name {
            Some(Some(have)) => have,
            Some(None) => {
                let fresh = op.fresh;
                op.fresh += 1;
                fresh
            }
            None => {
                let place = op.have.get(op.cursor).copied();
                op.cursor += 1;
                match place {
                    Some(have) if !op.used.contains(&have) => have,
                    _ => {
                        let fresh = op.fresh;
                        op.fresh += 1;
                        fresh
                    }
                }
            }
        };
        op.used.insert(priority);
        assigned.push(priority);
    }
    assigned
}

/// The module order the appended sidecar is to state: the style's own when
/// it has one (its instance numbers remapped to where its items landed),
/// else the sidecar's own, else none — with every instance the history now
/// holds present in it, inserted after its fellows of the same module.
/// Entries for instances the history does not hold stay: darktable's lists
/// name every module there is, used or not.
fn merged_iop_order(
    style: &Style,
    assigned: &[i64],
    existing: Option<&[(String, i64)]>,
    final_entries: &[(String, i64)],
) -> Result<Option<Vec<(String, i64)>>, String> {
    let mut list: Vec<(String, i64)> = match &style.iop_list {
        Some(text) => {
            let pairs = iop_pairs(text)?;
            if !iop_sane(&pairs) {
                return Err(
                    "The style's module order does not start with rawprepare or end with gamma"
                        .to_string(),
                );
            }
            let remap: HashMap<(String, i64), i64> = style
                .items
                .iter()
                .zip(assigned)
                .map(|(item, priority)| ((item.operation.clone(), item.multi_priority), *priority))
                .collect();
            pairs
                .into_iter()
                .map(|(op, instance)| {
                    let instance = remap
                        .get(&(op.clone(), instance))
                        .copied()
                        .unwrap_or(instance);
                    (op, instance)
                })
                .collect()
        }
        None => match existing {
            Some(pairs) => pairs.to_vec(),
            None => return Ok(None),
        },
    };
    for needed in final_entries {
        if list.contains(needed) {
            continue;
        }
        let after = list.iter().rposition(|(op, _)| op == &needed.0);
        let at = match after {
            Some(at) => at + 1,
            None if list.last().is_some_and(|(op, _)| op == "gamma") => list.len() - 1,
            None => list.len(),
        };
        list.insert(at, needed.clone());
    }
    Ok(Some(list))
}

/// Whether the tail of the history in force (`kept`) is this very style.
fn tail_is_style(kept: &[&Entry], items: &[StyleItem]) -> bool {
    let tail = kept.len().saturating_sub(items.len());
    kept.len() >= items.len()
        && kept[tail..]
            .iter()
            .zip(items)
            .all(|(entry, item)| entry.says(item))
}

/// Whether `style` is already the last thing applied to `image`: its
/// sidecar's history in force ends with this style. Read only; anything
/// unreadable or unclear is `false`.
pub fn already_applied(image: &Path, style: &Style) -> bool {
    let Ok(bytes) = std::fs::read(sidecar_for(image)) else {
        return false;
    };
    let Some((text, _)) = Encoding::decode(&bytes) else {
        return false;
    };
    let Ok(doc) = Document::parse(&text) else {
        return false;
    };
    let valid = darktable_attr(&doc, "xmp_version")
        .and_then(|version| version.trim().parse::<i64>().ok())
        .is_some_and(|version| (2..=5).contains(&version));
    if !valid {
        return false;
    }
    let Some((_, seq)) = history_seq(&doc) else {
        return false;
    };
    let Ok(entries) = entries_of(seq) else {
        return false;
    };
    let end = darktable_attr(&doc, "history_end")
        .and_then(|end| end.trim().parse::<i64>().ok())
        .unwrap_or(entries.len() as i64);
    let kept: Vec<&Entry> = entries.iter().filter(|entry| entry.num < end).collect();
    tail_is_style(&kept, &style.items)
}

/// `text` — a darktable sidecar — with `style` appended on top of the
/// history in force, and nothing else changed. `None` when the style is
/// already the last thing in the history.
fn appended(text: &str, style: &Style) -> Result<Option<String>, String> {
    let doc = Document::parse(text).map_err(|e| format!("The sidecar cannot be read: {e}"))?;
    let version = darktable_attr(&doc, "xmp_version")
        .ok_or("The sidecar has no darktable version to append to")?
        .trim()
        .parse::<i64>()
        .map_err(|_| "The sidecar's darktable version cannot be read".to_string())?;
    if !(2..=5).contains(&version) {
        return Err(format!(
            "The sidecar's darktable history is schema version {version}, which this does not write"
        ));
    }
    let (description, seq) =
        history_seq(&doc).ok_or("The sidecar has no place for darktable's history")?;
    let entries = entries_of(seq)?;
    let end = darktable_attr(&doc, "history_end")
        .and_then(|end| end.trim().parse::<i64>().ok())
        .unwrap_or(entries.len() as i64);
    let kept: Vec<&Entry> = entries.iter().filter(|entry| entry.num < end).collect();

    // Already the last thing applied: the tail of the history in force is
    // this very style, so there is nothing to add.
    if tail_is_style(&kept, &style.items) {
        return Ok(None);
    }

    let kept_owned: Vec<Entry> = kept.iter().map(|entry| (*entry).clone()).collect();
    let assigned = priorities(&kept_owned, style);
    let start = kept
        .iter()
        .map(|entry| entry.num)
        .max()
        .map_or(0, |num| num + 1);
    let new_end = start + style.items.len() as i64;

    let dt = description
        .lookup_prefix(DT)
        .unwrap_or("darktable")
        .to_string();
    let rdf = seq.lookup_prefix(RDF).unwrap_or("rdf").to_string();
    let li_tag = {
        let head = kept
            .last()
            .map(|entry| &text[entry.range.clone()])
            .unwrap_or("");
        let tag: String = head
            .trim_start()
            .strip_prefix('<')
            .unwrap_or_default()
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '>')
            .collect();
        if tag.ends_with(":li") && tag.len() > 3 {
            tag
        } else {
            format!("{rdf}:li")
        }
    };
    let fresh: String = style
        .items
        .iter()
        .zip(&assigned)
        .enumerate()
        .map(|(at, (item, priority))| li_text(&li_tag, &dt, start + at as i64, item, *priority))
        .collect();

    let mut cuts: Vec<(Range<usize>, String)> = Vec::new();
    // Undone steps go.
    for entry in entries.iter().filter(|entry| entry.num >= end) {
        cuts.push((with_gap(text, entry.range.clone()), String::new()));
    }
    // The style lands where the history in force ends.
    let seq_source = &text[seq.range()];
    if seq_source.ends_with("/>") && kept.is_empty() {
        let head = start_tag(seq_source);
        let tag: String = head[1..]
            .chars()
            .take_while(|c| !c.is_whitespace())
            .collect();
        cuts.push((seq.range(), format!("{head}>{fresh}</{tag}>")));
    } else {
        let at = kept.last().map_or_else(
            || after_start_tag(text, seq.range().start),
            |entry| entry.range.end,
        );
        cuts.push((at..at, fresh));
    }

    // The history properties on the description that holds the history:
    // the new end, no stale hashes, and the merged module order.
    let final_entries: Vec<(String, i64)> = kept
        .iter()
        .map(|entry| (entry.operation.clone(), entry.multi_priority))
        .chain(
            style
                .items
                .iter()
                .zip(&assigned)
                .map(|(item, priority)| (item.operation.clone(), *priority)),
        )
        .collect();
    let existing_list = match darktable_attr(&doc, "iop_order_list") {
        Some(raw) => match iop_pairs(&raw) {
            Ok(pairs) if iop_sane(&pairs) => Some(pairs),
            Ok(_) => None,
            Err(e) => return Err(e),
        },
        None => None,
    };
    let merged = merged_iop_order(style, &assigned, existing_list.as_deref(), &final_entries)?;

    let source = &text[description.range()];
    let head = start_tag(source);
    let opened = description.range().start + head.len();
    let mut inserts = String::new();
    let set_attr =
        |cuts: &mut Vec<(Range<usize>, String)>, name: &str, value: &str, inserts: &mut String| {
            match dt_attribute(description, name) {
                Some(attribute) => cuts.push((attribute.range_value(), escaped_attribute(value))),
                None => {
                    let _ = write!(inserts, " {dt}:{name}=\"{}\"", escaped_attribute(value));
                }
            }
        };
    set_attr(&mut cuts, "history_end", &new_end.to_string(), &mut inserts);
    if let Some(list) = &merged {
        let text_list = iop_text(list);
        let changed = existing_list.as_ref() != Some(list);
        if changed {
            set_attr(&mut cuts, "iop_order_list", &text_list, &mut inserts);
            if description.attribute((DT, "iop_order_version")).is_none() {
                let _ = write!(inserts, " {dt}:iop_order_version=\"0\"");
            }
        }
    }
    for hash in [
        "history_basic_hash",
        "history_auto_hash",
        "history_current_hash",
    ] {
        if let Some(attribute) = dt_attribute(description, hash) {
            cuts.push((with_gap(text, attribute.range()), String::new()));
        }
    }
    if !inserts.is_empty() {
        cuts.push((opened..opened, inserts));
    }
    // Those same properties stated on other descriptions (a packet split
    // by another writer) go, so the history has one voice.
    for block in descriptions(&doc) {
        if block.range() == description.range() {
            continue;
        }
        for name in [
            "history_end",
            "history_basic_hash",
            "history_auto_hash",
            "history_current_hash",
        ] {
            if let Some(attribute) = dt_attribute(block, name) {
                cuts.push((with_gap(text, attribute.range()), String::new()));
            }
        }
        if merged.is_some() && existing_list.as_ref() != merged.as_ref() {
            for name in ["iop_order_list", "iop_order_version"] {
                if let Some(attribute) = dt_attribute(block, name) {
                    cuts.push((with_gap(text, attribute.range()), String::new()));
                }
            }
        }
    }

    let out = splice(text, cuts)?;
    // Read it back: the history in force plus the style, nothing else moved.
    let doc = Document::parse(&out).map_err(|e| format!("The sidecar cannot be read: {e}"))?;
    let (_, seq) = history_seq(&doc).ok_or("The sidecar lost its history")?;
    let entries = entries_of(seq)?;
    let wanted: Vec<Entry> = kept_owned
        .iter()
        .cloned()
        .chain(
            style
                .items
                .iter()
                .zip(&assigned)
                .enumerate()
                .map(|(at, (item, priority))| {
                    let _ = priority;
                    Entry {
                        num: start + at as i64,
                        operation: item.operation.clone(),
                        module: item.module,
                        params: item.op_params.clone(),
                        enabled: item.enabled,
                        blendop_version: item.blendop_version,
                        blendop_params: item.blendop_params.clone(),
                        multi_priority: item.multi_priority,
                        multi_name: item.multi_name.clone(),
                        hand_edited: item.multi_name_hand_edited,
                        range: 0..0,
                    }
                }),
        )
        .collect();
    if entries.len() != wanted.len()
        || entries.iter().zip(&wanted).any(|(got, want)| {
            got.operation != want.operation
                || got.module != want.module
                || got.enabled != want.enabled
                || !same_params(&got.params, &want.params)
                || got.blendop_version != want.blendop_version
                || !same_blendop(&got.blendop_params, &want.blendop_params)
                || got.multi_name != want.multi_name
                || got.hand_edited != want.hand_edited
                || got.num != want.num
        })
    {
        return Err("The sidecar would not say what it should".to_string());
    }
    Ok(Some(out))
}

// --- a new sidecar --------------------------------------------------------------------

/// What a new sidecar carries from where the words already are: the
/// Lightroom-named sidecar, or a JPEG's embedded packet.
struct Carry {
    rating: Option<String>,
    label: Option<String>,
    keywords: Option<Vec<String>>,
    paths: Option<Vec<String>>,
}

fn carry_from(image: &Path) -> Result<Carry, String> {
    let lightroom = crate::writer::sidecar_for(image);
    if lightroom.exists() {
        let bytes = std::fs::read(&lightroom)
            .map_err(|e| format!("{} cannot be read: {e}", lightroom.display()))?;
        let (text, _) = Encoding::decode(&bytes)
            .ok_or_else(|| format!("{} cannot be read", lightroom.display()))?;
        let packet = crate::xmp::read(&text)?;
        return Ok(Carry {
            rating: packet.rating,
            label: packet.label,
            keywords: packet.keywords,
            paths: packet.paths,
        });
    }
    let is_jpeg = image
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| crate::writer::JPEG_SUFFIXES.contains(&e.to_lowercase().as_str()));
    if is_jpeg {
        if let Some(text) = crate::raw::embedded_xmp_text(image) {
            let packet = crate::xmp::read(&text)?;
            return Ok(Carry {
                rating: packet.rating,
                label: packet.label,
                keywords: packet.keywords,
                paths: packet.paths,
            });
        }
    }
    Ok(Carry {
        rating: None,
        label: None,
        keywords: None,
        paths: None,
    })
}

/// The colour label as darktable writes it (`darktable:colorlabels`
/// numbers, `exif.cc`'s `_exif_decode_xmp_data` in reverse), or `None` when
/// the label is no colour darktable knows — that one travels as the word
/// itself, in `xmp:Label`, where darktable passes it by but nothing is lost.
fn colour_label(label: &str) -> Option<i64> {
    match label {
        "Red" | "red" => Some(0),
        "Yellow" | "yellow" => Some(1),
        "Green" | "green" => Some(2),
        "Blue" | "blue" => Some(3),
        "Purple" | "purple" => Some(4),
        _ => None,
    }
}

/// A sidecar from scratch, as darktable writes one for a photo whose only
/// history is this style — plus what it carried over.
fn fresh_sidecar(style: &Style, carry: &Carry) -> String {
    let rating = carry.rating.as_ref().and_then(|rating| {
        let rating = rating.trim();
        rating
            .parse::<i64>()
            .ok()
            .filter(|stars| (-1..=5).contains(stars))
            .map(|stars| stars.to_string())
    });
    let label_number = carry
        .label
        .as_ref()
        .and_then(|label| colour_label(label.trim()));
    let label_word = match (&carry.label, label_number) {
        (Some(label), None) if !label.trim().is_empty() => Some(label.trim().to_string()),
        _ => None,
    };
    let keywords: Vec<&String> = carry
        .keywords
        .as_ref()
        .map(|words| words.iter().filter(|word| !word.is_empty()).collect())
        .unwrap_or_default();
    let paths: Vec<&String> = carry
        .paths
        .as_ref()
        .map(|words| words.iter().filter(|word| !word.is_empty()).collect())
        .unwrap_or_default();

    let mut out = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n  \
         <rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\"",
    );
    if rating.is_some() || label_word.is_some() {
        out.push_str(" xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\"");
    }
    if !keywords.is_empty() {
        out.push_str(" xmlns:dc=\"http://purl.org/dc/elements/1.1/\"");
    }
    if !paths.is_empty() {
        out.push_str(" xmlns:lr=\"http://ns.adobe.com/lightroom/1.0/\"");
    }
    out.push_str(&format!(
        " darktable:xmp_version=\"5\" darktable:raw_params=\"0\" \
         darktable:auto_presets_applied=\"0\" darktable:history_end=\"{}\"",
        style.items.len()
    ));
    if let Some(list) = &style.iop_list {
        let _ = write!(
            out,
            " darktable:iop_order_version=\"0\" darktable:iop_order_list=\"{}\"",
            escaped_attribute(list)
        );
    }
    if let Some(rating) = &rating {
        let _ = write!(out, " xmp:Rating=\"{rating}\"");
    }
    if let Some(word) = &label_word {
        let _ = write!(out, " xmp:Label=\"{}\"", escaped_attribute(word));
    }
    out.push_str(">\n");
    let bag = |out: &mut String, tag: &str, words: &[&String]| {
        if words.is_empty() {
            return;
        }
        let _ = writeln!(out, "   <{tag}><rdf:Bag>");
        for word in words {
            let _ = writeln!(out, "    <rdf:li>{}</rdf:li>", escaped_text(word));
        }
        let _ = writeln!(out, "   </rdf:Bag></{tag}>");
    };
    bag(&mut out, "dc:subject", &keywords);
    bag(&mut out, "lr:hierarchicalSubject", &paths);
    if let Some(number) = label_number {
        let _ = writeln!(
            out,
            "   <darktable:colorlabels><rdf:Seq><rdf:li>{number}</rdf:li></rdf:Seq></darktable:colorlabels>"
        );
    }
    let rows: String = style
        .items
        .iter()
        .enumerate()
        .map(|(at, item)| {
            format!(
                "    {}\n",
                li_text("rdf:li", "darktable", at as i64, item, item.multi_priority)
            )
        })
        .collect();
    out.push_str(&format!(
        "   <darktable:history><rdf:Seq>\n{rows}   </rdf:Seq></darktable:history>\n  \
         </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n"
    ));
    out
}

// --- writing --------------------------------------------------------------------------

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

fn temp_beside(path: &Path) -> PathBuf {
    beside_named(path, "conrod-tmp")
}

/// The name a replaced file is moved aside to, beside itself.
fn aside_beside(path: &Path) -> PathBuf {
    beside_named(path, "conrod-bak")
}

fn beside_named(path: &Path, kind: &str) -> PathBuf {
    let at = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut name = path
        .file_name()
        .map(|name| name.to_os_string())
        .unwrap_or_default();
    name.push(format!(".{kind}-{}-{at}", std::process::id()));
    path.with_file_name(name)
}

/// Put `bytes` in the place of `path` in one step — a temp file in the same
/// folder, then a rename — so nobody ever finds half a file and a failure
/// leaves the original intact. The original's permissions go with it, and
/// a read-only original is refused before anything is written. Only a
/// filesystem that will not rename onto an existing file (some network
/// drives) gets the old file moved aside first and put back if the new one
/// cannot follow.
fn swap_in(path: &Path, bytes: &[u8]) -> Result<(), String> {
    swap_in_impl(path, bytes, &|from, to| std::fs::rename(from, to))
}

fn swap_in_impl(
    path: &Path,
    bytes: &[u8],
    rename: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<(), String> {
    // A write-protected file is never replaced, not even by moving it
    // aside (which would succeed where writing it would not, on Windows).
    if let Ok(meta) = std::fs::metadata(path) {
        if meta.permissions().readonly() {
            return Err(format!(
                "{} cannot be written: permission denied",
                path.display()
            ));
        }
    }
    let temporary = temp_beside(path);
    let written = (|| -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        if let Ok(meta) = std::fs::metadata(path) {
            let _ = std::fs::set_permissions(&temporary, meta.permissions());
        }
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("{} cannot be written: {e}", path.display()));
    }
    let cleanup = |result: io::Result<()>| -> Result<(), String> {
        let _ = std::fs::remove_file(&temporary);
        result.map_err(|e| format!("{} cannot be written: {e}", path.display()))
    };
    match rename(&temporary, path) {
        Ok(()) => Ok(()),
        // Only a drive that will not replace an existing file goes the
        // way round; any other failure is reported as it is.
        Err(first) if first.kind() == io::ErrorKind::AlreadyExists => {
            if !path.exists() {
                let _ = std::fs::remove_file(&temporary);
                return Err(format!("{} cannot be written: {first}", path.display()));
            }
            let aside = aside_beside(path);
            if let Err(e) = rename(path, &aside) {
                let _ = std::fs::remove_file(&temporary);
                return Err(format!("{} cannot be written: {e}", path.display()));
            }
            match rename(&temporary, path) {
                Ok(()) => {
                    let _ = std::fs::remove_file(&aside);
                    Ok(())
                }
                Err(e) => {
                    let _ = std::fs::remove_file(&temporary);
                    match rename(&aside, path) {
                        Ok(()) => Err(format!("{} cannot be written: {e}", path.display())),
                        Err(_) => Err(format!(
                            "{} cannot be written: {e} (the old file is at {})",
                            path.display(),
                            aside.display()
                        )),
                    }
                }
            }
        }
        Err(e) => cleanup(Err(e)),
    }
}

/// Apply `style` to `image` by writing darktable's sidecar beside it.
///
/// With no sidecar there, one is created holding just the style (and the
/// rating, colour label and keywords carried over, see the module docs).
/// With one, the style is appended on top of the history in force as
/// described above, and every other byte of meaning stands. A style already
/// the last thing applied is [`Applied::Unchanged`] and nothing is written.
/// A sidecar that is a symbolic link is refused outright rather than
/// followed or replaced: `writer.rs` writes through a link on purpose for
/// its own files, but darktable's file is another program's, and silently
/// doing either here could take the link or its target unawares. Versioned
/// duplicates (`IMG_1_01.CR3.xmp`) are never touched.
pub fn apply_style(image: &Path, style: &Style) -> Result<Applied, String> {
    if style.items.is_empty() {
        return Err("The style has no modules".to_string());
    }
    if !image.exists() {
        return Err("The photo is not there".to_string());
    }
    let sidecar = sidecar_for(image);
    if let Ok(meta) = std::fs::symlink_metadata(&sidecar) {
        if meta.file_type().is_symlink() {
            return Err(format!(
                "{} is a symbolic link, so it is left alone",
                sidecar.display()
            ));
        }
    }
    if sidecar.exists() {
        return apply_to_existing(style, &sidecar);
    }
    let carry = carry_from(image)?;
    let text = fresh_sidecar(style, &carry);
    // Written to a temp file first and linked into place without
    // overwriting: if darktable makes a sidecar in between, the style goes
    // on top of that one instead.
    match put_new(&sidecar, text.as_bytes())? {
        true => Ok(Applied::Written),
        false => apply_to_existing(style, &sidecar),
    }
}

/// Write `bytes` as a new file at `path`, in one step that never overwrites:
/// a temp file in the same folder is written, synced and closed, then hard
/// linked into place — or, on a filesystem without hard links (exFAT
/// cards, many network drives), created in place with `create_new` and
/// removed closed-first if that write fails. `Ok(true)` when the file was
/// made; `Ok(false)` when one appeared meanwhile and stands untouched. A
/// failure leaves nothing behind — least of all a half-written file at
/// `path`, which removing an open file (as a direct create-and-clean-up
/// would) cannot guarantee on Windows.
fn put_new(path: &Path, bytes: &[u8]) -> Result<bool, String> {
    put_new_impl(path, bytes, &|from, to| std::fs::hard_link(from, to))
}

fn put_new_impl(
    path: &Path,
    bytes: &[u8],
    link: &dyn Fn(&Path, &Path) -> io::Result<()>,
) -> Result<bool, String> {
    let temporary = temp_beside(path);
    let written = (|| -> io::Result<()> {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&temporary);
        return Err(format!("{} cannot be written: {e}", path.display()));
    }
    let made = match link(&temporary, path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        // No hard links on this filesystem (exFAT cards, many network
        // drives): create the file itself instead, still never
        // overwriting, and on failure close it first and only then
        // remove what was just made.
        Err(_) => match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
        {
            Ok(mut file) => {
                let put = file.write_all(bytes).and_then(|()| file.sync_all());
                drop(file);
                match put {
                    Ok(()) => Ok(true),
                    Err(e) => {
                        let _ = std::fs::remove_file(path);
                        Err(e)
                    }
                }
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Ok(false),
            Err(e) => Err(e),
        },
    };
    let _ = std::fs::remove_file(&temporary);
    made.map_err(|e| format!("{} cannot be written: {e}", path.display()))
}

/// A photo's marks as [`carry_marks`] carries them: the rating, the colour
/// label as its word, and the keywords with their hierarchical paths.
/// `None` rating or label is no value.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub rating: Option<String>,
    pub label: Option<String>,
    pub keywords: Vec<String>,
    pub paths: Vec<String>,
}

/// What carrying marks into a darktable sidecar came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Carried {
    /// The sidecar now says these marks.
    Written,
    /// A Conrod-made sidecar is there and already says them, or the
    /// sidecar is darktable's own and was left alone.
    Kept,
    /// No darktable sidecar of darktable's own is there to carry into.
    Absent,
}

/// Marks read from darktable's `library.db` for one image row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LibraryMark {
    pub folder: String,
    pub filename: String,
    pub rating: Option<i64>,
    pub rejected: bool,
    pub label: Option<String>,
}

/// Distinct film-roll folders listed in darktable's `library.db`, read-only.
pub fn film_roll_folders(library_db: &Path) -> Result<Vec<String>, String> {
    let conn = open_read_only(library_db)
        .map_err(|e| format!("The darktable library cannot be read: {e}"))?;
    let mut stmt = conn
        .prepare("SELECT DISTINCT folder FROM film_rolls WHERE folder IS NOT NULL AND folder != '' ORDER BY folder")
        .map_err(|e| format!("The darktable library cannot be read: {e}"))?;
    let rows = stmt
        .query_map([], |row| row.get::<_, String>(0))
        .map_err(|e| format!("The darktable library cannot be read: {e}"))?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row.map_err(|e| format!("The darktable library cannot be read: {e}"))?);
    }
    Ok(out)
}

/// Read ratings, rejected flags, and first colour label from darktable's
/// `library.db`, opened read-only.
pub fn marks_in_library(library_db: &Path) -> Result<Vec<LibraryMark>, String> {
    let conn = open_read_only(library_db)
        .map_err(|e| format!("The darktable library cannot be read: {e}"))?;
    let has_flags = conn
        .prepare("PRAGMA table_info(images)")
        .and_then(|mut stmt| {
            let cols = stmt.query_map([], |row| row.get::<_, String>(1))?;
            Ok(cols.flatten().any(|col| col.eq_ignore_ascii_case("flags")))
        })
        .unwrap_or(false);
    let has_labels = conn
        .query_row(
            "SELECT 1 FROM sqlite_master WHERE type='table' AND name='color_labels'",
            [],
            |_| Ok(()),
        )
        .is_ok();
    let sql = if has_flags {
        "SELECT i.id, f.folder, i.filename, i.flags FROM images i \
         JOIN film_rolls f ON f.id = i.film_id ORDER BY i.id"
    } else {
        "SELECT i.id, f.folder, i.filename, 0 FROM images i \
         JOIN film_rolls f ON f.id = i.film_id ORDER BY i.id"
    };
    let mut stmt = conn
        .prepare(sql)
        .map_err(|e| format!("The darktable library cannot be read: {e}"))?;
    let mut label_stmt = if has_labels {
        conn.prepare("SELECT color FROM color_labels WHERE imgid = ?1 ORDER BY color LIMIT 1")
            .ok()
    } else {
        None
    };
    let rows = stmt
        .query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, Option<String>>(1)?.unwrap_or_default(),
                row.get::<_, Option<String>>(2)?.unwrap_or_default(),
                row.get::<_, Option<i64>>(3)?.unwrap_or(0),
            ))
        })
        .map_err(|e| format!("The darktable library cannot be read: {e}"))?;
    let mut out = Vec::new();
    for row in rows {
        let (id, folder, filename, flags) =
            row.map_err(|e| format!("The darktable library cannot be read: {e}"))?;
        let raw_rating = flags & 7;
        // DT_IMAGE_REJECTED is bit 3 (0x8); older schemas also used rating 6.
        let rejected = (flags & 8) != 0 || raw_rating == 6;
        let rating = if rejected {
            None
        } else if (1..=5).contains(&raw_rating) {
            Some(raw_rating)
        } else {
            None
        };
        let label = label_stmt.as_mut().and_then(|s| {
            s.query_row([id], |r| r.get::<_, i64>(0))
                .ok()
                .and_then(|n| match n {
                    0 => Some("red".to_string()),
                    1 => Some("yellow".to_string()),
                    2 => Some("green".to_string()),
                    3 => Some("blue".to_string()),
                    4 => Some("purple".to_string()),
                    _ => None,
                })
        });
        out.push(LibraryMark {
            folder,
            filename,
            rating,
            rejected,
            label,
        });
    }
    Ok(out)
}

/// Read marks from `<image>.xmp` when a darktable sidecar exists.
pub fn read_sidecar_marks(image: &Path) -> Option<Marks> {
    let sidecar = sidecar_for(image);
    let bytes = std::fs::read(sidecar).ok()?;
    let (text, _) = Encoding::decode(&bytes)?;
    marks_of(&text).ok()
}

/// The marks a sidecar packet states.
pub fn marks_of(text: &str) -> Result<Marks, String> {
    let packet = crate::xmp::read(text)?;
    let rating = packet.rating.and_then(|rating| {
        rating
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|stars| (-1..=5).contains(stars))
            .map(|stars| stars.to_string())
    });
    let mut label = packet
        .label
        .filter(|label| !label.trim().is_empty())
        .map(|label| label.trim().to_string());
    if label.is_none() {
        if let Ok(doc) = Document::parse(text) {
            if let Some(element) = doc
                .descendants()
                .find(|node| node.has_tag_name((DT, "colorlabels")))
            {
                let number = element
                    .descendants()
                    .find(|node| node.has_tag_name((RDF, "li")))
                    .map(|li| {
                        li.descendants()
                            .filter(Node::is_text)
                            .filter_map(|text| text.text())
                            .collect::<String>()
                    })
                    .and_then(|text| text.trim().parse::<i64>().ok());
                label = number
                    .and_then(|number| match number {
                        0 => Some("Red"),
                        1 => Some("Yellow"),
                        2 => Some("Green"),
                        3 => Some("Blue"),
                        4 => Some("Purple"),
                        _ => None,
                    })
                    .map(str::to_string);
            }
        }
    }
    Ok(Marks {
        rating,
        label,
        keywords: packet.keywords.unwrap_or_default(),
        paths: packet.paths.unwrap_or_default(),
    })
}

/// The tag of the element beginning `source`, prefix and name.
fn tag_of(source: &str) -> String {
    source
        .trim_start()
        .strip_prefix('<')
        .unwrap_or_default()
        .chars()
        .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
        .collect()
}

/// `text` — a darktable sidecar — saying `marks` for rating, colour label
/// and keywords, as darktable itself writes them, and nothing else changed.
fn carried_text(text: &str, marks: &Marks) -> Result<String, String> {
    const XMP: &str = "http://ns.adobe.com/xap/1.0/";
    const DC: &str = "http://purl.org/dc/elements/1.1/";
    const LR: &str = "http://ns.adobe.com/lightroom/1.0/";
    let doc = Document::parse(text).map_err(|e| format!("The sidecar cannot be read: {e}"))?;
    let target = descriptions(&doc)
        .find(|block| {
            block.attribute((DT, "xmp_version")).is_some()
                || block
                    .descendants()
                    .any(|node| node.has_tag_name((DT, "history")))
        })
        .or_else(|| descriptions(&doc).next())
        .ok_or("The sidecar has no place for marks")?;
    let rdf = target.lookup_prefix(RDF).unwrap_or("rdf").to_string();
    let xmp = target.lookup_prefix(XMP).unwrap_or("xmp").to_string();
    let label_number = marks.label.as_deref().and_then(colour_label);
    let label_word = match &marks.label {
        Some(word) if label_number.is_none() => Some(word.clone()),
        _ => None,
    };

    let elements_with = |namespace: &str, name: &str| -> Vec<Node> {
        doc.descendants()
            .filter(|node| node.has_tag_name((namespace, name)))
            .collect()
    };
    let prefix_of = |nodes: &[Node], namespace: &str, fallback: &str| -> String {
        nodes
            .first()
            .map(|node| tag_of(&text[node.range()]))
            .filter(|tag| tag.contains(':'))
            .map_or_else(
                || {
                    target
                        .lookup_prefix(namespace)
                        .unwrap_or(fallback)
                        .to_string()
                },
                |tag| {
                    tag.rsplit_once(':')
                        .map_or_else(|| fallback.to_string(), |(p, _)| p.to_string())
                },
            )
    };
    let bag = |tag: &str, words: &[String]| -> String {
        let mut out = format!("<{tag}><{rdf}:Bag>");
        for word in words {
            let _ = write!(out, "<{rdf}:li>{}</{rdf}:li>", escaped_text(word));
        }
        let _ = write!(out, "</{rdf}:Bag></{tag}>");
        out
    };
    let subjects = elements_with(DC, "subject");
    let hierarchies = elements_with(LR, "hierarchicalSubject");
    let colour_labels = elements_with(DT, "colorlabels");
    let dc_tag = format!("{}:subject", prefix_of(&subjects, DC, "dc"));
    let lr_tag = format!("{}:hierarchicalSubject", prefix_of(&hierarchies, LR, "lr"));
    let label_tag = format!("{}:colorlabels", prefix_of(&colour_labels, DT, "darktable"));
    let mut elements = String::new();
    if let Some(number) = label_number {
        let _ = write!(
            elements,
            "<{label_tag}><{rdf}:Seq><{rdf}:li>{number}</{rdf}:li></{rdf}:Seq></{label_tag}>"
        );
    }
    if !marks.keywords.is_empty() {
        elements.push_str(&bag(&dc_tag, &marks.keywords));
    }
    if !marks.paths.is_empty() {
        elements.push_str(&bag(&lr_tag, &marks.paths));
    }

    let source = &text[target.range()];
    if source.ends_with("/>") {
        // A description holding nothing, opened up for the marks.
        let head = start_tag(source);
        let tag = tag_of(head);
        let mut inserts = String::new();
        let declare = |inserts: &mut String, prefix: &str, uri: &str, needed: bool| {
            if needed && target.lookup_prefix(uri).is_none() {
                let _ = write!(inserts, " xmlns:{prefix}=\"{uri}\"");
            }
        };
        declare(
            &mut inserts,
            &xmp,
            XMP,
            marks.rating.is_some() || label_word.is_some(),
        );
        declare(&mut inserts, "dc", DC, !marks.keywords.is_empty());
        declare(&mut inserts, "lr", LR, !marks.paths.is_empty());
        if let Some(rating) = &marks.rating {
            let _ = write!(inserts, " {xmp}:Rating=\"{}\"", escaped_attribute(rating));
        }
        if let Some(word) = &label_word {
            let _ = write!(inserts, " {xmp}:Label=\"{}\"", escaped_attribute(word));
        }
        return splice(
            text,
            vec![(
                target.range(),
                format!("{head}{inserts}>{elements}</{tag}>"),
            )],
        );
    }

    let mut cuts: Vec<(Range<usize>, String)> = Vec::new();
    // Rating and label words are stated once, on the target description.
    for block in descriptions(&doc) {
        for attribute in block.attributes().filter(|attribute| {
            attribute.namespace() == Some(XMP)
                && (attribute.name() == "Rating" || attribute.name() == "Label")
        }) {
            cuts.push((with_gap(text, attribute.range()), String::new()));
        }
    }
    for element in subjects.iter().chain(&hierarchies).chain(&colour_labels) {
        cuts.push((with_gap(text, element.range()), String::new()));
    }
    let mut inserts = String::new();
    let declare = |inserts: &mut String, prefix: &str, uri: &str, needed: bool| {
        if needed && target.lookup_prefix(uri).is_none() {
            let _ = write!(inserts, " xmlns:{prefix}=\"{uri}\"");
        }
    };
    declare(
        &mut inserts,
        &xmp,
        XMP,
        marks.rating.is_some() || label_word.is_some(),
    );
    declare(&mut inserts, "dc", DC, !marks.keywords.is_empty());
    declare(&mut inserts, "lr", LR, !marks.paths.is_empty());
    if let Some(rating) = &marks.rating {
        let _ = write!(inserts, " {xmp}:Rating=\"{}\"", escaped_attribute(rating));
    }
    if let Some(word) = &label_word {
        let _ = write!(inserts, " {xmp}:Label=\"{}\"", escaped_attribute(word));
    }
    if !inserts.is_empty() {
        let opened = target.range().start + start_tag(source).len();
        cuts.push((opened..opened, inserts));
    }
    if !elements.is_empty() {
        let at = doc
            .descendants()
            .find(|node| node.has_tag_name((DT, "history")))
            .map_or_else(
                || {
                    let end = source.rfind("</").unwrap_or(source.len());
                    target.range().start + source[..end].trim_end().len()
                },
                |history| history.range().start,
            );
        cuts.push((at..at, elements));
    }
    splice(text, cuts)
}

/// Whether darktable itself has written this sidecar: it writes the
/// timestamps and history hashes (`_set_xmp_timestamps` and the hash
/// writing in `_exif_xmp_read_data`, `exif.cc`), and Conrod never does —
/// a sidecar Conrod made, even with a style appended since, has neither.
/// Anything else that is not plainly Conrod's (an older schema version)
/// counts as darktable's too: doubt leaves the file alone.
fn darktable_owned(doc: &Document) -> bool {
    match darktable_attr(doc, "xmp_version").as_deref() {
        Some("5") => {}
        _ => return true,
    }
    [
        "import_timestamp",
        "change_timestamp",
        "export_timestamp",
        "print_timestamp",
        "history_basic_hash",
        "history_auto_hash",
        "history_current_hash",
    ]
    .iter()
    .any(|name| darktable_attr(doc, name).is_some())
}

/// Carry a photo's marks into its darktable sidecar, when the sidecar is
/// Conrod's own and darktable has not written it since: the sidecar then
/// simply says what `IMG_1.xmp` (or the JPEG) says — rating, colour label,
/// keywords and paths exactly as given, stated the way darktable writes
/// them. Nothing else in the sidecar changes.
///
/// A sidecar darktable itself wrote is left byte for byte alone: once
/// darktable has the photo in its library it keeps its library version
/// until the photographer loads the sidecar there ("load sidecar file...",
/// see the module docs), so marks carried into its file would not be seen
/// and must not be written as if they would. A style appended onto a
/// sidecar darktable had written counts as darktable's: the timestamps
/// stay.
pub fn carry_marks(image: &Path, marks: &Marks) -> Result<Carried, String> {
    let sidecar = sidecar_for(image);
    match std::fs::symlink_metadata(&sidecar) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(format!(
                "{} is a symbolic link, so it is left alone",
                sidecar.display()
            ));
        }
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Carried::Absent),
        Err(e) => return Err(format!("{} cannot be read: {e}", sidecar.display())),
    }
    let bytes = std::fs::read(&sidecar)
        .map_err(|e| format!("{} cannot be read: {e}", sidecar.display()))?;
    let (text, encoding) =
        Encoding::decode(&bytes).ok_or_else(|| format!("{} cannot be read", sidecar.display()))?;
    let doc =
        Document::parse(&text).map_err(|e| format!("{} cannot be read: {e}", sidecar.display()))?;
    let is_darktable = darktable_attr(&doc, "xmp_version").is_some()
        || doc
            .descendants()
            .any(|node| node.has_tag_name((DT, "history")));
    if !is_darktable {
        return Ok(Carried::Absent);
    }
    if darktable_owned(&doc) {
        return Ok(Carried::Kept);
    }
    let current = marks_of(&text)?;
    let desired = Marks {
        rating: match &marks.rating {
            None => None,
            Some(rating) if rating.trim().is_empty() => None,
            Some(rating) => {
                let stars: i64 = rating
                    .trim()
                    .parse()
                    .map_err(|_| format!("The rating {rating:?} is not a star count"))?;
                if !(-1..=5).contains(&stars) {
                    return Err(format!("The rating {rating:?} is not a star count"));
                }
                Some(stars.to_string())
            }
        },
        label: marks
            .label
            .as_ref()
            .map(|label| label.trim().to_string())
            .filter(|label| !label.is_empty()),
        keywords: marks.keywords.clone(),
        paths: marks.paths.clone(),
    };
    if current == desired {
        return Ok(Carried::Kept);
    }
    let out = carried_text(&text, &desired)?;
    if marks_of(&out)? != desired {
        return Err("The sidecar would not say what it should".to_string());
    }
    swap_in(&sidecar, &encoding.encode(&out))?;
    Ok(Carried::Written)
}

fn apply_to_existing(style: &Style, sidecar: &Path) -> Result<Applied, String> {
    let bytes =
        std::fs::read(sidecar).map_err(|e| format!("{} cannot be read: {e}", sidecar.display()))?;
    let (text, encoding) =
        Encoding::decode(&bytes).ok_or_else(|| format!("{} cannot be read", sidecar.display()))?;
    let Some(out) = appended(&text, style)? else {
        return Ok(Applied::Unchanged);
    };
    swap_in(sidecar, &encoding.encode(&out))?;
    Ok(Applied::Written)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    /// A folder with one photo in it, removed when the test ends.
    struct Shot {
        folder: PathBuf,
        image: PathBuf,
    }

    impl Shot {
        fn new(name: &str) -> Shot {
            let at = COUNTER.fetch_add(1, Ordering::Relaxed);
            let folder = std::env::temp_dir().join(format!(
                "conrod-io-darktable-{name}-{}-{at}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&folder);
            fs::create_dir_all(&folder).unwrap();
            let image = folder.join("IMG_1.CR3");
            fs::write(&image, b"raw").unwrap();
            Shot { folder, image }
        }

        fn sidecar(&self) -> PathBuf {
            sidecar_for(&self.image)
        }

        fn put_sidecar(&self, text: &str) {
            fs::write(self.sidecar(), text).unwrap();
        }

        fn sidecar_text(&self) -> String {
            fs::read_to_string(self.sidecar()).unwrap()
        }
    }

    impl Drop for Shot {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.folder);
        }
    }

    fn item(operation: &str) -> StyleItem {
        StyleItem {
            operation: operation.to_string(),
            module: 4,
            op_params: "00ff".to_string(),
            enabled: true,
            blendop_params: Some("beef".to_string()),
            blendop_version: 13,
            multi_priority: 0,
            multi_name: String::new(),
            multi_name_hand_edited: false,
        }
    }

    fn style(items: Vec<StyleItem>) -> Style {
        Style {
            name: "Mine|Warm".to_string(),
            description: "warm".to_string(),
            iop_list: None,
            items,
        }
    }

    /// A sidecar as darktable writes one, history entries `rows` stated,
    /// `history_end` given, the rest of the packet around them.
    fn sidecar_with(rows: &str, end: usize, extra_attrs: &str) -> String {
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
             <rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" \
             xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             darktable:xmp_version=\"5\" \
             darktable:raw_params=\"0\" darktable:auto_presets_applied=\"0\" \
             darktable:history_end=\"{end}\" {extra_attrs} xmp:Rating=\"2\">\
             <foo:note xmlns:foo=\"urn:foo\">keep-foreign</foo:note>\
             <darktable:masks_history><rdf:Seq><rdf:li darktable:mask_num=\"0\">\
             <darktable:mask_id>7</darktable:mask_id></rdf:li></rdf:Seq></darktable:masks_history>\
             <darktable:history><rdf:Seq>{rows}</rdf:Seq></darktable:history>\
             </rdf:Description></rdf:RDF></x:xmpmeta>"
        )
    }

    fn li(num: i64, operation: &str, priority: i64, name: &str, hand: bool) -> String {
        format!(
            "<rdf:li darktable:num=\"{num}\" darktable:operation=\"{operation}\" \
             darktable:enabled=\"1\" darktable:modversion=\"4\" darktable:params=\"00ff\" \
             darktable:multi_name=\"{name}\" \
             darktable:multi_name_hand_edited=\"{}\" darktable:multi_priority=\"{priority}\" \
             darktable:blendop_version=\"13\" darktable:blendop_params=\"beef\"/>",
            if hand { 1 } else { 0 }
        )
    }

    #[test]
    fn a_dtstyle_reads_with_tidy_names_and_modules_in_order() {
        let text = r#"<?xml version="1.0" encoding="UTF-8"?>
<darktable_style version="1.0"><info><name>_l10n_darktable|_l10n_examples|_l10n_colors|_l10n_autumn</name><description>_l10n_shift greens</description></info><style><plugin><num>9</num><module>5</module><operation>filmicrgb</operation><op_params>aabb</op_params><enabled>0</enabled><blendop_params></blendop_params><blendop_version>13</blendop_version><multi_priority>0</multi_priority><multi_name></multi_name><multi_name_hand_edited>0</multi_name_hand_edited></plugin><plugin><num>2</num><module>4</module><operation>colorequal</operation><op_params>gz03eJw7</op_params><enabled>1</enabled><blendop_params>beef</blendop_params><blendop_version>13</blendop_version><multi_priority>0</multi_priority><multi_name>autumn colors</multi_name><multi_name_hand_edited>1</multi_name_hand_edited></plugin></style></darktable_style>"#;
        let parsed = parse_style(text).unwrap();
        assert_eq!(parsed.name, "darktable|examples|colors|autumn");
        assert_eq!(parsed.description, "shift greens");
        assert_eq!(parsed.items.len(), 2);
        assert_eq!(
            parsed.items[0].operation, "colorequal",
            "num order, not file order"
        );
        assert_eq!(parsed.items[0].op_params, "gz03eJw7");
        assert_eq!(parsed.items[0].blendop_params.as_deref(), Some("beef"));
        assert!(parsed.items[0].multi_name_hand_edited);
        assert_eq!(parsed.items[1].operation, "filmicrgb");
        assert!(!parsed.items[1].enabled);
        assert_eq!(parsed.items[1].blendop_params, None);
    }

    #[test]
    fn anything_but_a_dtstyle_is_refused_with_a_reason() {
        assert!(parse_style("not xml")
            .unwrap_err()
            .contains("cannot be read"));
        let xmp = sidecar_with(&li(0, "exposure", 0, "", false), 1, "");
        assert!(parse_style(&xmp)
            .unwrap_err()
            .contains("not a darktable style"));
        let no_name = "<darktable_style><info><name></name></info><style/></darktable_style>";
        assert!(parse_style(no_name).unwrap_err().contains("no name"));
        let no_items = "<darktable_style><info><name>x</name></info><style/></darktable_style>";
        assert!(parse_style(no_items).unwrap_err().contains("no modules"));
        let no_op = "<darktable_style><info><name>x</name></info><style><plugin>\
                     <num>0</num><operation></operation></plugin></style></darktable_style>";
        assert!(parse_style(no_op).unwrap_err().contains("no operation"));
        let bad_flag = "<darktable_style><info><name>x</name></info><style><plugin>\
                        <num>0</num><operation>exposure</operation><enabled>maybe</enabled>\
                        </plugin></style></darktable_style>";
        assert!(parse_style(bad_flag).unwrap_err().contains("not a flag"));
        let bad_list = "<darktable_style><info><name>x</name><iop_list>exposure,0</iop_list>\
                        </info><style><plugin><num>0</num><operation>exposure</operation>\
                        </plugin></style></darktable_style>";
        assert!(parse_style(bad_list).unwrap_err().contains("rawprepare"));
    }

    #[test]
    fn the_sidecar_names_the_full_file() {
        assert_eq!(
            sidecar_for(Path::new("/a/IMG_1.CR3")),
            PathBuf::from("/a/IMG_1.CR3.xmp")
        );
        assert_eq!(
            sidecar_for(Path::new("/a/IMG_1")),
            PathBuf::from("/a/IMG_1.xmp")
        );
        assert_eq!(
            sidecar_for(Path::new("/a/my.photo.final.CR3")),
            PathBuf::from("/a/my.photo.final.CR3.xmp")
        );
    }

    #[test]
    fn styles_in_leaves_factory_styles_and_hexes_the_blobs() {
        let shot = Shot::new("db");
        let db = shot.folder.join("data.db");
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE styles (id INTEGER PRIMARY KEY, name VARCHAR, description VARCHAR, iop_list VARCHAR);
             CREATE TABLE style_items (styleid INTEGER, num INTEGER, module INTEGER, operation VARCHAR(256), op_params BLOB, enabled INTEGER, blendop_params BLOB, blendop_version INTEGER, multi_priority INTEGER, multi_name VARCHAR(256), multi_name_hand_edited INTEGER);
             INSERT INTO styles VALUES (1, '_l10n_darktable|_l10n_camera styles|Canon|X', '', NULL);
             INSERT INTO styles VALUES (2, '_l10n_darktable|_l10n_examples|_l10n_colors|_l10n_autumn', '', NULL);
             INSERT INTO styles VALUES (3, 'Mine|Warm café', '_l10n_a warm one', 'rawprepare,0,gamma,0');
             INSERT INTO style_items VALUES (1, 0, 6, 'filmicrgb', x'0102', 1, NULL, 13, 0, '', 0);
             INSERT INTO style_items VALUES (3, 5, 4, 'exposure', x'dead', 1, x'beef', 13, 2, 'mine', 1);
             INSERT INTO style_items VALUES (3, 4, 4, 'colorequal', NULL, 0, NULL, 13, 0, '', 0);",
        )
        .unwrap();
        drop(conn);
        let styles = styles_in(&db).unwrap();
        assert_eq!(styles.len(), 1, "only the photographer's own");
        let warm = &styles[0];
        assert_eq!(warm.name, "Mine|Warm café");
        assert_eq!(warm.description, "a warm one");
        assert_eq!(warm.iop_list.as_deref(), Some("rawprepare,0,gamma,0"));
        assert_eq!(warm.items.len(), 2);
        assert_eq!(warm.items[0].operation, "colorequal", "num order");
        assert_eq!(warm.items[0].op_params, "", "no parameters is auto-init");
        assert_eq!(warm.items[1].op_params, "dead", "the blob as hex");
        assert_eq!(warm.items[1].blendop_params.as_deref(), Some("beef"));
        assert_eq!(warm.items[1].multi_priority, 2);
        // Read only: no journal or wal left beside it.
        let leftovers: Vec<String> = fs::read_dir(&shot.folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| {
                name.contains("data.db-") || name.ends_with("-journal") || name.ends_with("-wal")
            })
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
        // A missing or non-database file is an error, never styles.
        assert!(styles_in(&shot.folder.join("nope.db")).is_err());
        let junk = shot.folder.join("junk.db");
        fs::write(&junk, b"not a database").unwrap();
        assert!(styles_in(&junk).is_err());
    }

    #[test]
    fn edited_reads_the_hashes_first() {
        let shot = Shot::new("hashes");
        assert_eq!(edited(&shot.image, None), Edited::No, "never touched");
        let exposure = li(0, "exposure", 0, "", false);
        // basic == current: untouched, whatever the entries say.
        let text = sidecar_with(
            &exposure,
            1,
            "darktable:history_basic_hash=\"aabb\" darktable:history_current_hash=\"aabb\"",
        );
        shot.put_sidecar(&text);
        assert_eq!(edited(&shot.image, None), Edited::No);
        // auto == current: only automatic presets have run.
        let text = sidecar_with(
            &exposure,
            1,
            "darktable:history_auto_hash=\"ccdd\" darktable:history_current_hash=\"ccdd\"",
        );
        shot.put_sidecar(&text);
        assert_eq!(edited(&shot.image, None), Edited::No);
        // current matches neither: a hand edit.
        let text = sidecar_with(&exposure, 1, "darktable:history_basic_hash=\"aabb\" darktable:history_auto_hash=\"ccdd\" darktable:history_current_hash=\"eeff\"");
        shot.put_sidecar(&text);
        assert_eq!(edited(&shot.image, None), Edited::Yes);
        // The same bytes spelled gz against plain hex in the basic hash.
        let mut gz = String::from("gz05");
        {
            use base64::Engine;
            use std::io::Write as _;
            let mut enc =
                flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
            enc.write_all(&[0xAA, 0xBB]).unwrap();
            gz.push_str(&base64::engine::general_purpose::STANDARD.encode(enc.finish().unwrap()));
        }
        let text = sidecar_with(
            &exposure,
            1,
            &format!(
                "darktable:history_basic_hash=\"{gz}\" darktable:history_current_hash=\"aabb\""
            ),
        );
        shot.put_sidecar(&text);
        assert_eq!(
            edited(&shot.image, None),
            Edited::No,
            "gz and hex are one value"
        );
    }

    #[test]
    fn edited_without_hashes_scans_the_entries_in_force() {
        let shot = Shot::new("scan");
        let autos = format!(
            "{}{}",
            li(0, "rawprepare", 0, "", false),
            li(1, "temperature", 0, "", false)
        );
        shot.put_sidecar(&sidecar_with(&autos, 2, ""));
        assert_eq!(edited(&shot.image, None), Edited::No);
        // An edit that was undone (past history_end) is no edit in force.
        let undone = format!("{autos}{}", li(2, "exposure", 0, "", false));
        shot.put_sidecar(&sidecar_with(&undone, 2, ""));
        assert_eq!(edited(&shot.image, None), Edited::No);
        // A disabled hand module is not an edit either.
        let disabled = exposure_li(0, "exposure", 0, "", false, false);
        shot.put_sidecar(&sidecar_with(&disabled, 1, ""));
        assert_eq!(edited(&shot.image, None), Edited::No);
        // basecurve is not called automatic (see AUTOMATIC): safe side.
        shot.put_sidecar(&sidecar_with(&li(0, "basecurve", 0, "", false), 1, ""));
        assert_eq!(edited(&shot.image, None), Edited::Yes);
        // In force and enabled: edited.
        shot.put_sidecar(&sidecar_with(&li(0, "exposure", 0, "", false), 1, ""));
        assert_eq!(edited(&shot.image, None), Edited::Yes);
        // Corrupt and foreign sidecars stay Unknown, never No.
        shot.put_sidecar("not xml");
        assert_eq!(edited(&shot.image, None), Edited::Unknown);
        shot.put_sidecar("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>");
        assert_eq!(edited(&shot.image, None), Edited::Unknown);
    }

    fn exposure_li(num: i64, op: &str, prio: i64, name: &str, hand: bool, enabled: bool) -> String {
        li(num, op, prio, name, hand).replace(
            "darktable:enabled=\"1\"",
            &format!("darktable:enabled=\"{}\"", if enabled { 1 } else { 0 }),
        )
    }

    #[test]
    fn edited_with_auto_presets_and_no_hashes_stays_unknown() {
        let shot = Shot::new("auto-unknown");
        // filmicrgb is what an auto preset switches on; without hashes the
        // scan cannot tell it from a hand edit.
        let text = sidecar_with(
            &li(0, "filmicrgb", 0, "", false),
            1,
            "darktable:auto_presets_applied=\"1\"",
        )
        .replace(
            "darktable:auto_presets_applied=\"0\"",
            "darktable:auto_presets_applied=\"1\"",
        );
        shot.put_sidecar(&text);
        assert_eq!(edited(&shot.image, None), Edited::Unknown);
    }

    #[test]
    fn edited_falls_back_to_the_library_read_only() {
        let shot = Shot::new("library");
        let db = shot.folder.join("library.db");
        let make = |hashes: Option<(&[u8], &[u8])>, ops: &[(&str, i64, i64)]| {
            let _ = fs::remove_file(&db);
            let conn = Connection::open(&db).unwrap();
            conn.execute_batch(
                "CREATE TABLE film_rolls (id INTEGER PRIMARY KEY, folder TEXT);
                 CREATE TABLE images (id INTEGER PRIMARY KEY, film_id INTEGER, filename TEXT, history_end INTEGER);
                 CREATE TABLE history (imgid INTEGER, num INTEGER, operation TEXT, enabled INTEGER);
                 CREATE TABLE history_hash (imgid INTEGER, basic_hash BLOB, auto_hash BLOB, current_hash BLOB);",
            )
            .unwrap();
            conn.execute(
                "INSERT INTO film_rolls VALUES (1, ?1)",
                [shot.folder.to_string_lossy().as_ref()],
            )
            .unwrap();
            conn.execute("INSERT INTO images VALUES (7, 1, 'IMG_1.CR3', 2)", [])
                .unwrap();
            for (at, (op, enabled, _)) in ops.iter().enumerate() {
                conn.execute(
                    "INSERT INTO history VALUES (7, ?1, ?2, ?3)",
                    rusqlite::params![at as i64, op, enabled],
                )
                .unwrap();
            }
            if let Some((basic, current)) = hashes {
                conn.execute(
                    "INSERT INTO history_hash VALUES (7, ?1, NULL, ?2)",
                    rusqlite::params![basic, current],
                )
                .unwrap();
            }
            drop(conn);
        };
        make(Some((b"aa", b"aa")), &[("exposure", 1, 0)]);
        assert_eq!(edited(&shot.image, Some(&db)), Edited::No);
        make(Some((b"aa", b"bb")), &[("rawprepare", 1, 0)]);
        assert_eq!(edited(&shot.image, Some(&db)), Edited::Yes);
        make(None, &[("rawprepare", 1, 0), ("temperature", 1, 0)]);
        assert_eq!(edited(&shot.image, Some(&db)), Edited::No);
        make(None, &[("rawprepare", 1, 0), ("exposure", 1, 0)]);
        assert_eq!(edited(&shot.image, Some(&db)), Edited::Yes);
        // A photo darktable has never seen is not edited: Conrod usually
        // meets photos first. A missing library file says the same. A junk
        // one stays Unknown.
        make(None, &[]);
        let other = shot.folder.join("OTHER.CR3");
        assert_eq!(edited(&other, Some(&db)), Edited::No);
        let junk = shot.folder.join("junk.db");
        fs::write(&junk, b"junk").unwrap();
        assert_eq!(edited(&shot.image, Some(&junk)), Edited::Unknown);
        assert_eq!(
            edited(&shot.image, Some(&shot.folder.join("absent.db"))),
            Edited::No
        );
    }

    /// A library with `rows` of (folder, hashes, ops) for one file name.
    #[allow(clippy::too_many_arguments)]
    fn library_with(
        shot: &Shot,
        name: &str,
        rows: &[(&str, Option<(&[u8], &[u8])>, &[&str])],
    ) -> PathBuf {
        let db = shot.folder.join(name);
        let _ = fs::remove_file(&db);
        let conn = Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE film_rolls (id INTEGER PRIMARY KEY, folder TEXT);
             CREATE TABLE images (id INTEGER PRIMARY KEY, film_id INTEGER, filename TEXT, history_end INTEGER);
             CREATE TABLE history (imgid INTEGER, num INTEGER, operation TEXT, enabled INTEGER);
             CREATE TABLE history_hash (imgid INTEGER, basic_hash BLOB, auto_hash BLOB, current_hash BLOB);",
        )
        .unwrap();
        for (at, (folder, hashes, ops)) in rows.iter().enumerate() {
            let id = at as i64 + 1;
            conn.execute(
                "INSERT INTO film_rolls VALUES (?1, ?2)",
                rusqlite::params![id, folder],
            )
            .unwrap();
            conn.execute("INSERT INTO images VALUES (?1, ?1, 'IMG_1.CR3', 9)", [id])
                .unwrap();
            for (num, op) in ops.iter().enumerate() {
                conn.execute(
                    "INSERT INTO history VALUES (?1, ?2, ?3, 1)",
                    rusqlite::params![id, num as i64, op],
                )
                .unwrap();
            }
            if let Some((basic, current)) = hashes {
                conn.execute(
                    "INSERT INTO history_hash VALUES (?1, ?2, NULL, ?3)",
                    rusqlite::params![id, basic, current],
                )
                .unwrap();
            }
        }
        drop(conn);
        db
    }

    #[test]
    fn the_library_is_matched_by_folder_not_name_alone() {
        let shot = Shot::new("lib-folders");
        let mine = shot.folder.to_string_lossy().into_owned();
        let other_dir = shot.folder.join("elsewhere");
        fs::create_dir_all(&other_dir).unwrap();
        let other = other_dir.to_string_lossy().into_owned();
        // The same file name edited in another folder, untouched here:
        // this photo is not in the library at all.
        let db = library_with(&shot, "a.db", &[(&other, None, &["exposure"])]);
        assert_eq!(edited(&shot.image, Some(&db)), Edited::No);
        // Both folders in the library: the verdict is this folder's.
        let db = library_with(
            &shot,
            "b.db",
            &[
                (&other, None, &["exposure"]),
                (&mine, None, &["rawprepare"]),
            ],
        );
        assert_eq!(edited(&shot.image, Some(&db)), Edited::No);
        let db = library_with(
            &shot,
            "c.db",
            &[
                (&other, None, &["rawprepare"]),
                (&mine, None, &["exposure"]),
            ],
        );
        assert_eq!(edited(&shot.image, Some(&db)), Edited::Yes);
        // Versions of this photo in this folder: edited if any is.
        let db = library_with(
            &shot,
            "d.db",
            &[(&mine, None, &["rawprepare"]), (&mine, None, &["exposure"])],
        );
        assert_eq!(edited(&shot.image, Some(&db)), Edited::Yes);
        // The folder as Windows writes it: backslashes, other case, a
        // trailing separator, non-ASCII elsewhere in the path.
        let windows = format!("{}\\", mine.replace('/', "\\")).to_uppercase();
        let db = library_with(&shot, "e.db", &[(&windows, None, &["exposure"])]);
        assert_eq!(edited(&shot.image, Some(&db)), Edited::Yes);
        // The same folder under another drive letter cannot be told apart
        // from this photo there.
        let alias = format!("Z:{}/", strip_drive(&normalize_folder(&mine)));
        let db = library_with(&shot, "f.db", &[(&alias, None, &["rawprepare"])]);
        assert_eq!(edited(&shot.image, Some(&db)), Edited::Unknown);
    }

    #[test]
    fn edited_asks_both_sidecar_and_library() {
        let shot = Shot::new("both");
        let mine = shot.folder.to_string_lossy().into_owned();
        let untouched = sidecar_with(
            &li(0, "exposure", 0, "", false),
            1,
            "darktable:history_basic_hash=\"aabb\" darktable:history_current_hash=\"aabb\"",
        );
        shot.put_sidecar(&untouched);
        let db_yes = library_with(&shot, "yes.db", &[(&mine, None, &["exposure"])]);
        assert_eq!(
            edited(&shot.image, Some(&db_yes)),
            Edited::Yes,
            "the library is newer than the sidecar"
        );
        let db_no = library_with(&shot, "no.db", &[(&mine, None, &["rawprepare"])]);
        assert_eq!(edited(&shot.image, Some(&db_no)), Edited::No);
        assert_eq!(
            edited(&shot.image, Some(&shot.folder.join("gone.db"))),
            Edited::No,
            "a missing library file is no library"
        );
        // Sidecar edited, library untouched: still Yes.
        let edited_sidecar = sidecar_with(&li(0, "exposure", 0, "", false), 1, "");
        shot.put_sidecar(&edited_sidecar);
        assert_eq!(edited(&shot.image, Some(&db_no)), Edited::Yes);
        // Sidecar unreadable, library untouched: Unknown, never No.
        shot.put_sidecar("not xml");
        assert_eq!(edited(&shot.image, Some(&db_no)), Edited::Unknown);
        assert_eq!(edited(&shot.image, None), Edited::Unknown);
    }

    #[test]
    fn a_fresh_sidecar_states_the_style_and_carries_the_words() {
        let shot = Shot::new("fresh");
        // Conrod's own Lightroom-named sidecar, as its writer makes one.
        fs::write(
            crate::writer::sidecar_for(&shot.image),
            crate::xmp::Packet {
                keywords: Some(vec!["Ford & Falcon".into(), "café".into()]),
                paths: Some(vec!["Places|Bathurst".into()]),
                rating: Some("5".into()),
                label: Some("Green".into()),
                ..crate::xmp::Packet::default()
            }
            .text(),
        )
        .unwrap();
        let mine = style(vec![item("exposure"), item("colorequal")]);
        assert_eq!(apply_style(&shot.image, &mine), Ok(Applied::Written));
        let text = shot.sidecar_text();
        assert!(text.contains("darktable:history_end=\"2\""), "{text}");
        assert!(text.contains("darktable:operation=\"exposure\""), "{text}");
        assert!(text.contains("darktable:num=\"1\""), "{text}");
        assert!(text.contains("xmp:Rating=\"5\""), "{text}");
        assert!(
            text.contains("<rdf:li>2</rdf:li>"),
            "Green is colour 2: {text}"
        );
        assert!(
            text.contains("<rdf:li>Ford &amp; Falcon</rdf:li>"),
            "{text}"
        );
        assert!(text.contains("<rdf:li>Places|Bathurst</rdf:li>"), "{text}");
        // darktable reads it back as one history of two.
        let doc = Document::parse(&text).unwrap();
        let (_, seq) = history_seq(&doc).unwrap();
        assert_eq!(entries_of(seq).unwrap().len(), 2);
        // Second time: already the last thing applied, byte for byte.
        let before = fs::read(shot.sidecar()).unwrap();
        assert_eq!(apply_style(&shot.image, &mine), Ok(Applied::Unchanged));
        assert_eq!(fs::read(shot.sidecar()).unwrap(), before);
    }

    #[test]
    fn a_fresh_sidecar_carries_a_jpegs_embedded_packet() {
        let shot = Shot::new("jpeg-carry");
        let image = shot.folder.join("frame.jpg");
        // SOI, one APP1 XMP segment, EOI: all the walk needs.
        let packet = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/" xmp:Rating="4" xmp:Label="Purple"><dc:subject><rdf:Bag><rdf:li>jpegkw</rdf:li></rdf:Bag></dc:subject></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        let mut segment = Vec::new();
        segment.extend_from_slice(b"http://ns.adobe.com/xap/1.0/\0");
        segment.extend_from_slice(packet.as_bytes());
        let mut bytes = vec![0xFF, 0xD8, 0xFF, 0xE1];
        bytes.extend_from_slice(&((segment.len() + 2) as u16).to_be_bytes());
        bytes.extend_from_slice(&segment);
        bytes.extend_from_slice(&[0xFF, 0xD9]);
        fs::write(&image, &bytes).unwrap();
        assert_eq!(
            apply_style(&image, &style(vec![item("exposure")])),
            Ok(Applied::Written)
        );
        let text = fs::read_to_string(sidecar_for(&image)).unwrap();
        assert!(text.contains("xmp:Rating=\"4\""), "{text}");
        assert!(
            text.contains("<rdf:li>4</rdf:li>"),
            "Purple is colour 4: {text}"
        );
        assert!(text.contains("<rdf:li>jpegkw</rdf:li>"), "{text}");
    }

    #[test]
    fn an_unknown_label_word_travels_as_the_word() {
        let shot = Shot::new("label-word");
        fs::write(
            crate::writer::sidecar_for(&shot.image),
            crate::xmp::Packet {
                label: Some("Our Club Colour".into()),
                ..crate::xmp::Packet::default()
            }
            .text(),
        )
        .unwrap();
        apply_style(&shot.image, &style(vec![item("exposure")])).unwrap();
        let text = shot.sidecar_text();
        assert!(text.contains("xmp:Label=\"Our Club Colour\""), "{text}");
        assert!(!text.contains("colorlabels"), "{text}");
    }

    #[test]
    fn appending_keeps_everything_but_the_history_it_changes() {
        let shot = Shot::new("append");
        let kept = format!(
            "{}{}",
            li(0, "colorbalancergb", 0, "saturation", true),
            li(1, "colorequal", 0, "autumn colors", true)
        );
        let undone = li(2, "colorbalancergb", 0, "faded", true);
        let rows = format!("{kept}{undone}");
        let base = sidecar_with(
            &rows,
            2,
            "darktable:history_basic_hash=\"aabb\" darktable:history_current_hash=\"ccdd\"",
        );
        shot.put_sidecar(&base);
        let dup = shot.folder.join("IMG_1_01.CR3.xmp");
        fs::write(&dup, b"a versioned duplicate").unwrap();

        let mut sepia_balance = item("colorbalancergb");
        sepia_balance.multi_name = "sepia".to_string();
        sepia_balance.multi_name_hand_edited = true;
        sepia_balance.op_params = "ccdd".to_string();
        let mut filmic = item("filmicrgb");
        filmic.enabled = false;
        filmic.multi_name = "scene-referred default".to_string();
        let mine = Style {
            iop_list: Some(
                "rawprepare,0,colorbalancergb,0,colorequal,0,filmicrgb,0,gamma,0".to_string(),
            ),
            ..style(vec![sepia_balance, filmic])
        };
        assert_eq!(apply_style(&shot.image, &mine), Ok(Applied::Written));
        let text = shot.sidecar_text();
        // Foreign matter stands word for word.
        for kept_text in [
            "keep-foreign",
            "xmp:Rating=\"2\"",
            "<darktable:mask_id>7</darktable:mask_id>",
            "darktable:multi_name=\"autumn colors\"",
        ] {
            assert!(text.contains(kept_text), "{kept_text} stays:\n{text}");
        }
        // Stale hashes go, the undone step goes, the end moves on.
        assert!(!text.contains("history_basic_hash"), "{text}");
        assert!(!text.contains("faded"), "{text}");
        assert!(text.contains("darktable:history_end=\"4\""), "{text}");
        // The named colour balance became a new instance (1) beside the
        // saturation one (0); the unnamed filmic took instance 0.
        let doc = Document::parse(&text).unwrap();
        let (_, seq) = history_seq(&doc).unwrap();
        let entries = entries_of(seq).unwrap();
        assert_eq!(entries.len(), 4);
        assert_eq!((entries[2].num, entries[2].multi_priority), (2, 1));
        assert_eq!((entries[3].num, entries[3].multi_priority), (3, 0));
        assert!(!entries[3].enabled);
        // The module order states both colour balance instances.
        let order = darktable_attr(&doc, "iop_order_list").unwrap();
        assert!(order.contains("colorbalancergb,1"), "{order}");
        assert!(order.contains("colorbalancergb,0"), "{order}");
        assert!(order.contains("filmicrgb,0"), "{order}");
        // The versioned duplicate was left alone.
        assert_eq!(fs::read(&dup).unwrap(), b"a versioned duplicate");
        // And applying it again finds it already there.
        let before = fs::read(shot.sidecar()).unwrap();
        assert_eq!(apply_style(&shot.image, &mine), Ok(Applied::Unchanged));
        assert_eq!(fs::read(shot.sidecar()).unwrap(), before);
    }

    #[test]
    fn appending_reuses_instances_the_way_the_merge_does() {
        let shot = Shot::new("merge");
        // Two exposures in force (0 unnamed, 1 named), one temperature.
        let rows = format!(
            "{}{}{}",
            li(0, "exposure", 0, "", false),
            li(1, "exposure", 1, "mine", true),
            li(2, "temperature", 0, "", false)
        );
        shot.put_sidecar(&sidecar_with(&rows, 3, ""));
        let mut first = item("exposure");
        first.op_params = "1111".to_string();
        let mut named = item("exposure");
        named.multi_name = "mine".to_string();
        named.multi_name_hand_edited = true;
        named.op_params = "2222".to_string();
        let mut third = item("exposure");
        third.op_params = "3333".to_string();
        let mut temp = item("temperature");
        temp.op_params = "4444".to_string();
        let mine = style(vec![first, named, third, temp]);
        assert_eq!(apply_style(&shot.image, &mine), Ok(Applied::Written));
        let written = shot.sidecar_text();
        let doc = Document::parse(&written).unwrap();
        let (_, seq) = history_seq(&doc).unwrap();
        let entries = entries_of(seq).unwrap();
        let tail: Vec<(i64, &str, i64)> = entries[3..]
            .iter()
            .map(|entry| (entry.num, entry.operation.as_str(), entry.multi_priority))
            .collect();
        assert_eq!(
            tail,
            vec![
                (3, "exposure", 0),
                (4, "exposure", 1),
                (5, "exposure", 2),
                (6, "temperature", 0)
            ]
        );
    }

    #[test]
    fn appending_to_a_sidecar_with_a_module_order_inserts_into_it() {
        let shot = Shot::new("order-insert");
        let rows = li(0, "exposure", 0, "", false);
        let base = sidecar_with(
            &rows,
            1,
            "darktable:iop_order_version=\"0\" darktable:iop_order_list=\"rawprepare,0,exposure,0,gamma,0\"",
        );
        shot.put_sidecar(&base);
        let mut named = item("exposure");
        named.multi_name = "second".to_string();
        named.multi_name_hand_edited = true;
        apply_style(&shot.image, &style(vec![named])).unwrap();
        let written = shot.sidecar_text();
        let doc = Document::parse(&written).unwrap();
        let order = darktable_attr(&doc, "iop_order_list").unwrap();
        assert_eq!(order, "rawprepare,0,exposure,0,exposure,1,gamma,0");
    }

    #[test]
    fn appending_to_an_empty_history_starts_at_zero() {
        let shot = Shot::new("empty-history");
        shot.put_sidecar(&sidecar_with("", 0, ""));
        assert_eq!(
            apply_style(&shot.image, &style(vec![item("exposure")])),
            Ok(Applied::Written)
        );
        let written = shot.sidecar_text();
        let doc = Document::parse(&written).unwrap();
        let (_, seq) = history_seq(&doc).unwrap();
        let entries = entries_of(seq).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].num, 0);
        assert!(written.contains("darktable:history_end=\"1\""), "{written}");
        // A self-closing Seq opens up the same way.
        let shot = Shot::new("empty-seq");
        let text = sidecar_with("", 0, "").replace(
            "<darktable:history><rdf:Seq></rdf:Seq></darktable:history>",
            "<darktable:history><rdf:Seq/></darktable:history>",
        );
        shot.put_sidecar(&text);
        assert_eq!(
            apply_style(&shot.image, &style(vec![item("exposure")])),
            Ok(Applied::Written)
        );
        let written = shot.sidecar_text();
        assert!(
            written.contains("darktable:operation=\"exposure\""),
            "{written}"
        );
    }

    #[test]
    fn a_corrupt_or_future_sidecar_is_refused_untouched() {
        let shot = Shot::new("corrupt");
        for text in [
            "not xml".to_string(),
            sidecar_with("<rdf:li darktable:num=\"0\"/>", 1, ""),
            sidecar_with(&li(0, "exposure", 0, "", false), 1, "")
                .replace("xmp_version=\"5\"", "xmp_version=\"6\""),
            sidecar_with(&li(0, "exposure", 0, "", false), 1, "")
                .replace(" darktable:xmp_version=\"5\"", ""),
            sidecar_with(&li(0, "exposure", 0, "", false), 1, "")
                .replace("xmp_version=\"5\"", "xmp_version=\"1\""),
        ] {
            shot.put_sidecar(&text);
            assert!(
                apply_style(&shot.image, &style(vec![item("exposure")])).is_err(),
                "{text}"
            );
            assert_eq!(shot.sidecar_text(), text, "the file stands as it was");
        }
    }

    #[test]
    fn a_utf16_sidecar_goes_back_as_utf16() {
        let shot = Shot::new("utf16");
        let text = sidecar_with(&li(0, "exposure", 0, "", false), 1, "");
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(shot.sidecar(), &bytes).unwrap();
        assert_eq!(
            apply_style(&shot.image, &style(vec![item("colorequal")])),
            Ok(Applied::Written)
        );
        let raw = fs::read(shot.sidecar()).unwrap();
        assert_eq!(&raw[..2], &[0xFF, 0xFE], "still UTF-16LE with its BOM");
        let (back, _) = Encoding::decode(&raw).unwrap();
        assert!(back.contains("keep-foreign"), "{back}");
        assert!(
            back.contains("darktable:operation=\"colorequal\""),
            "{back}"
        );
    }

    #[test]
    #[cfg(unix)]
    fn a_linked_sidecar_and_a_read_only_folder_are_refused() {
        let shot = Shot::new("refused");
        let target = shot.folder.join("elsewhere.xmp");
        fs::write(
            &target,
            sidecar_with(&li(0, "exposure", 0, "", false), 1, ""),
        )
        .unwrap();
        std::os::unix::fs::symlink(&target, shot.sidecar()).unwrap();
        assert!(apply_style(&shot.image, &style(vec![item("exposure")])).is_err());
        assert!(fs::read_to_string(&target)
            .unwrap()
            .contains("keep-foreign"));
        fs::remove_file(shot.sidecar()).unwrap();
        // Read-only folder: the original sidecar stands.
        shot.put_sidecar(&sidecar_with(&li(0, "exposure", 0, "", false), 1, ""));
        let before = fs::read(shot.sidecar()).unwrap();
        #[cfg(unix)]
        let perms = {
            use std::os::unix::fs::PermissionsExt;
            fs::Permissions::from_mode(0o555)
        };
        #[cfg(not(unix))]
        let perms = fs::metadata(&shot.folder).unwrap().permissions();
        fs::set_permissions(&shot.folder, perms).unwrap();
        let result = apply_style(&shot.image, &style(vec![item("colorequal")]));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&shot.folder, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(result.is_err(), "no temp file can be made: {result:?}");
        assert_eq!(fs::read(shot.sidecar()).unwrap(), before);
        // A photo that is not there.
        assert!(apply_style(
            &shot.folder.join("gone.CR3"),
            &style(vec![item("exposure")])
        )
        .is_err());
        assert!(style(vec![]).items.is_empty());
        assert!(apply_style(&shot.image, &style(vec![])).is_err());
    }

    #[test]
    fn unknown_modules_and_non_ascii_names_travel_verbatim() {
        let shot = Shot::new("verbatim");
        let image = shot.folder.join("café ☃.CR3");
        fs::write(&image, b"raw").unwrap();
        let mut odd = item("nosuchmodule");
        odd.multi_name = "café ☃".to_string();
        assert_eq!(apply_style(&image, &style(vec![odd])), Ok(Applied::Written));
        let text = fs::read_to_string(sidecar_for(&image)).unwrap();
        assert!(
            text.contains("darktable:operation=\"nosuchmodule\""),
            "{text}"
        );
        assert!(text.contains("café ☃"), "{text}");
    }

    #[test]
    fn put_new_never_overwrites_what_appeared() {
        let shot = Shot::new("put-new");
        let path = shot.folder.join("IMG_1.CR3.xmp");
        assert_eq!(put_new(&path, b"first"), Ok(true));
        assert_eq!(fs::read(&path).unwrap(), b"first");
        // One that appeared meanwhile stands, and the temp file is gone.
        assert_eq!(put_new(&path, b"second"), Ok(false));
        assert_eq!(fs::read(&path).unwrap(), b"first");
        let leftovers: Vec<String> = fs::read_dir(&shot.folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("conrod-tmp"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_new_sidecar_leaves_nothing_behind() {
        let shot = Shot::new("put-new-fail");
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&shot.folder, fs::Permissions::from_mode(0o555)).unwrap();
        let result = apply_style(&shot.image, &style(vec![item("exposure")]));
        fs::set_permissions(&shot.folder, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(result.is_err(), "{result:?}");
        assert!(!shot.sidecar().exists(), "no half-written sidecar");
        let names: Vec<String> = fs::read_dir(&shot.folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, vec!["IMG_1.CR3".to_string()], "{names:?}");
    }

    fn marks(rating: Option<&str>, label: Option<&str>, keywords: &[&str]) -> Marks {
        Marks {
            rating: rating.map(str::to_string),
            label: label.map(str::to_string),
            keywords: keywords.iter().map(|word| word.to_string()).collect(),
            paths: Vec::new(),
        }
    }

    /// A darktable sidecar holding just the given marks.
    fn marks_sidecar(rating: Option<&str>, label: Option<i64>, keywords: &[&str]) -> String {
        let rating_attr = rating.map_or(String::new(), |r| format!(" xmp:Rating=\"{r}\""));
        let label_el = label.map_or(String::new(), |n| {
            format!(
                "<darktable:colorlabels><rdf:Seq><rdf:li>{n}</rdf:li></rdf:Seq></darktable:colorlabels>"
            )
        });
        let keywords_el = if keywords.is_empty() {
            String::new()
        } else {
            let items: String = keywords
                .iter()
                .map(|word| format!("<rdf:li>{word}</rdf:li>"))
                .collect();
            format!("<dc:subject><rdf:Bag>{items}</rdf:Bag></dc:subject>")
        };
        format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
             <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
             <rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" \
             xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             darktable:xmp_version=\"5\" \
             darktable:history_end=\"1\"{rating_attr}>{label_el}{keywords_el}\
             <darktable:history><rdf:Seq>{}</rdf:Seq></darktable:history>\
             </rdf:Description></rdf:RDF></x:xmpmeta>",
            li(0, "exposure", 0, "", false)
        )
    }

    #[test]
    fn carry_marks_only_touches_our_own_darktable_sidecar() {
        let shot = Shot::new("carry-absent");
        assert_eq!(
            carry_marks(&shot.image, &marks(Some("4"), None, &[])),
            Ok(Carried::Absent)
        );
        assert!(!shot.sidecar().exists());
        // A foreign file where darktable's sidecar would sit is not ours
        // to write into.
        let foreign = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"/>";
        shot.put_sidecar(foreign);
        assert_eq!(
            carry_marks(&shot.image, &marks(Some("4"), None, &[])),
            Ok(Carried::Absent)
        );
        assert_eq!(shot.sidecar_text(), foreign);
        // Ours, but darktable has written it since (timestamps and hashes
        // that only darktable writes): left byte for byte alone.
        let owned = marks_sidecar(Some("1"), None, &["cr3"]).replace(
            "darktable:history_end=\"1\"",
            "darktable:history_end=\"1\" darktable:import_timestamp=\"63934127913640498\" \
             darktable:change_timestamp=\"-1\" darktable:history_current_hash=\"aabb\"",
        );
        shot.put_sidecar(&owned);
        assert_eq!(
            carry_marks(&shot.image, &marks(Some("5"), Some("Blue"), &["Ford"])),
            Ok(Carried::Kept)
        );
        assert_eq!(shot.sidecar_text(), owned);
    }

    #[test]
    fn carry_marks_says_exactly_what_the_photo_says() {
        let shot = Shot::new("carry-write");
        shot.put_sidecar(&marks_sidecar(None, None, &[]));
        let want = marks(Some("4"), Some("Green"), &["Ford"]);
        assert_eq!(carry_marks(&shot.image, &want), Ok(Carried::Written));
        let text = shot.sidecar_text();
        assert!(text.contains("xmp:Rating=\"4\""), "{text}");
        assert!(text.contains("<rdf:li>2</rdf:li>"), "Green is 2: {text}");
        assert!(text.contains("<rdf:li>Ford</rdf:li>"), "{text}");
        assert!(
            text.contains("darktable:operation=\"exposure\""),
            "history stands: {text}"
        );
        // Again: already saying it.
        assert_eq!(carry_marks(&shot.image, &want), Ok(Carried::Kept));
        // Stars move on (the usual order: Conrod first, style applied in
        // between, then re-rated): the sidecar follows exactly.
        let moved = marks(Some("5"), Some("Green"), &["Ford", "Bathurst"]);
        assert_eq!(carry_marks(&shot.image, &moved), Ok(Carried::Written));
        let text = shot.sidecar_text();
        assert!(text.contains("xmp:Rating=\"5\""), "{text}");
        assert!(text.contains("<rdf:li>Bathurst</rdf:li>"), "{text}");
        // Cleared means removed.
        let cleared = marks(None, None, &[]);
        assert_eq!(carry_marks(&shot.image, &cleared), Ok(Carried::Written));
        let text = shot.sidecar_text();
        assert!(!text.contains("xmp:Rating"), "{text}");
        assert!(!text.contains("colorlabels"), "{text}");
        assert!(!text.contains("Ford"), "{text}");
    }

    #[test]
    fn carry_marks_labels_as_colours_or_words() {
        let shot = Shot::new("carry-labels");
        shot.put_sidecar(&marks_sidecar(None, None, &[]));
        let word = marks(None, Some("Our Club Colour"), &[]);
        assert_eq!(carry_marks(&shot.image, &word), Ok(Carried::Written));
        let text = shot.sidecar_text();
        assert!(text.contains("xmp:Label=\"Our Club Colour\""), "{text}");
        assert!(!text.contains("colorlabels"), "{text}");
        let blue = marks(None, Some("Blue"), &[]);
        assert_eq!(carry_marks(&shot.image, &blue), Ok(Carried::Written));
        let text = shot.sidecar_text();
        assert!(text.contains("<darktable:colorlabels>"), "{text}");
        assert!(text.contains("<rdf:li>3</rdf:li>"), "Blue is 3: {text}");
        assert!(!text.contains("xmp:Label"), "{text}");
    }

    #[test]
    fn carry_marks_refuses_a_broken_sidecar_untouched() {
        let shot = Shot::new("carry-corrupt");
        let broken = marks_sidecar(Some("1"), None, &[]);
        let broken = format!("{broken}<oops");
        shot.put_sidecar(&broken);
        assert!(carry_marks(&shot.image, &marks(Some("4"), None, &[])).is_err());
        assert_eq!(shot.sidecar_text(), broken);
    }

    #[test]
    fn carry_marks_goes_back_as_utf16() {
        let shot = Shot::new("carry-utf16");
        let text = marks_sidecar(None, None, &[]);
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        fs::write(shot.sidecar(), &bytes).unwrap();
        assert_eq!(
            carry_marks(&shot.image, &marks(Some("4"), None, &[])),
            Ok(Carried::Written)
        );
        let raw = fs::read(shot.sidecar()).unwrap();
        assert_eq!(&raw[..2], &[0xFF, 0xFE]);
        let (back, _) = Encoding::decode(&raw).unwrap();
        assert!(back.contains("xmp:Rating=\"4\""), "{back}");
    }

    #[test]
    fn put_new_falls_back_when_hard_links_are_refused() {
        let shot = Shot::new("put-new-fallback");
        let path = shot.folder.join("IMG_1.CR3.xmp");
        let refuse = |_: &Path, _: &Path| -> io::Result<()> {
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "no hard links here",
            ))
        };
        assert_eq!(put_new_impl(&path, b"made", &refuse), Ok(true));
        assert_eq!(fs::read(&path).unwrap(), b"made");
        // And it still never overwrites what appeared.
        assert_eq!(put_new_impl(&path, b"other", &refuse), Ok(false));
        assert_eq!(fs::read(&path).unwrap(), b"made");
        let leftovers: Vec<String> = fs::read_dir(&shot.folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("conrod-tmp") || name.contains("conrod-bak"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn swap_in_moves_the_old_aside_when_rename_wont_replace() {
        use std::cell::Cell;
        let shot = Shot::new("swap-fallback");
        let path = shot.folder.join("IMG_1.CR3.xmp");
        fs::write(&path, b"old").unwrap();
        // The drive will not replace: first rename says AlreadyExists,
        // the aside-and-in moves then succeed.
        let calls = Cell::new(0);
        let rename = |from: &Path, to: &Path| -> io::Result<()> {
            let n = calls.get() + 1;
            calls.set(n);
            if n == 1 {
                Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "won't replace",
                ))
            } else {
                fs::rename(from, to)
            }
        };
        assert_eq!(swap_in_impl(&path, b"new", &rename), Ok(()));
        assert_eq!(fs::read(&path).unwrap(), b"new");
        // When putting the new file in fails, the old one is restored.
        let refused = |from: &Path, to: &Path| -> io::Result<()> {
            if from
                .file_name()
                .is_some_and(|name| name.to_string_lossy().contains("conrod-tmp"))
            {
                if to == path {
                    Err(io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "won't replace",
                    ))
                } else {
                    Err(io::Error::new(
                        io::ErrorKind::PermissionDenied,
                        "won't replace",
                    ))
                }
            } else {
                fs::rename(from, to)
            }
        };
        assert!(swap_in_impl(&path, b"newer", &refused).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"new");
    }

    #[test]
    fn swap_in_does_not_move_aside_for_other_failures() {
        let shot = Shot::new("swap-refused");
        let path = shot.folder.join("IMG_1.CR3.xmp");
        fs::write(&path, b"old").unwrap();
        let refused = |_: &Path, _: &Path| -> io::Result<()> {
            Err(io::Error::new(
                io::ErrorKind::PermissionDenied,
                "not a replace refusal",
            ))
        };
        assert!(swap_in_impl(&path, b"new", &refused).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"old");
        let leftovers: Vec<String> = fs::read_dir(&shot.folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("conrod-tmp") || name.contains("conrod-bak"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn swap_in_restore_failure_names_where_the_old_file_is() {
        use std::cell::Cell;
        let shot = Shot::new("swap-restore-fails");
        let path = shot.folder.join("IMG_1.CR3.xmp");
        fs::write(&path, b"old").unwrap();
        let calls = Cell::new(0);
        let rename = |from: &Path, to: &Path| -> io::Result<()> {
            let n = calls.get() + 1;
            calls.set(n);
            match n {
                1 => Err(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    "won't replace",
                )),
                2 => fs::rename(from, to),
                _ => Err(io::Error::new(
                    io::ErrorKind::PermissionDenied,
                    "still won't",
                )),
            }
        };
        let err = swap_in_impl(&path, b"new", &rename).unwrap_err();
        assert!(err.contains("conrod-bak"), "{err}");
        let aside: Vec<PathBuf> = fs::read_dir(&shot.folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|name| name.to_string_lossy().contains("conrod-bak"))
            })
            .collect();
        assert_eq!(aside.len(), 1, "{aside:?}");
        assert_eq!(fs::read(&aside[0]).unwrap(), b"old");
    }

    #[cfg(unix)]
    #[test]
    fn swap_in_refuses_a_read_only_file_before_writing_anything() {
        use std::os::unix::fs::PermissionsExt;
        let shot = Shot::new("swap-readonly");
        let path = shot.folder.join("IMG_1.CR3.xmp");
        fs::write(&path, b"old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();
        let err = swap_in(&path, b"new").unwrap_err();
        assert!(err.contains("IMG_1.CR3.xmp cannot be written"), "{err}");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"old");
        let leftovers: Vec<String> = fs::read_dir(&shot.folder)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .map(|entry| entry.file_name().to_string_lossy().into_owned())
            .filter(|name| name.contains("conrod-tmp") || name.contains("conrod-bak"))
            .collect();
        assert!(leftovers.is_empty(), "{leftovers:?}");
    }

    #[test]
    fn conrod_still_reads_and_writes_its_own_name_only() {
        let shot = Shot::new("conrod-side");
        fs::write(
            crate::writer::sidecar_for(&shot.image),
            crate::xmp::Packet {
                rating: Some("3".into()),
                ..crate::xmp::Packet::default()
            }
            .text(),
        )
        .unwrap();
        apply_style(&shot.image, &style(vec![item("exposure")])).unwrap();
        // Conrod's reader still hears IMG_1.xmp, and the new file is not it.
        assert_eq!(crate::raw::file_rating(&shot.image), Some(3));
        assert_eq!(
            crate::writer::sidecar_for(&shot.image),
            shot.folder.join("IMG_1.xmp")
        );
    }
}
