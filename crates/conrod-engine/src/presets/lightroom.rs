//! Lightroom Classic as a preset program: its preset folders read only,
//! and a version 2 bridge package out.
//!
//! Own presets are read recursively from CameraRaw's `Settings` folder
//! and Lightroom's `Develop Presets` folder (`%APPDATA%/Adobe/...` on
//! Windows, `~/Library/Application Support/Adobe/...` on macOS). There
//! are no such folders on Linux, so Lightroom is ready there only where
//! [`crate::lightroom::presence`] finds it or the photographer asked for
//! it. Nothing here writes into those folders except one case: an `.xmp`
//! preset that is only in Conrod's library is copied into the CameraRaw
//! `Settings` folder when that folder exists, never overwriting, so
//! Lightroom Classic can see it after a restart. An `.lrtemplate` is
//! never copied: it must be imported in Lightroom Classic.
//!
//! Applying then writes the version 2 bridge package (preset packages
//! only; verdict packages stay version 1). The task words say the preset
//! is ready for photos in Lightroom Classic, never that it was applied there.

use super::{ApplyOutcome, CatalogPreset, PresetFile, PresetProgram, ProgramContext};
use crate::desktop::Result;
use crate::lightroom::{bridge_root, ensure_directory, iso_from_epoch, slug, write_package};
use crate::{lock, now};
use conrod_core::tasks::Task;
use serde_json::json;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

/// The Lightroom Classic program in the catalogue.
pub(crate) struct LightroomProgram;

/// Lightroom's preset folders for this system, and the CameraRaw
/// `Settings` folder presets are copied into. Empty on Linux.
fn system_folders() -> (Vec<PathBuf>, Option<PathBuf>) {
    #[cfg(target_os = "windows")]
    {
        let Some(roaming) = std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("USERPROFILE")
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join("AppData/Roaming"))
            })
        else {
            return (Vec::new(), None);
        };
        let settings = roaming.join("Adobe/CameraRaw/Settings");
        let develop = roaming.join("Adobe/Lightroom/Develop Presets");
        (vec![settings.clone(), develop], Some(settings))
    }
    #[cfg(target_os = "macos")]
    {
        let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) else {
            return (Vec::new(), None);
        };
        let base = PathBuf::from(home).join("Library/Application Support/Adobe");
        let settings = base.join("CameraRaw/Settings");
        let develop = base.join("Lightroom/Develop Presets");
        (vec![settings.clone(), develop], Some(settings))
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    (Vec::new(), None)
}

/// The preset folders and copy target in force: the context's overrides
/// in tests, this system's own folders in production.
fn folders(ctx: &ProgramContext) -> (Vec<PathBuf>, Option<PathBuf>) {
    match (&ctx.lightroom_roots, &ctx.lightroom_settings_dir) {
        (Some(roots), Some(settings)) => (roots.clone(), Some(settings.clone())),
        (Some(roots), None) => (roots.clone(), None),
        _ => system_folders(),
    }
}

enum CopyOutcome {
    Copied(PathBuf),
    AlreadyThere(PathBuf),
    Clash { existing: PathBuf },
}

enum CopyError {
    /// The copy itself failed (IO): the preset must be imported by hand.
    Failed(String),
}

/// The plain refusal for a same name and group already in Lightroom.
const NAME_CLASH: &str = "Lightroom Classic already has a different preset with this name in the same group. Rename one of them, then try again";

/// Copy `bytes` to `dest` through a temp name in the same folder and a
/// rename, so Lightroom never sees half a file. `dest` must be absent.
fn copy_via_temp(dest_dir: &Path, dest: &Path, bytes: &[u8]) -> std::result::Result<(), String> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static N: AtomicUsize = AtomicUsize::new(0);
    let temp = dest_dir.join(format!(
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
    match std::fs::rename(&temp, dest) {
        Ok(()) => Ok(()),
        Err(e) => {
            let _ = std::fs::remove_file(&temp);
            Err(format!("cannot write {} ({e})", dest.display()))
        }
    }
}

/// Whether two in-file UUIDs name the same preset.
fn same_uuid(a: &Option<String>, b: &Option<String>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if !a.trim().is_empty() && a.trim().eq_ignore_ascii_case(b.trim()))
}

/// Copy an `.xmp` preset into Lightroom's CameraRaw `Settings` folder.
/// When `replace` is false, a different preset with the same in-file name and
/// group (or same destination file name) returns [`CopyOutcome::Clash`]
/// without writing anything. When `replace` is true, that file is replaced
/// atomically.
fn copy_into_lightroom(
    roots: &[PathBuf],
    settings: &Path,
    preset: &CatalogPreset,
    replace: bool,
) -> std::result::Result<CopyOutcome, CopyError> {
    let source = Path::new(&preset.path);
    let bytes = std::fs::read(source)
        .map_err(|e| format!("cannot read {} ({e})", source.display()))
        .map_err(CopyError::Failed)?;
    let sha = super::sha256_hex(&bytes);
    let mut clash_path: Option<PathBuf> = None;
    // Lightroom looks a preset up by the exact name and group written
    // inside its file. Another preset there under the same name and
    // group (different UUID, different bytes) would be found instead
    // of ours.
    if !preset.file_name.is_empty() {
        for root in roots {
            if !root.is_dir() {
                continue;
            }
            let mut found = Vec::new();
            super::walk_files(root, &["xmp", "lrtemplate"], &mut found);
            found.sort();
            for path in found {
                let Ok((parsed, other_sha)) = super::read_preset(&path) else {
                    continue;
                };
                if parsed.name.as_deref() != Some(preset.file_name.as_str()) {
                    continue;
                }
                let other_group =
                    (!parsed.group.trim().is_empty()).then(|| parsed.group.trim().to_string());
                if other_group != preset.file_group {
                    continue;
                }
                if same_uuid(&parsed.uuid, &preset.uuid) || other_sha == sha {
                    return Ok(CopyOutcome::AlreadyThere(path));
                }
                if !replace {
                    return Ok(CopyOutcome::Clash { existing: path });
                }
                clash_path = Some(path);
                break;
            }
            if clash_path.is_some() {
                break;
            }
        }
    }
    if let Some(existing) = clash_path {
        super::write_atomic_bytes(&existing, &bytes).map_err(CopyError::Failed)?;
        return Ok(CopyOutcome::Copied(existing));
    }
    let dest_dir = settings.join(super::sanitize_group_path(&preset.group));
    let file_name = source
        .file_name()
        .map(|name| super::sanitize_file_name(&name.to_string_lossy()))
        .unwrap_or_else(|| "preset.xmp".to_string());
    let dest = dest_dir.join(&file_name);
    std::fs::create_dir_all(&dest_dir)
        .map_err(|e| format!("cannot create {} ({e})", dest_dir.display()))
        .map_err(CopyError::Failed)?;
    if dest.exists() {
        let same = std::fs::read(&dest)
            .map(|other| super::sha256_hex(&other) == sha)
            .unwrap_or(false);
        if same {
            return Ok(CopyOutcome::AlreadyThere(dest));
        }
        if !replace {
            return Ok(CopyOutcome::Clash { existing: dest });
        }
        super::write_atomic_bytes(&dest, &bytes).map_err(CopyError::Failed)?;
        return Ok(CopyOutcome::Copied(dest));
    }
    copy_via_temp(&dest_dir, &dest, &bytes).map_err(CopyError::Failed)?;
    Ok(CopyOutcome::Copied(dest))
}

/// Install a preset into Lightroom Classic's CameraRaw `Settings` folder,
/// reporting clashes instead of overwriting when `replace` is false.
pub(crate) fn install_into_lightroom(
    ctx: &ProgramContext,
    preset: &CatalogPreset,
    replace: bool,
) -> Result<serde_json::Value> {
    if preset.format == "dtstyle" {
        return Err(
            "A darktable style cannot be added to Lightroom Classic. The programs edit in different ways."
                .to_string(),
        );
    }
    if preset.format == "gcp" {
        return Err(
            "A Greycard preset cannot be added to Lightroom Classic.".to_string(),
        );
    }
    if preset.format == "lrtemplate" {
        return Err(format!(
            "Lightroom Classic must import {} directly: {}.",
            super::quoted_name(&preset.name),
            preset.path
        ));
    }
    let (roots, settings_dir) = folders(ctx);
    let settings = settings_dir.ok_or_else(|| {
        "Lightroom Classic's preset folder was not found on this computer.".to_string()
    })?;
    match copy_into_lightroom(&roots, &settings, preset, replace) {
        Ok(CopyOutcome::Copied(path)) => Ok(json!({
            "ok": true,
            "clash": false,
            "alreadyThere": false,
            "target": "lightroom",
            "name": preset.name,
            "path": path.to_string_lossy(),
            "instructions": "Restart Lightroom Classic so that it sees the preset.",
        })),
        Ok(CopyOutcome::AlreadyThere(path)) => Ok(json!({
            "ok": true,
            "clash": false,
            "alreadyThere": true,
            "target": "lightroom",
            "name": preset.name,
            "path": path.to_string_lossy(),
            "instructions": "Lightroom Classic already has this preset.",
        })),
        Ok(CopyOutcome::Clash { existing }) => Ok(json!({
            "ok": false,
            "clash": true,
            "alreadyThere": false,
            "target": "lightroom",
            "name": preset.name,
            "existingPath": existing.to_string_lossy(),
            "message": NAME_CLASH,
        })),
        Err(CopyError::Failed(e)) => Err(format!("Could not add preset to Lightroom Classic: {e}")),
    }
}

/// The album's label and root, as a bridge package names them.
fn album_label_root(d: &crate::desktop::Desktop, job: i64) -> (Option<String>, String) {
    let row = lock(&d.reader)
        .query_row("SELECT root,label FROM jobs WHERE id=?", [job], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .ok();
    let (root, label) = match row {
        Some((root, label)) => (root, label),
        None => (String::new(), String::new()),
    };
    let label = label.trim().to_string();
    let label = if label.is_empty() {
        Path::new(&root)
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .filter(|name| !name.trim().is_empty())
    } else {
        Some(label)
    };
    (label, root)
}

/// Write the version 2 preset bridge package for `files`. Photos carry
/// the path only: no rating, pick, label or keyword.
fn write_preset_package(
    ctx: &ProgramContext,
    job: i64,
    preset: &CatalogPreset,
    files: &[PathBuf],
    include_edited: bool,
) -> Result<PathBuf> {
    let (label, root) = album_label_root(ctx.desktop, job);
    // Lightroom finds a preset only by the exact name and group
    // written inside its file, so the package carries those (group
    // null when the file writes none), never a folder or library group.
    let group = preset.file_group.clone();
    let uuid = preset.uuid.clone();
    let root = crate::spelling::plain(&root);
    let aliases = crate::spelling::aliases_of(
        &root,
        &crate::spelling::shares(),
        &crate::lightroom_requests::known_spellings(ctx.desktop, job),
    );
    let mut album = json!({"job_id": job, "label": label, "root": root});
    if !aliases.is_empty() {
        album["aliases"] = json!(aliases);
    }
    let envelope = json!({
        "format": crate::lightroom::FORMAT,
        "version": 2,
        "kind": "preset",
        "direction": "to-lightroom",
        "album": album,
        "created_at": iso_from_epoch(now()),
        "producer": {"app": "conrod", "version": env!("CARGO_PKG_VERSION")},
        "preset": {
            "name": preset.file_name,
            "group": group,
            "uuid": uuid,
            "file": preset.path,
        },
        "include_edited": include_edited,
        "photos": files
            .iter()
            .map(|path| json!({"path": crate::spelling::plain(&path.to_string_lossy())}))
            .collect::<Vec<_>>(),
    });
    let directory = bridge_root(ctx.desktop).join("out");
    ensure_directory(&directory)?;
    let base = slug(label.as_deref().unwrap_or("album"));
    let stamp = now() as i64;
    let mut name = format!("{base}-{stamp}-preset");
    let mut counter = 1;
    while directory.join(format!("{name}.json")).exists() {
        counter += 1;
        name = format!("{base}-{stamp}-preset-{counter}");
    }
    let bytes = serde_json::to_vec_pretty(&envelope).map_err(crate::err)?;
    write_package(&directory, &name, &bytes)
}

impl PresetProgram for LightroomProgram {
    fn id(&self) -> &'static str {
        "lightroom"
    }

    fn name(&self) -> &'static str {
        "Lightroom Classic"
    }

    fn readiness(&self, ctx: &ProgramContext) -> (bool, String) {
        let ready = match ctx.lightroom_ready {
            Some(ready) => ready,
            None => {
                let presence = crate::lightroom::presence(ctx.desktop);
                presence["found"].as_bool().unwrap_or(false)
                    || presence["asked"].as_bool().unwrap_or(false)
            }
        };
        if ready {
            (true, String::new())
        } else {
            (
                false,
                "Lightroom Classic was not found on this computer".to_string(),
            )
        }
    }

    fn accepts_format(&self, format: &str) -> bool {
        matches!(format, "xmp" | "lrtemplate")
    }

    fn own_presets(&self, ctx: &ProgramContext) -> (Vec<PresetFile>, Vec<String>) {
        let (roots, _) = folders(ctx);
        let mut files = Vec::new();
        let mut problems = Vec::new();
        for root in &roots {
            if !root.is_dir() {
                continue;
            }
            let mut found = Vec::new();
            super::walk_files(root, &["xmp", "lrtemplate"], &mut found);
            found.sort();
            for path in found {
                match super::read_preset(&path) {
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
                        files.push(PresetFile {
                            name,
                            group,
                            uuid: parsed.uuid,
                            format: parsed.format,
                            origin: "lightroom",
                            path,
                            detail: parsed.detail,
                            sha,
                            internal_name: parsed.name.clone(),
                            internal_group: (!parsed.group.trim().is_empty())
                                .then(|| parsed.group.clone()),
                        });
                    }
                    Err(refusal) if refusal.is_not_preset() => {
                        // Readable, simply not a preset (a profile, a
                        // defaults file, one photo's sidecar): those
                        // live beside presets in the same folders, so
                        // they leave the catalogue silently.
                    }
                    Err(refusal) => problems.push(format!(
                        "Lightroom preset {} could not be read: {}",
                        path.display(),
                        refusal.reason()
                    )),
                }
            }
        }
        (files, problems)
    }

    fn apply(
        &self,
        ctx: &ProgramContext,
        job: i64,
        preset: &CatalogPreset,
        files: &[PathBuf],
        include_edited: bool,
        _stop: &AtomicBool,
        task: &Task,
    ) -> Result<ApplyOutcome> {
        let mut outcome = ApplyOutcome {
            ready_for: true,
            ..ApplyOutcome::default()
        };
        if files.is_empty() {
            return Ok(outcome);
        }
        let (roots, settings_dir) = folders(ctx);
        // An `.xmp` that is only in Conrod's library goes into CameraRaw's
        // Settings folder first, when that folder exists, so Lightroom
        // Classic can see it after a restart. A preset Lightroom
        // already holds is not copied again.
        let lightroom_holds = preset.holders.contains(&"lightroom");
        if preset.format == "xmp" && preset.removable && !lightroom_holds {
            if let Some(settings) = settings_dir.filter(|dir| dir.is_dir()) {
                match copy_into_lightroom(&roots, &settings, preset, false) {
                    Ok(CopyOutcome::Copied(_)) => outcome.notes.push(format!(
                        "Preset {} was copied into Lightroom Classic's preset folder. \
                         Restart Lightroom Classic so that it sees the new preset.",
                        super::quoted_name(&preset.name)
                    )),
                    // Already there: nothing to ask of the photographer,
                    // so no note.
                    Ok(CopyOutcome::AlreadyThere(_)) => {}
                    Ok(CopyOutcome::Clash { .. }) => return Err(NAME_CLASH.to_string()),
                    Err(CopyError::Failed(e)) => {
                        ctx.desktop.hub.note(format!(
                            "Could not copy preset {} into Lightroom Classic's preset folder: {e}",
                            super::quoted_name(&preset.name)
                        ));
                        outcome.notes.push(format!(
                            "Preset {} could not be copied into Lightroom Classic's preset folder. \
                             Import it in Lightroom Classic first: {}.",
                            super::quoted_name(&preset.name),
                            preset.path
                        ));
                    }
                }
            }
        }
        if preset.format == "lrtemplate" {
            outcome.notes.push(format!(
                "Import {} in Lightroom Classic first: {}.",
                super::quoted_name(&preset.name),
                preset.path
            ));
        }
        let package = write_preset_package(ctx, job, preset, files, include_edited)?;
        task.progress(files.len() as u64, files.len() as u64);
        task.detail(format!(
            "{} is ready for {} {} in Lightroom Classic",
            super::quoted_name(&preset.name),
            files.len(),
            if files.len() == 1 { "photo" } else { "photos" }
        ));
        outcome.waiting = files.len();
        outcome.ready_for = true;
        let _ = package;
        Ok(outcome)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presets::{CatalogPreset, ProgramContext};
    use serde_json::Value;
    use std::fs;

    const XMP: &str = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
crs:PresetType=\"Normal\" crs:UUID=\"ABC-123\" crs:HasSettings=\"True\">\
<crs:Name><rdf:Alt><rdf:li xml:lang=\"x-default\">Track Warm</rdf:li></rdf:Alt></crs:Name>\
</rdf:Description></rdf:RDF></x:xmpmeta>";

    const LRTEMPLATE: &str = "s = {\n\tid = \"AAAA-BBBB\",\n\ttitle = \"Old Punch\",\n\
\ttype = \"Develop\",\n\tvalue = { uuid = \"CCCC-DDDD\" },\n}\n";

    fn temp(tag: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("conrod-lr-presets-{tag}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn catalogue_preset(
        lib: &crate::testkit::Lib,
        path: &Path,
        format: &'static str,
    ) -> CatalogPreset {
        let _ = lib;
        CatalogPreset {
            id: format!("{format}:test"),
            name: "Track Warm".into(),
            group: "Racing".into(),
            format,
            origin: "library",
            path: path.to_string_lossy().into_owned(),
            detail: String::new(),
            uuid: Some("ABC-123".into()),
            sha: "test".into(),
            programs: vec!["lightroom".into()],
            holders: Vec::new(),
            file_name: "Track Warm".into(),
            file_group: None,
            removable: true,
            available: true,
            remembered: false,
        }
    }

    #[test]
    fn own_presets_are_read_from_both_folders_with_folder_groups() {
        let base = temp("own");
        let settings = base.join("Settings/Racing");
        let develop = base.join("Develop Presets");
        fs::create_dir_all(&settings).unwrap();
        fs::create_dir_all(&develop).unwrap();
        fs::write(settings.join("track.xmp"), XMP).unwrap();
        fs::write(develop.join("old.lrtemplate"), LRTEMPLATE).unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-own");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![base.join("Settings"), develop.clone()]),
            lightroom_settings_dir: Some(base.join("Settings")),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let (files, problems) = LightroomProgram.own_presets(&ctx);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(files.len(), 2, "{files:?}");
        let xmp = files.iter().find(|f| f.format == "xmp").unwrap();
        assert_eq!(
            (xmp.name.as_str(), xmp.group.as_str()),
            ("Track Warm", "Racing")
        );
        assert_eq!(xmp.uuid.as_deref(), Some("ABC-123"));
        let lr = files.iter().find(|f| f.format == "lrtemplate").unwrap();
        assert_eq!(lr.name, "Old Punch");
        assert_eq!(lr.uuid.as_deref(), Some("CCCC-DDDD"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn applying_a_library_xmp_copies_it_once_and_writes_a_waiting_package() {
        let base = temp("apply");
        let settings = base.join("Settings");
        fs::create_dir_all(&settings).unwrap();
        let source = base.join("Track Warm.xmp");
        fs::write(&source, XMP).unwrap();
        let photo = base.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-apply");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![settings.clone()]),
            lightroom_settings_dir: Some(settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let preset = catalogue_preset(&lib, &source, "xmp");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test lr preset", 0);
        let outcome = LightroomProgram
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
        assert_eq!(outcome.waiting, 1);
        assert!(
            outcome
                .notes
                .iter()
                .any(|n| n.contains("Restart Lightroom Classic so that it sees the new preset")),
            "{:?}",
            outcome.notes
        );
        let copied = settings.join("Racing/Track Warm.xmp");
        assert_eq!(fs::read_to_string(&copied).unwrap(), XMP);

        // A second apply finds the same preset already there and
        // copies nothing.
        let task = lib.d().hub.start("test lr preset again", 0);
        let outcome = LightroomProgram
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
        assert_eq!(fs::read_to_string(&copied).unwrap(), XMP);
        assert!(
            outcome.notes.is_empty(),
            "already there asks nothing: {:?}",
            outcome.notes
        );

        // What sits at the destination is no longer ours: the apply
        // refuses instead of overwriting or sitting beside it.
        fs::write(&copied, "keep me").unwrap();
        let task = lib.d().hub.start("test lr preset clash", 0);
        let err = LightroomProgram
            .apply(
                &ctx,
                lib.job,
                &preset,
                std::slice::from_ref(&photo),
                false,
                &stop,
                &task,
            )
            .unwrap_err();
        task.fail("test");
        assert_eq!(
            err,
            "Lightroom Classic already has a different preset with this name in the same group. Rename one of them, then try again"
        );
        assert_eq!(fs::read_to_string(&copied).unwrap(), "keep me");

        // The bridge package is version 2, preset kind, paths only.
        let out = lib.d().root.join("bridge/out");
        let mut packages: Vec<_> = fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "json"))
            .collect();
        packages.sort();
        // The second apply wrote a second package with a fresh name.
        assert!(!packages.is_empty(), "a bridge package was written");
        let package: Value =
            serde_json::from_str(&fs::read_to_string(packages.last().unwrap()).unwrap()).unwrap();
        assert_eq!(package["format"], json!("conrod.lightroom.bridge"));
        assert_eq!(package["version"], json!(2));
        assert_eq!(package["kind"], json!("preset"));
        assert_eq!(package["direction"], json!("to-lightroom"));
        assert_eq!(package["preset"]["name"], json!("Track Warm"));
        // The fixture writes no group inside the file: null, however
        // the catalogue group (Racing, from the folder) reads.
        assert_eq!(package["preset"]["group"], Value::Null);
        assert_eq!(package["preset"]["uuid"], json!("ABC-123"));
        assert_eq!(package["include_edited"], json!(false));
        let photos = package["photos"].as_array().unwrap();
        assert_eq!(photos.len(), 1);
        assert_eq!(object_keys(&photos[0]), vec!["path"], "paths only");
        assert_eq!(photos[0]["path"], json!(photo.to_string_lossy()));
        let _ = fs::remove_dir_all(&base);
    }

    fn object_keys(value: &Value) -> Vec<String> {
        value
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect::<Vec<_>>()
    }

    #[test]
    fn applying_an_lrtemplate_copies_nothing_and_says_to_import_it() {
        let base = temp("lrtemplate");
        let settings = base.join("Settings");
        fs::create_dir_all(&settings).unwrap();
        let source = base.join("Old.lrtemplate");
        fs::write(&source, LRTEMPLATE).unwrap();
        let photo = base.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-template");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![settings.clone()]),
            lightroom_settings_dir: Some(settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let mut preset = catalogue_preset(&lib, &source, "lrtemplate");
        preset.uuid = Some("CCCC-DDDD".into());
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test lr template", 0);
        let outcome = LightroomProgram
            .apply(
                &ctx,
                lib.job,
                &preset,
                std::slice::from_ref(&photo),
                true,
                &stop,
                &task,
            )
            .unwrap();
        task.finish();
        assert_eq!(outcome.waiting, 1);
        assert!(
            outcome.notes.iter().any(|n| {
                n.contains("Import “Track Warm” in Lightroom Classic first:") && n.ends_with('.')
            }),
            "{:?}",
            outcome.notes
        );
        assert!(
            !settings.join("Racing/Old.lrtemplate").exists()
                && !settings.join("Old.lrtemplate").exists(),
            "an lrtemplate is never copied"
        );
        let out = lib.d().root.join("bridge/out");
        let mut packages: Vec<_> = fs::read_dir(&out)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        packages.sort();
        let package: Value =
            serde_json::from_str(&fs::read_to_string(packages.last().unwrap()).unwrap()).unwrap();
        assert_eq!(package["include_edited"], json!(true));
        assert_eq!(package["preset"]["uuid"], json!("CCCC-DDDD"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn readiness_follows_the_override_without_a_system_folder() {
        let lib = crate::testkit::Lib::new("preset-lr-ready");
        let not_ready = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: None,
            lightroom_settings_dir: None,
            lightroom_ready: Some(false),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let (ready, note) = LightroomProgram.readiness(&not_ready);
        assert!(!ready);
        assert!(note.contains("was not found"), "{note}");
        let ready_ctx = ProgramContext {
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
            ..ProgramContext {
                desktop: lib.d(),
                greycard_binary: None,
                lightroom_roots: None,
                lightroom_settings_dir: None,
                lightroom_ready: None,
                darktable_config: None,
            greycard_store_dir: None,
            }
        };
        assert!(LightroomProgram.readiness(&ready_ctx).0);
    }

    #[test]
    fn applying_a_preset_lightroom_already_holds_copies_nothing() {
        // The same preset bytes already sit in Lightroom's folder under
        // another name: applying the library copy must not add a second.
        let base = temp("already-held");
        let settings = base.join("Settings");
        let held_dir = settings.join("Other");
        fs::create_dir_all(&held_dir).unwrap();
        fs::write(held_dir.join("track-warm.xmp"), XMP).unwrap();
        let source = base.join("Track Warm.xmp");
        fs::write(&source, XMP).unwrap();
        let photo = base.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-held");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![settings.clone()]),
            lightroom_settings_dir: Some(settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let preset = catalogue_preset(&lib, &source, "xmp");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test lr held", 0);
        let outcome = LightroomProgram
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
        assert_eq!(outcome.waiting, 1);
        let mut files = Vec::new();
        fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
            for entry in fs::read_dir(dir).unwrap().flatten() {
                let path = entry.path();
                if path.is_dir() {
                    collect(&path, out);
                } else {
                    out.push(path);
                }
            }
        }
        collect(&settings, &mut files);
        assert_eq!(files.len(), 1, "no second copy: {files:?}");
        assert!(
            !outcome.notes.iter().any(|n| n.contains("was copied")),
            "{:?}",
            outcome.notes
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_different_preset_with_the_same_name_in_lightroom_is_refused() {
        // Item 9: Lightroom find a preset by exact name and group, so a
        // different preset there under ours' name would be found instead
        // of ours. Refuse plainly; copy nothing; write no package.
        let base = temp("name-clash");
        let settings = base.join("Settings/Racing");
        fs::create_dir_all(&settings).unwrap();
        let clash = settings.join("Track Warm.xmp");
        let other = XMP.replace("ABC-123", "OTHER-9");
        fs::write(&clash, &other).unwrap();
        let source = base.join("Track Warm.xmp");
        fs::write(&source, XMP).unwrap();
        let photo = base.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-name-clash");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![base.join("Settings")]),
            lightroom_settings_dir: Some(base.join("Settings")),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let preset = catalogue_preset(&lib, &source, "xmp");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test lr name clash", 0);
        let err = LightroomProgram
            .apply(
                &ctx,
                lib.job,
                &preset,
                std::slice::from_ref(&photo),
                false,
                &stop,
                &task,
            )
            .unwrap_err();
        task.fail("test");
        assert_eq!(
            err,
            "Lightroom Classic already has a different preset with this name in the same group. Rename one of them, then try again"
        );
        assert_eq!(
            fs::read_to_string(&clash).unwrap(),
            other,
            "never overwritten"
        );
        assert!(
            !settings.join("Track Warm_1.xmp").exists(),
            "no second copy under a free name"
        );
        let out = lib.d().root.join("bridge/out");
        let packages = fs::read_dir(&out)
            .map(|entries| entries.flatten().count())
            .unwrap_or(0);
        assert_eq!(packages, 0, "no bridge package for a refused preset");
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_same_name_and_group_elsewhere_in_lightroom_is_refused() {
        // The clash need not sit at the copy destination: a different
        // preset with the same in-file name and group anywhere in
        // Lightroom's folders is the one Lightroom would find.
        let base = temp("name-clash-elsewhere");
        let settings = base.join("Settings");
        let elsewhere = settings.join("Elsewhere");
        fs::create_dir_all(&elsewhere).unwrap();
        let grouped = XMP.replace(
            "</rdf:Description>",
            "<crs:Group><rdf:Alt><rdf:li xml:lang=\"x-default\">Racing</rdf:li></rdf:Alt></crs:Group></rdf:Description>",
        );
        let other = grouped.replace("ABC-123", "OTHER-9");
        fs::write(elsewhere.join("wrong-file-name.xmp"), &other).unwrap();
        let source = base.join("ours.xmp");
        fs::write(&source, &grouped).unwrap();
        let photo = base.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-clash-elsewhere");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![settings.clone()]),
            lightroom_settings_dir: Some(settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let mut preset = catalogue_preset(&lib, &source, "xmp");
        preset.file_group = Some("Racing".into());
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test lr clash elsewhere", 0);
        let err = LightroomProgram
            .apply(
                &ctx,
                lib.job,
                &preset,
                std::slice::from_ref(&photo),
                false,
                &stop,
                &task,
            )
            .unwrap_err();
        task.fail("test");
        assert_eq!(
            err,
            "Lightroom Classic already has a different preset with this name in the same group. Rename one of them, then try again"
        );
        assert!(
            !settings.join("Racing").exists(),
            "nothing was copied: {:?}",
            fs::read_dir(&settings)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .collect::<Vec<_>>()
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn bridge_package_uses_the_name_and_group_inside_the_file() {
        // Item 9: the plug-in can only find presets by the name and
        // group written inside the file, so the package carries those,
        // never a folder or library group. No in-file group: null.
        let base = temp("bridge-inside");
        let settings = base.join("Settings");
        fs::create_dir_all(&settings).unwrap();
        let inside = XMP
            .replace("Track Warm", "Inside Name")
            .replace(
                "</rdf:Description>",
                "<crs:Group><rdf:Alt><rdf:li xml:lang=\"x-default\">InsideGroup</rdf:li></rdf:Alt></crs:Group></rdf:Description>",
            );
        let source = base.join("diskname.xmp");
        fs::write(&source, &inside).unwrap();
        let plain = base.join("plain.xmp");
        fs::write(&plain, XMP).unwrap();
        let photo = base.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-bridge-inside");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![settings.clone()]),
            lightroom_settings_dir: Some(settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let stop = AtomicBool::new(false);
        let mut preset = catalogue_preset(&lib, &source, "xmp");
        preset.name = "Catalogue Name".into();
        preset.group = "FolderGroup".into();
        preset.file_name = "Inside Name".into();
        preset.file_group = Some("InsideGroup".into());
        let task = lib.d().hub.start("test lr inside", 0);
        LightroomProgram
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
        let out = lib.d().root.join("bridge/out");
        let read_packages = |out: &Path| -> Vec<Value> {
            let mut paths: Vec<PathBuf> = fs::read_dir(out)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|e| e == "json"))
                .collect();
            paths.sort();
            paths
                .iter()
                .map(|p| serde_json::from_str(&fs::read_to_string(p).unwrap()).unwrap())
                .collect()
        };
        let packages = read_packages(&out);
        assert_eq!(packages.len(), 1, "{packages:?}");
        assert_eq!(packages[0]["preset"]["name"], json!("Inside Name"));
        assert_eq!(packages[0]["preset"]["group"], json!("InsideGroup"));
        assert_eq!(packages[0]["preset"]["uuid"], json!("ABC-123"));

        // No group inside the file: null, even though the catalogue
        // group (from a folder) is FolderGroup.
        let mut preset2 = catalogue_preset(&lib, &plain, "xmp");
        preset2.group = "FolderGroup".into();
        preset2.file_name = "Track Warm".into();
        preset2.file_group = None;
        let task = lib.d().hub.start("test lr inside none", 0);
        LightroomProgram
            .apply(
                &ctx,
                lib.job,
                &preset2,
                std::slice::from_ref(&photo),
                false,
                &stop,
                &task,
            )
            .unwrap();
        task.finish();
        let packages = read_packages(&out);
        assert_eq!(packages.len(), 2, "{packages:?}");
        let last = packages
            .iter()
            .find(|p| p["preset"]["group"] == Value::Null)
            .expect("a package with a null group");
        assert_eq!(last["preset"]["name"], json!("Track Warm"));
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn a_failed_copy_says_it_must_be_imported_with_the_path() {
        let base = temp("copy-fails");
        let settings = base.join("Settings");
        fs::create_dir_all(&settings).unwrap();
        // The group folder's place is taken by a file: the copy cannot proceed.
        fs::write(settings.join("Racing"), "not a folder").unwrap();
        let source = base.join("Track Warm.xmp");
        fs::write(&source, XMP).unwrap();
        let photo = base.join("IMG_1.CR3");
        fs::write(&photo, b"raw").unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-copy-fails");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![settings.clone()]),
            lightroom_settings_dir: Some(settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let preset = catalogue_preset(&lib, &source, "xmp");
        let stop = AtomicBool::new(false);
        let task = lib.d().hub.start("test lr copy fails", 0);
        let outcome = LightroomProgram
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
        assert_eq!(outcome.waiting, 1, "the bridge package is still written");
        assert!(
            outcome.notes.iter().any(|n| {
                n.contains("Import it in Lightroom Classic first:")
                    && n.contains(&source.to_string_lossy() as &str)
                    && n.ends_with('.')
            }),
            "plain import words with the path: {:?}",
            outcome.notes
        );
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn own_presets_leave_profiles_and_defaults_out_silently() {
        // CameraRaw's Settings folder also holds the photographer's
        // profiles and defaults beside presets. Those read fine but
        // are not presets: they leave the catalogue silently. Only a
        // damaged file is a problem.
        let base = temp("own-silent");
        let settings = base.join("Settings");
        fs::create_dir_all(&settings).unwrap();
        fs::write(settings.join("good.xmp"), XMP).unwrap();
        let look = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
crs:PresetType=\"Look\" crs:UUID=\"LOOK-1\" crs:Name=\"Classic Chrome\">\
</rdf:Description></rdf:RDF></x:xmpmeta>";
        fs::write(settings.join("Classic Chrome.xmp"), look).unwrap();
        let defaults = "<x:xmpmeta xmlns:x=\"adobe:ns:meta/\"><rdf:RDF \
xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\
<rdf:Description rdf:about=\"\" xmlns:crs=\"http://ns.adobe.com/camera-raw-settings/1.0/\" \
crs:Version=\"15.4\" crs:Exposure2012=\"0\" crs:HasSettings=\"True\">\
</rdf:Description></rdf:RDF></x:xmpmeta>";
        fs::write(settings.join("defaults.xmp"), defaults).unwrap();
        let mut truncated = XMP.as_bytes()[..200].to_vec();
        truncated.extend_from_slice(&[0xff, 0xff]);
        fs::write(settings.join("truncated.xmp"), &truncated).unwrap();
        let lib = crate::testkit::Lib::new("preset-lr-own-silent");
        let ctx = ProgramContext {
            desktop: lib.d(),
            greycard_binary: None,
            lightroom_roots: Some(vec![settings.clone()]),
            lightroom_settings_dir: Some(settings.clone()),
            lightroom_ready: Some(true),
            darktable_config: None,
            greycard_store_dir: None,
        };
        let (files, problems) = LightroomProgram.own_presets(&ctx);
        assert_eq!(files.len(), 1, "only the good preset: {files:?}");
        assert_eq!(files[0].name, "Track Warm");
        assert_eq!(
            problems.len(),
            1,
            "only the damaged file is a problem: {problems:?}"
        );
        assert!(problems[0].contains("truncated.xmp"), "{problems:?}");
        let _ = fs::remove_dir_all(&base);
    }
}
