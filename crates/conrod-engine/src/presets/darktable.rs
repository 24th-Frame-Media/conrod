//! darktable as a preset program, behind one small boundary.
//!
//! The pure part (parsing a `.dtstyle`, listing the user's own styles and
//! writing a sidecar) lives in `crates/conrod-io/src/darktable.rs` and is
//! being written on another branch with exactly the signatures in the
//! contract. Until that lands and the integrator wires it in here, this
//! program reports not ready and never pretends an apply worked. What the
//! integrator changes, in this file only:
//!
//! - `own_styles` calls `conrod_io::darktable::styles_in(library_db)`
//!   read only and maps each `Style` to a `PresetFile` (format `dtstyle`,
//!   origin `darktable`; a style with no file of its own still needs the
//!   bridge below to apply, so listing alone is not enough).
//! - `apply` parses the chosen style with
//!   `conrod_io::darktable::parse_style`, then for each photo asks
//!   `edited(image, library_db)`: `Yes` and `Unknown` skip it unless
//!   `include_edited`, and `apply_style` writes the sidecar
//!   (`IMG_1.CR3.xmp`). The task words must say a photo already in
//!   darktable's library keeps the library's edit until the photographer
//!   reloads the sidecar in darktable.
//! - `readiness` then turns true.

use super::Refusal;
use super::{
    decode_xml_entities, ApplyOutcome, ParsedPreset, PresetFile, PresetProgram, ProgramContext,
};
use crate::desktop::Result;
use conrod_core::tasks::Task;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

/// Why darktable cannot apply a preset yet, in plain words.
pub(crate) const NOT_READY: &str = "Darktable preset applying is not wired up yet";

/// The darktable program in the catalogue. See the module note: no apply
/// path exists until the io module lands, so readiness stays false.
pub(crate) struct DarktableProgram;

impl PresetProgram for DarktableProgram {
    fn id(&self) -> &'static str {
        "darktable"
    }

    fn name(&self) -> &'static str {
        "darktable"
    }

    fn readiness(&self, _ctx: &ProgramContext) -> (bool, String) {
        (false, NOT_READY.to_string())
    }

    fn accepts_format(&self, format: &str) -> bool {
        format == "dtstyle"
    }

    fn own_presets(&self, ctx: &ProgramContext) -> (Vec<PresetFile>, Vec<String>) {
        own_styles(ctx)
    }

    fn apply(
        &self,
        _ctx: &ProgramContext,
        _job: i64,
        _preset: &super::CatalogPreset,
        _files: &[PathBuf],
        _include_edited: bool,
        _stop: &AtomicBool,
        _task: &Task,
    ) -> Result<ApplyOutcome> {
        Err(NOT_READY.to_string())
    }
}

/// The user's own darktable styles, for the catalogue. Empty until
/// `conrod_io::darktable::styles_in` is wired in (see the module note);
/// an empty list is honest, a invented one would not be.
fn own_styles(_ctx: &ProgramContext) -> (Vec<PresetFile>, Vec<String>) {
    (Vec::new(), Vec::new())
}

/// One `<tag>text</tag>` element's text, entity-decoded. For a catalogue
/// read only: the io module's `parse_style` owns the real parse.
fn element_text(text: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let close = format!("</{tag}>");
    let start = text.find(&open)? + open.len();
    let end = text[start..].find(&close)? + start;
    Some(decode_xml_entities(text[start..end].trim()))
}

/// A darktable l10n name (`_l10n_darktable|_l10n_examples|...|_l10n_autumn`)
/// as the plain name it stands for.
fn clean_l10n(text: &str) -> String {
    let text = text.trim();
    let last = text.rsplit('|').next().unwrap_or(text);
    last.strip_prefix("_l10n_").unwrap_or(last).to_string()
}

/// Read a `.dtstyle` for the catalogue: its name and description. This is
/// only a listing parse (the integrator replaces it with the io module's
/// `parse_style`); anything that is not a darktable style is refused with
/// a reason, never guessed at.
pub(crate) fn parse_dtstyle(text: &str) -> std::result::Result<ParsedPreset, Refusal> {
    if !text.contains("<darktable_style") {
        return Err(Refusal::not_preset("This is not a darktable style"));
    }
    if !text.contains("<info>") || !text.contains("<style>") {
        return Err(Refusal::not_preset("This is not a darktable style"));
    }
    let name = element_text(text, "name")
        .map(|name| clean_l10n(&name))
        .filter(|name| !name.trim().is_empty());
    let detail = element_text(text, "description")
        .map(|description| clean_l10n(&description))
        .unwrap_or_default();
    Ok(ParsedPreset {
        name,
        group: String::new(),
        uuid: None,
        detail,
        format: "dtstyle",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::ProgramContext;

    const STYLE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<darktable_style version=\"1.0\"><info><name>_l10n_darktable|_l10n_examples|_l10n_colors|_l10n_autumn</name>\
<description>_l10n_shift greens to yellow</description></info>\
<style><plugin><num>4</num><operation>colorequal</operation></plugin></style></darktable_style>";

    #[test]
    fn a_dtstyle_parses_to_its_plain_name_and_description() {
        let parsed = parse_dtstyle(STYLE).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("autumn"));
        assert_eq!(parsed.detail, "shift greens to yellow");
        assert_eq!(parsed.uuid, None);
    }

    #[test]
    fn a_plain_name_keeps_its_words() {
        let text = STYLE.replace(
            "_l10n_darktable|_l10n_examples|_l10n_colors|_l10n_autumn",
            "My Track Look",
        );
        assert_eq!(
            parse_dtstyle(&text).unwrap().name.as_deref(),
            Some("My Track Look")
        );
    }

    #[test]
    fn anything_else_is_refused_with_a_reason() {
        assert!(parse_dtstyle("<x:xmpmeta></x:xmpmeta>")
            .unwrap_err()
            .reason()
            .contains("not a darktable style"));
        assert!(parse_dtstyle("").is_err());
    }

    #[test]
    fn darktable_takes_only_dtstyles_and_is_not_ready_yet() {
        // Readiness needs a Desktop only because the trait takes a context;
        // the full readiness and apply refusal are covered over a real
        // (temp) desktop in the presets module tests.
        let program = DarktableProgram;
        assert_eq!(program.id(), "darktable");
        assert!(program.accepts_format("dtstyle"));
        assert!(!program.accepts_format("xmp"));
        assert!(!program.accepts_format("gcp"));
        assert!(!program.accepts_format("lrtemplate"));
        assert_eq!(parse_dtstyle(STYLE).unwrap().name, Some("autumn".into()));
        let _ = std::mem::size_of::<ProgramContext>();
    }
}
