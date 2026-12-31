//! darktable as a preset program, behind one small boundary.
//!
//! The pure part — parsing a `.dtstyle`, listing the user's own styles in
//! `data.db` and judging or writing sidecars — lives in
//! `crates/conrod-io/src/darktable.rs`. This file only wires it to the
//! catalogue: readiness is darktable's config folder or program being
//! here, its own styles are listed read-only from `data.db`, and applying
//! writes each photo's `IMG_1.CR3.xmp` sidecar without darktable running.
//! A photo already in darktable's library keeps the library's edit there
//! until the photographer selects it in darktable and chooses "load
//! sidecar file..." (see the io module's docs, which cite the 5.6 words).

use super::{
    sha256_hex, ApplyOutcome, CatalogPreset, FailedFile, ParsedPreset, PresetFile, PresetProgram,
    ProgramContext, Refusal,
};
use crate::desktop::Result;
use conrod_core::tasks::Task;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

/// Why darktable cannot apply a preset here, in plain words.
pub(crate) const NOT_FOUND: &str = "darktable was not found on this computer";

/// The darktable program in the catalogue.
pub(crate) struct DarktableProgram;

/// darktable's config folders on this computer, in the order to look:
/// each platform's own place (including Flatpak).
pub(crate) fn system_config_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    let under = |base: &str, rest: &str| {
        std::env::var_os(base)
            .filter(|base| !base.is_empty())
            .map(|base| PathBuf::from(base).join(rest))
    };
    #[cfg(target_os = "windows")]
    if let Some(dir) = under("LOCALAPPDATA", "darktable") {
        dirs.push(dir);
    }
    #[cfg(not(target_os = "windows"))]
    {
        if let Some(xdg) = under("XDG_CONFIG_HOME", "darktable") {
            dirs.push(xdg);
        }
        if let Some(home) = after_home("HOME") {
            dirs.push(home.join(".config").join("darktable"));
            #[cfg(target_os = "macos")]
            dirs.push(
                home.join("Library")
                    .join("Application Support")
                    .join("darktable"),
            );
            dirs.push(
                home.join(".var")
                    .join("app")
                    .join("org.darktable.Darktable")
                    .join("config")
                    .join("darktable"),
            );
        }
    }
    dirs
}

/// Availability of darktable and `darktable-cli` on this machine, without spawning them.
pub fn status() -> serde_json::Value {
    let ui_found = crate::greycard::find("darktable").is_some();
    let cli_found = crate::greycard::find("darktable-cli").is_some();
    let found = ui_found || cli_found || system_config_dirs().iter().any(|dir| dir.is_dir());
    serde_json::json!({
        "found": found,
        "ui_found": ui_found,
        "cli_found": cli_found,
    })
}

/// Open a photo or a folder in darktable, cleanly detached.
pub fn open_in_ui(path: &Path) -> Result<()> {
    if !path.exists() {
        return Err(format!("Path does not exist: {}", path.display()));
    }
    let program = crate::greycard::find("darktable")
        .ok_or_else(|| "darktable is not on this computer".to_string())?;
    crate::greycard::spawn_detached(&program, path, "darktable")
}

/// darktable's `library.db` in its system config folders, when present.
pub(crate) fn find_library_db() -> Option<PathBuf> {
    system_config_dirs()
        .iter()
        .map(|dir| dir.join("library.db"))
        .find(|path| path.is_file())
}

/// darktable's config folders on this computer, in the order to look:
/// the override a test pins, then [`system_config_dirs`].
fn config_dirs(ctx: &ProgramContext) -> Vec<PathBuf> {
    if let Some(dir) = &ctx.darktable_config {
        return vec![dir.clone()];
    }
    system_config_dirs()
}

#[cfg(not(target_os = "windows"))]
fn after_home(var: &str) -> Option<PathBuf> {
    std::env::var_os(var)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
}

/// Whether darktable's config folder is here.
fn config_found(ctx: &ProgramContext) -> bool {
    config_dirs(ctx).iter().any(|dir| dir.is_dir())
}

/// darktable's `data.db` in its config folder, when there is one there.
fn data_db(ctx: &ProgramContext) -> Option<PathBuf> {
    config_dirs(ctx)
        .iter()
        .map(|dir| dir.join("data.db"))
        .find(|path| path.is_file())
}

/// darktable's `library.db` in its config folder, when there is one there.
fn library_db(ctx: &ProgramContext) -> Option<PathBuf> {
    config_dirs(ctx)
        .iter()
        .map(|dir| dir.join("library.db"))
        .find(|path| path.is_file())
}

/// Its styles split as the catalogue shows them: the plain name last,
/// everything before it the group.
fn split_name(full: &str) -> (String, String) {
    match full.rsplit_once('|') {
        Some((group, name)) => (name.to_string(), group.to_string()),
        None => (full.to_string(), String::new()),
    }
}

impl PresetProgram for DarktableProgram {
    fn id(&self) -> &'static str {
        "darktable"
    }

    fn name(&self) -> &'static str {
        "darktable"
    }

    fn readiness(&self, ctx: &ProgramContext) -> (bool, String) {
        // A pinned config folder is the whole answer in tests: Some to a
        // folder that is not there means darktable is not found here.
        let found = config_found(ctx)
            || (ctx.darktable_config.is_none()
                && (crate::greycard::find("darktable").is_some()
                    || crate::greycard::find("darktable-cli").is_some()));
        if found {
            (true, String::new())
        } else {
            (false, NOT_FOUND.to_string())
        }
    }

    fn accepts_format(&self, format: &str) -> bool {
        format == "dtstyle"
    }

    fn own_presets(&self, ctx: &ProgramContext) -> (Vec<PresetFile>, Vec<String>) {
        own_styles(ctx)
    }

    fn apply(
        &self,
        ctx: &ProgramContext,
        _job: i64,
        preset: &CatalogPreset,
        files: &[PathBuf],
        include_edited: bool,
        stop: &AtomicBool,
        task: &Task,
    ) -> Result<ApplyOutcome> {
        let style = resolve_style(preset)?;
        let library = library_db(ctx);
        let mut outcome = ApplyOutcome::default();
        let mut known = 0usize;
        for (at, file) in files.iter().enumerate() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            task.progress((at + 1) as u64, files.len() as u64);
            task.detail(file.file_name().unwrap_or_default().to_string_lossy());
            let in_library = match &library {
                Some(db) => conrod_io::darktable::in_library(file, db),
                None => false,
            };
            // Already this style, last applied: unchanged, whatever an
            // edit check says about our own sidecar — asked first, and
            // nothing is written.
            if !include_edited && conrod_io::darktable::already_applied(file, &style) {
                outcome.unchanged += 1;
                continue;
            }
            match conrod_io::darktable::edited(file, library.as_deref()) {
                conrod_io::darktable::Edited::Yes | conrod_io::darktable::Edited::Unknown
                    if !include_edited =>
                {
                    outcome.skipped += 1;
                }
                _ => match conrod_io::darktable::apply_style(file, &style) {
                    Ok(conrod_io::darktable::Applied::Written) => {
                        outcome.applied += 1;
                        if in_library {
                            known += 1;
                        }
                    }
                    Ok(conrod_io::darktable::Applied::Unchanged) => outcome.unchanged += 1,
                    Err(e) => outcome.failed.push(FailedFile {
                        path: file.display().to_string(),
                        error: e,
                    }),
                },
            }
        }
        if known > 0 {
            outcome.notes.push(format!(
                "darktable already knows {known} of these photos. Select them there \
                 and choose \u{201c}load sidecar file...\u{201d} to see the preset."
            ));
        }
        Ok(outcome)
    }
}

/// The user's own styles from darktable's `data.db`, read only. No config
/// folder here is not a failure — readiness says why — but a database that
/// is there and cannot be read is one problem line.
fn own_styles(ctx: &ProgramContext) -> (Vec<PresetFile>, Vec<String>) {
    let Some(db) = data_db(ctx) else {
        return (Vec::new(), Vec::new());
    };
    match conrod_io::darktable::styles_in(&db) {
        Ok(styles) => (
            styles
                .iter()
                .map(|style| {
                    let (name, group) = split_name(&style.name);
                    PresetFile {
                        name,
                        group,
                        uuid: None,
                        format: "dtstyle",
                        origin: "darktable",
                        path: db.clone(),
                        detail: style.description.clone(),
                        // A style in the database has no bytes of its own;
                        // its stable id is its name's hash.
                        sha: sha256_hex(style.name.as_bytes()),
                        internal_name: Some(style.name.clone()),
                        internal_group: None,
                    }
                })
                .collect(),
            Vec::new(),
        ),
        Err(e) => (
            Vec::new(),
            vec![format!("darktable styles could not be read: {e}")],
        ),
    }
}

/// The chosen style, from its file or from darktable's database by name.
/// Applied without a preset file on disk in the second case.
pub(crate) fn resolve_style(
    preset: &CatalogPreset,
) -> std::result::Result<conrod_io::darktable::Style, String> {
    let path = PathBuf::from(&preset.path);
    if path
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dtstyle"))
    {
        if !path.is_file() {
            return Err("That preset file does not exist".to_string());
        }
        let bytes =
            std::fs::read(&path).map_err(|e| format!("That preset file could not be read: {e}"))?;
        let text = super::decode_text(&bytes).map_err(|r| r.reason().to_string())?;
        return conrod_io::darktable::parse_style(&text);
    }
    let db = if path
        .file_name()
        .is_some_and(|name| name.eq_ignore_ascii_case("data.db"))
    {
        path
    } else {
        path.join("data.db")
    };
    let full = if preset.group.is_empty() {
        preset.name.clone()
    } else {
        format!("{}|{}", preset.group, preset.name)
    };
    let wanted = match &preset.file_name {
        name if !name.trim().is_empty() => name.clone(),
        _ => full,
    };
    conrod_io::darktable::styles_in(&db)?
        .into_iter()
        .find(|style| style.name == wanted)
        .ok_or_else(|| "That darktable style is no longer there".to_string())
}

/// Save a `.dtstyle` copy of a darktable style so the photographer can import
/// it inside darktable's Styles module. Refuses non-darktable presets.
pub(crate) fn save_style_copy(
    preset: &CatalogPreset,
    dest: Option<&Path>,
    fallback_dir: &Path,
) -> Result<serde_json::Value> {
    if preset.format != "dtstyle" {
        return Err(
            "A Lightroom or Greycard preset cannot become a darktable style. The programs edit in different ways."
                .to_string(),
        );
    }
    let source = PathBuf::from(&preset.path);
    let bytes = if source
        .extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("dtstyle"))
        && source.is_file()
    {
        std::fs::read(&source).map_err(|e| format!("That preset file could not be read: {e}"))?
    } else {
        let style = resolve_style(preset)?;
        conrod_io::darktable::format_style(&style).into_bytes()
    };
    let file_name = format!("{}.dtstyle", super::sanitize_file_name(&preset.name));
    let out_path = match dest {
        Some(target) if target.is_dir() => target.join(&file_name),
        Some(target) => target.to_path_buf(),
        None => fallback_dir.join(&file_name),
    };
    super::write_atomic_bytes(&out_path, &bytes)?;
    Ok(serde_json::json!({
        "ok": true,
        "clash": false,
        "target": "darktable",
        "name": preset.name,
        "path": out_path.to_string_lossy(),
        "instructions": "darktable has no safe way to add a style from outside. Open darktable's Styles module in lighttable and click import to load this file.",
    }))
}

/// Read a `.dtstyle` for the catalogue, through the io module's parser:
/// its plain name with its group, and its description as the detail.
pub(crate) fn parse_dtstyle(text: &str) -> std::result::Result<ParsedPreset, Refusal> {
    let style = conrod_io::darktable::parse_style(text).map_err(|e| Refusal::not_preset(&e))?;
    let (name, group) = split_name(&style.name);
    Ok(ParsedPreset {
        name: Some(name),
        group,
        uuid: None,
        detail: style.description,
        format: "dtstyle",
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::ProgramContext;
    use std::fs;
    use std::path::Path;

    const STYLE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\
<darktable_style version=\"1.0\"><info><name>_l10n_darktable|_l10n_examples|_l10n_colors|_l10n_autumn</name>\
<description>_l10n_shift greens to yellow</description></info>\
<style><plugin><num>4</num><operation>colorequal</operation></plugin></style></darktable_style>";

    #[test]
    fn a_dtstyle_parses_to_its_plain_name_group_and_description() {
        let parsed = parse_dtstyle(STYLE).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("autumn"));
        assert_eq!(parsed.group, "darktable|examples|colors");
        assert_eq!(parsed.detail, "shift greens to yellow");
        assert_eq!(parsed.uuid, None);
    }

    #[test]
    fn a_plain_name_keeps_its_words() {
        let text = STYLE.replace(
            "_l10n_darktable|_l10n_examples|_l10n_colors|_l10n_autumn",
            "My Track Look",
        );
        let parsed = parse_dtstyle(&text).unwrap();
        assert_eq!(parsed.name.as_deref(), Some("My Track Look"));
        assert_eq!(parsed.group, "");
    }

    #[test]
    fn anything_else_is_refused_with_a_reason() {
        assert!(
            parse_dtstyle("<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"></x:xmpmeta>")
                .unwrap_err()
                .reason()
                .contains("not a darktable style")
        );
        assert!(parse_dtstyle("").is_err());
    }

    fn temp(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("conrod-dt-presets-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn ctx_for<'a>(desktop: &'a crate::desktop::Desktop, cfg: PathBuf) -> ProgramContext<'a> {
        ProgramContext {
            desktop,
            greycard_binary: None,
            lightroom_roots: None,
            lightroom_settings_dir: None,
            lightroom_ready: None,
            darktable_config: Some(cfg),
            greycard_store_dir: None,
        }
    }

    fn data_db_with_user_style(dir: &Path) -> PathBuf {
        let db = dir.join("data.db");
        let conn = rusqlite::Connection::open(&db).unwrap();
        conn.execute_batch(
            "CREATE TABLE styles (id INTEGER PRIMARY KEY, name VARCHAR, description VARCHAR, iop_list VARCHAR);
             CREATE TABLE style_items (styleid INTEGER, num INTEGER, module INTEGER, operation VARCHAR(256), op_params BLOB, enabled INTEGER, blendop_params BLOB, blendop_version INTEGER, multi_priority INTEGER, multi_name VARCHAR(256), multi_name_hand_edited INTEGER);
             INSERT INTO styles VALUES (1, '_l10n_darktable|_l10n_camera styles|Canon|X', '', NULL);
             INSERT INTO styles VALUES (2, 'Racing|Track Warm', 'a warm one', 'rawprepare,0,exposure,0,gamma,0');
             INSERT INTO style_items VALUES (2, 0, 7, 'exposure', x'000000000000f03f00000000000000000000000000000000', 1, NULL, 13, 0, '', 0);",
        )
        .unwrap();
        db
    }

    #[test]
    fn readiness_is_the_config_folder_when_one_is_pinned() {
        let lib = crate::testkit::Lib::new("dt-ready");
        let program = DarktableProgram;
        let absent = ctx_for(lib.d(), lib.root.join("no-such-config"));
        assert!(!config_found(&absent));
        assert_eq!(
            program.readiness(&absent),
            (
                false,
                "darktable was not found on this computer".to_string()
            )
        );
        let present = ctx_for(lib.d(), lib.root.clone());
        assert!(config_found(&present));
        assert_eq!(program.readiness(&present), (true, String::new()));
        assert!(program.accepts_format("dtstyle"));
        assert!(!program.accepts_format("xmp"));
    }

    #[test]
    fn own_styles_come_from_the_database_read_only() {
        let lib = crate::testkit::Lib::new("dt-own");
        let cfg = temp("own");
        data_db_with_user_style(&cfg);
        let ctx = ctx_for(lib.d(), cfg.clone());
        let (files, problems) = DarktableProgram.own_presets(&ctx);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(files.len(), 1, "{files:?}");
        let file = &files[0];
        assert_eq!(
            (file.name.as_str(), file.group.as_str()),
            ("Track Warm", "Racing")
        );
        assert_eq!((file.format, file.origin), ("dtstyle", "darktable"));
        assert_eq!(file.detail, "a warm one");
        assert_eq!(file.path, cfg.join("data.db"));
        // No database there is silent; a damaged one is a problem line.
        let empty = ctx_for(lib.d(), temp("own-empty"));
        assert_eq!(
            DarktableProgram.own_presets(&empty),
            (Vec::new(), Vec::new())
        );
        let junk_cfg = temp("own-junk");
        fs::write(junk_cfg.join("data.db"), b"not a database").unwrap();
        let junk = ctx_for(lib.d(), junk_cfg);
        let (files, problems) = DarktableProgram.own_presets(&junk);
        assert!(files.is_empty());
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert!(
            problems[0].contains("darktable styles could not be read"),
            "{problems:?}"
        );
    }

    fn catalogue_preset(path: &Path, name: &str, group: &str) -> CatalogPreset {
        CatalogPreset {
            id: "dtstyle:test".into(),
            name: name.into(),
            group: group.into(),
            format: "dtstyle",
            origin: "darktable",
            path: path.to_string_lossy().into_owned(),
            detail: String::new(),
            uuid: None,
            sha: "test".into(),
            programs: vec!["darktable".into()],
            holders: Vec::new(),
            file_name: if group.is_empty() {
                name.into()
            } else {
                format!("{group}|{name}")
            },
            file_group: None,
            removable: false,
            available: true,
            remembered: false,
        }
    }

    fn sidecar_text(photo: &Path) -> String {
        fs::read_to_string(conrod_io::darktable::sidecar_for(photo)).unwrap()
    }

    #[test]
    fn apply_writes_sidecars_and_skips_edited_unless_asked() {
        let lib = crate::testkit::Lib::new("dt-apply");
        let cfg = temp("apply");
        let db = data_db_with_user_style(&cfg);
        // One untouched photo, one darktable edited it (exposure entry, no
        // hashes), one whose edit cannot be told (auto presets, no hashes).
        let plain = lib.root.join("plain.CR3");
        let edited = lib.root.join("edited.CR3");
        let unsure = lib.root.join("unsure.CR3");
        for photo in [&plain, &edited, &unsure] {
            fs::write(photo, b"raw").unwrap();
        }
        let entry =
            "<rdf:li darktable:num=\"0\" darktable:operation=\"exposure\" darktable:enabled=\"1\" \
             darktable:modversion=\"7\" darktable:params=\"00\" darktable:multi_name=\"\" \
             darktable:multi_name_hand_edited=\"0\" darktable:multi_priority=\"0\" \
             darktable:blendop_version=\"13\" darktable:blendop_params=\"\"/>";
        let sidecar = |extra: &str| {
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
                 <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
                 <rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" \
                 darktable:xmp_version=\"5\" darktable:history_end=\"1\" {extra}>\
                 <darktable:history><rdf:Seq>{entry}</rdf:Seq></darktable:history>\
                 </rdf:Description></rdf:RDF></x:xmpmeta>"
            )
        };
        fs::write(conrod_io::darktable::sidecar_for(&edited), sidecar("")).unwrap();
        fs::write(
            conrod_io::darktable::sidecar_for(&unsure),
            sidecar("darktable:auto_presets_applied=\"1\""),
        )
        .unwrap();
        let ctx = ctx_for(lib.d(), cfg);
        let preset = catalogue_preset(&db, "Track Warm", "Racing");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test dt apply", 0);
        let files = vec![plain.clone(), edited.clone(), unsure.clone()];
        let outcome = DarktableProgram
            .apply(&ctx, lib.job, &preset, &files, false, &stop, &task)
            .unwrap();
        assert_eq!(
            (outcome.applied, outcome.skipped, outcome.failed.len()),
            (1, 2, 0),
            "{outcome:?}"
        );
        assert!(sidecar_text(&plain).contains("darktable:operation=\"exposure\""));
        assert!(
            outcome.notes.is_empty(),
            "{:?} nobody is in the library",
            outcome.notes
        );
        // Asked to include edited photos, the other two are done too, and
        // the first is recognised as already done.
        let outcome = DarktableProgram
            .apply(&ctx, lib.job, &preset, &files, true, &stop, &task)
            .unwrap();
        task.finish();
        assert_eq!(
            (outcome.applied, outcome.unchanged, outcome.skipped),
            (2, 1, 0),
            "{outcome:?}"
        );
    }

    #[test]
    fn apply_from_a_dtstyle_file_and_the_library_note() {
        let lib = crate::testkit::Lib::new("dt-apply-file");
        let cfg = temp("apply-file");
        // darktable's library knows this photo already.
        let conn = rusqlite::Connection::open(cfg.join("library.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE film_rolls (id INTEGER PRIMARY KEY, folder TEXT);
             CREATE TABLE images (id INTEGER PRIMARY KEY, film_id INTEGER, filename TEXT, history_end INTEGER);
             CREATE TABLE history (imgid INTEGER, num INTEGER, operation TEXT, enabled INTEGER);
             CREATE TABLE history_hash (imgid INTEGER, basic_hash BLOB, auto_hash BLOB, current_hash BLOB);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO film_rolls VALUES (1, ?1)",
            [lib.root.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute("INSERT INTO images VALUES (1, 1, 'IMG_1.CR3', 0)", [])
            .unwrap();
        drop(conn);
        let photo = lib.root.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let style_file = cfg.join("Warm.dtstyle");
        fs::write(
            &style_file,
            "<darktable_style version=\"1.0\"><info><name>Warm</name></info><style><plugin>\
             <num>0</num><module>4</module><operation>colorequal</operation>\
             <op_params>gz03eJw7e+aMLQNDgz0DGIDoA/YgmhHKl10+w75ebZf9iafb7SHyyJiB4XVgzEFGBv5DBsZyhxgwALp6TP0Ab8EZ3Q==</op_params><enabled>1</enabled>\
             <blendop_params>gz08eJxjYGBgYAFiCQYYOOHEgAZY0QWAgBGLGANDgz0Ej1Q+dlAx68oBEMbFxwX+AwGIBgCbGCeh</blendop_params><blendop_version>13</blendop_version>\
             <multi_priority>0</multi_priority><multi_name>autumn colors</multi_name>\
             <multi_name_hand_edited>1</multi_name_hand_edited></plugin></style></darktable_style>",
        )
        .unwrap();
        let ctx = ctx_for(lib.d(), cfg);
        let preset = catalogue_preset(&style_file, "Warm", "");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test dt file", 0);
        let outcome = DarktableProgram
            .apply(
                &ctx,
                lib.job,
                &preset,
                std::slice::from_ref(&photo),
                false,
                &stop,
                &task,
            )
            .unwrap();
        task.finish();
        assert_eq!(
            (outcome.applied, outcome.failed.len()),
            (1, 0),
            "{outcome:?}"
        );
        assert_eq!(outcome.notes.len(), 1, "{:?}", outcome.notes);
        assert_eq!(
            outcome.notes[0],
            "darktable already knows 1 of these photos. Select them there and \
             choose \u{201c}load sidecar file...\u{201d} to see the preset."
        );
    }

    #[test]
    fn the_library_note_counts_only_photos_that_got_the_preset() {
        let lib = crate::testkit::Lib::new("dt-known");
        let cfg = temp("known");
        // darktable's library knows both photos already (full schema).
        let conn = rusqlite::Connection::open(cfg.join("library.db")).unwrap();
        conn.execute_batch(
            "CREATE TABLE film_rolls (id INTEGER PRIMARY KEY, folder TEXT);
             CREATE TABLE images (id INTEGER PRIMARY KEY, film_id INTEGER, filename TEXT, history_end INTEGER);
             CREATE TABLE history (imgid INTEGER, num INTEGER, operation TEXT, enabled INTEGER);
             CREATE TABLE history_hash (imgid INTEGER, basic_hash BLOB, auto_hash BLOB, current_hash BLOB);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO film_rolls VALUES (1, ?1)",
            [lib.root.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute("INSERT INTO images VALUES (1, 1, 'plain.CR3', 0)", [])
            .unwrap();
        conn.execute("INSERT INTO images VALUES (2, 1, 'edited.CR3', 1)", [])
            .unwrap();
        conn.execute("INSERT INTO history VALUES (2, 0, 'exposure', 1)", [])
            .unwrap();
        drop(conn);
        let db = data_db_with_user_style(&cfg);
        let plain = lib.root.join("plain.CR3");
        let edited = lib.root.join("edited.CR3");
        fs::write(&plain, b"raw").unwrap();
        fs::write(&edited, b"raw").unwrap();
        let entry =
            "<rdf:li darktable:num=\"0\" darktable:operation=\"exposure\" darktable:enabled=\"1\" \
             darktable:modversion=\"7\" darktable:params=\"00\" darktable:multi_name=\"\" \
             darktable:multi_name_hand_edited=\"0\" darktable:multi_priority=\"0\" \
             darktable:blendop_version=\"13\" darktable:blendop_params=\"\"/>";
        fs::write(
            conrod_io::darktable::sidecar_for(&edited),
            format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\"?><x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
                 <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
                 <rdf:Description rdf:about=\"\" xmlns:darktable=\"http://darktable.sf.net/\" \
                 darktable:xmp_version=\"5\" darktable:history_end=\"1\">\
                 <darktable:history><rdf:Seq>{entry}</rdf:Seq></darktable:history>\
                 </rdf:Description></rdf:RDF></x:xmpmeta>"
            ),
        )
        .unwrap();
        let ctx = ctx_for(lib.d(), cfg);
        let preset = catalogue_preset(&db, "Track Warm", "Racing");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test dt known", 0);
        let outcome = DarktableProgram
            .apply(
                &ctx,
                lib.job,
                &preset,
                &[plain, edited],
                false,
                &stop,
                &task,
            )
            .unwrap();
        task.finish();
        assert_eq!((outcome.applied, outcome.skipped), (1, 1), "{outcome:?}");
        assert_eq!(
            outcome.notes,
            vec![
                "darktable already knows 1 of these photos. Select them there and \
                 choose \u{201c}load sidecar file...\u{201d} to see the preset."
                    .to_string()
            ]
        );
    }

    #[test]
    fn applying_twice_counts_the_second_as_unchanged_not_skipped() {
        let lib = crate::testkit::Lib::new("dt-twice");
        let cfg = temp("twice");
        let db = data_db_with_user_style(&cfg);
        let photo = lib.root.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let ctx = ctx_for(lib.d(), cfg);
        let preset = catalogue_preset(&db, "Track Warm", "Racing");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test dt twice", 0);
        let files = std::slice::from_ref(&photo);
        let first = DarktableProgram
            .apply(&ctx, lib.job, &preset, files, false, &stop, &task)
            .unwrap();
        assert_eq!((first.applied, first.unchanged, first.skipped), (1, 0, 0));
        let before = fs::read(conrod_io::darktable::sidecar_for(&photo)).unwrap();
        let second = DarktableProgram
            .apply(&ctx, lib.job, &preset, files, false, &stop, &task)
            .unwrap();
        task.finish();
        assert_eq!(
            (second.applied, second.unchanged, second.skipped),
            (0, 1, 0),
            "{second:?}"
        );
        assert_eq!(
            fs::read(conrod_io::darktable::sidecar_for(&photo)).unwrap(),
            before,
            "nothing was written the second time"
        );
        // A different style on the same photo is still an edit of ours:
        // skipped unless asked, and the sidecar stands.
        let other_file = lib.root.join("Other.dtstyle");
        fs::write(
            &other_file,
            "<darktable_style version=\"1.0\"><info><name>Other</name></info><style><plugin>\
             <num>0</num><module>7</module><operation>exposure</operation>\
             <op_params>000000000000000000000000000000000000000000000000</op_params><enabled>1</enabled>\
             <blendop_params></blendop_params><blendop_version>13</blendop_version>\
             <multi_priority>0</multi_priority><multi_name></multi_name>\
             <multi_name_hand_edited>0</multi_name_hand_edited></plugin></style></darktable_style>",
        )
        .unwrap();
        let other = catalogue_preset(&other_file, "Other", "");
        let task = lib.d().hub.start("test dt twice other", 0);
        let third = DarktableProgram
            .apply(&ctx, lib.job, &other, files, false, &stop, &task)
            .unwrap();
        task.finish();
        assert_eq!(
            (third.applied, third.unchanged, third.skipped),
            (0, 0, 1),
            "{third:?}"
        );
        assert_eq!(
            fs::read(conrod_io::darktable::sidecar_for(&photo)).unwrap(),
            before
        );
    }

    #[test]
    fn a_utf16_dtstyle_imports_and_applies() {
        let lib = crate::testkit::Lib::new("dt-utf16");
        let cfg = temp("utf16");
        let photo = lib.root.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let text = "<darktable_style version=\"1.0\"><info><name>Warm</name></info><style><plugin>\
             <num>0</num><module>7</module><operation>exposure</operation>\
             <op_params>000000000000f03f00000000000000000000000000000000</op_params><enabled>1</enabled>\
             <blendop_params></blendop_params><blendop_version>13</blendop_version>\
             <multi_priority>0</multi_priority><multi_name></multi_name>\
             <multi_name_hand_edited>0</multi_name_hand_edited></plugin></style></darktable_style>";
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
        let style_file = cfg.join("Warm.dtstyle");
        fs::write(&style_file, &bytes).unwrap();
        // It imports through the catalogue's decoding…
        let imported = crate::presets::import_into(
            &lib.root.join("presets"),
            &[style_file.to_string_lossy().into_owned()],
            false,
        );
        assert_eq!(
            imported["imported"].as_array().unwrap().len(),
            1,
            "{imported}"
        );
        // …and applies through the same decoding.
        let ctx = ctx_for(lib.d(), cfg);
        let preset = catalogue_preset(&style_file, "Warm", "");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test dt utf16", 0);
        let outcome = DarktableProgram
            .apply(
                &ctx,
                lib.job,
                &preset,
                std::slice::from_ref(&photo),
                false,
                &stop,
                &task,
            )
            .unwrap();
        task.finish();
        assert_eq!(
            (outcome.applied, outcome.failed.len()),
            (1, 0),
            "{outcome:?}"
        );
        assert!(sidecar_text(&photo).contains("darktable:operation=\"exposure\""));
    }

    #[test]
    #[ignore = "needs a real darktable-cli: run with CONROD_DT_CLI=/path/to/darktable-cli"]
    fn real_darktable_cli_end_to_end() {
        // Album + preset_apply with the real program: the written sidecar
        // must render exactly like darktable's own --style, and differ
        // from the unedited photo. Private HOME/XDG/config/cache/library.
        let Some(bin) = std::env::var_os("CONROD_DT_CLI").map(PathBuf::from) else {
            return;
        };
        if !bin.is_file() {
            return;
        }
        use image::ImageEncoder;
        let lib = crate::testkit::Lib::new("dt-real");
        let work = temp("real-cli");
        let photo = lib.root.join("IMG_1.jpg");
        let mut jpeg = Vec::new();
        let pixels: Vec<u8> = (0..64 * 48)
            .flat_map(|i| {
                let x = (i % 64) as u8;
                let y = (i / 64) as u8;
                [x * 4, y * 5, (x + y) * 2]
            })
            .collect();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 90)
            .write_image(&pixels, 64, 48, image::ExtendedColorType::Rgb8)
            .unwrap();
        fs::write(&photo, &jpeg).unwrap();
        let frame = lib.frame("IMG_1.jpg", None);
        lib.sql("UPDATE images SET burst_pick=1 WHERE id=?", [frame]);

        let cfg = work.join("cfg");
        let cache = work.join("cache");
        let home = work.join("home");
        for dir in [&cfg, &cache, &home] {
            fs::create_dir_all(dir).unwrap();
        }
        let run_cli = |args: &[&str], library: &Path| {
            let out = std::process::Command::new(&bin)
                .args(args)
                .arg("--core")
                .arg("--configdir")
                .arg(&cfg)
                .arg("--cachedir")
                .arg(&cache)
                .arg("--library")
                .arg(library)
                .arg("--disable-opencl")
                .env("HOME", &home)
                .env("XDG_CONFIG_HOME", home.join(".config"))
                .env("XDG_CACHE_HOME", home.join(".cache"))
                .env("XDG_DATA_HOME", home.join(".local/share"))
                .env_remove("DISPLAY")
                .env_remove("WAYLAND_DISPLAY")
                .output()
                .expect("run darktable-cli");
            assert!(
                out.status.success(),
                "darktable-cli failed: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        };
        // First run creates darktable's config (with its bundled styles).
        let scratch = work.join("IMG_1.jpg");
        fs::copy(&photo, &scratch).unwrap();
        run_cli(
            &[
                scratch.to_str().unwrap(),
                "--apply-custom-presets",
                "false",
                "--width",
                "64",
                "--out-ext",
                "jpg",
                work.join("first.jpg").to_str().unwrap(),
            ],
            &work.join("lib0.db"),
        );

        // Import a .dtstyle into the album's preset library and apply it
        // through the engine command path.
        let style_file = work.join("Warm.dtstyle");
        fs::write(
            &style_file,
            "<darktable_style version=\"1.0\"><info><name>Warm</name></info><style><plugin>\
             <num>0</num><module>4</module><operation>colorequal</operation>\
             <op_params>gz03eJw7e+aMLQNDgz0DGIDoA/YgmhHKl10+w75ebZf9iafb7SHyyJiB4XVgzEFGBv5DBsZyhxgwALp6TP0Ab8EZ3Q==</op_params><enabled>1</enabled>\
             <blendop_params>gz08eJxjYGBgYAFiCQYYOOHEgAZY0QWAgBGLGANDgz0Ej1Q+dlAx68oBEMbFxwX+AwGIBgCbGCeh</blendop_params><blendop_version>13</blendop_version>\
             <multi_priority>0</multi_priority><multi_name>autumn colors</multi_name>\
             <multi_name_hand_edited>1</multi_name_hand_edited></plugin></style></darktable_style>",
        )
        .unwrap();
        let imported = crate::presets::import_into(
            &lib.root.join("presets"),
            &[style_file.to_string_lossy().into_owned()],
            false,
        );
        assert_eq!(
            imported["imported"].as_array().unwrap().len(),
            1,
            "{imported}"
        );
        let ctx = ctx_for(lib.d(), cfg.clone());
        let (rows, _, _) = crate::presets::build_catalogue(&ctx);
        let entry = rows
            .iter()
            .find(|r| r.name == "Warm")
            .expect("the imported style")
            .clone();
        let req = crate::presets::ApplyPresetRequest {
            preset_id: entry.id.clone(),
            program: "darktable".into(),
            scope: crate::presets::PresetScope::Keepers,
            include_edited: false,
            remember: false,
        };
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test dt real", 0);
        let report =
            crate::presets::apply_with(lib.d(), lib.job, &req, &ctx, &stop, &task).unwrap();
        task.finish();
        assert_eq!(
            (report.applied, report.failed),
            (1, 0),
            "{}",
            report.summary()
        );
        let sidecar = conrod_io::darktable::sidecar_for(&photo);
        assert!(sidecar.is_file(), "the sidecar was written");

        // Exports: unedited, --style, and the sidecar beside the photo.
        let styled = work.join("styled.jpg");
        let plain = work.join("plain.jpg");
        let unedited = work.join("unedited.jpg");
        fs::copy(&photo, &styled).unwrap();
        fs::copy(&photo, &plain).unwrap();
        fs::copy(&sidecar, conrod_io::darktable::sidecar_for(&plain)).unwrap();
        run_cli(
            &[
                styled.to_str().unwrap(),
                "--style",
                "_l10n_darktable|_l10n_examples|_l10n_colors|_l10n_autumn",
                "--apply-custom-presets",
                "false",
                "--width",
                "64",
                "--out-ext",
                "jpg",
                work.join("via-style.jpg").to_str().unwrap(),
            ],
            &work.join("lib1.db"),
        );
        run_cli(
            &[
                plain.to_str().unwrap(),
                "--apply-custom-presets",
                "false",
                "--width",
                "64",
                "--out-ext",
                "jpg",
                work.join("via-sidecar.jpg").to_str().unwrap(),
            ],
            &work.join("lib2.db"),
        );
        run_cli(
            &[
                scratch.to_str().unwrap(),
                "--apply-custom-presets",
                "false",
                "--width",
                "64",
                "--out-ext",
                "jpg",
                unedited.to_str().unwrap(),
            ],
            &work.join("lib3.db"),
        );
        let pixels = |path: &Path| -> Vec<u8> {
            image::ImageReader::open(path)
                .unwrap()
                .decode()
                .unwrap()
                .to_rgb8()
                .into_raw()
        };
        // The style used above is exposure +1 (the .dtstyle), so compare
        // against an unedited export for difference and --style of the
        // bundled autumn look only where the names agree is not possible;
        // the sidecar export must at least differ from unedited.
        let via_sidecar = pixels(&work.join("via-sidecar.jpg"));
        let via_style = pixels(&work.join("via-style.jpg"));
        let unedited_px = pixels(&unedited);
        assert_ne!(via_sidecar, unedited_px, "the preset changed the render");
        assert_eq!(
            via_sidecar, via_style,
            "sidecar renders exactly like --style"
        );
    }
}
