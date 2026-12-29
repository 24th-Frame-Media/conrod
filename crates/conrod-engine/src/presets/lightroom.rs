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
//! is waiting in Lightroom Classic, never that it was applied there.

use super::{
    sanitize_file_name, sanitize_group_path, ApplyOutcome, CatalogPreset, PresetFile,
    PresetProgram, ProgramContext,
};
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
        return (vec![settings.clone(), develop], Some(settings));
    }
    #[cfg(target_os = "macos")]
    {
        let Some(home) = std::env::var_os("HOME").filter(|v| !v.is_empty()) else {
            return (Vec::new(), None);
        };
        let base = PathBuf::from(home).join("Library/Application Support/Adobe");
        let settings = base.join("CameraRaw/Settings");
        let develop = base.join("Lightroom/Develop Presets");
        return (vec![settings.clone(), develop], Some(settings));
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
    Copied,
    AlreadyThere,
}

/// Copy `from` to `to` without ever overwriting what is there.
fn copy_exclusive(from: &Path, to: &Path) -> std::result::Result<CopyOutcome, String> {
    let bytes = std::fs::read(from).map_err(|e| format!("cannot read {} ({e})", from.display()))?;
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(to)
    {
        Ok(mut file) => {
            if let Err(e) = file.write_all(&bytes) {
                let _ = std::fs::remove_file(to);
                return Err(format!("cannot write {} ({e})", to.display()));
            }
            Ok(CopyOutcome::Copied)
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(CopyOutcome::AlreadyThere),
        Err(e) => Err(format!("cannot write {} ({e})", to.display())),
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
    let group = (!preset.group.trim().is_empty()).then(|| preset.group.clone());
    let uuid = preset.uuid.clone();
    let envelope = json!({
        "format": crate::lightroom::FORMAT,
        "version": 2,
        "kind": "preset",
        "direction": "to-lightroom",
        "album": {"job_id": job, "label": label, "root": root},
        "created_at": iso_from_epoch(now()),
        "producer": {"app": "conrod", "version": env!("CARGO_PKG_VERSION")},
        "preset": {
            "name": preset.name,
            "group": group,
            "uuid": uuid,
            "file": preset.path,
        },
        "include_edited": include_edited,
        "photos": files
            .iter()
            .map(|path| json!({"path": path.to_string_lossy()}))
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
                        });
                    }
                    Err(reason) => problems.push(format!(
                        "Lightroom preset {} could not be read: {reason}",
                        path.display()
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
        let mut outcome = ApplyOutcome::default();
        if files.is_empty() {
            return Ok(outcome);
        }
        let (_, settings_dir) = folders(ctx);
        // An `.xmp` that is only in Conrod's library goes into CameraRaw's
        // Settings folder first, when that folder exists, so Lightroom
        // Classic can see it after a restart. Never overwriting.
        if preset.format == "xmp" && preset.origin == "library" {
            if let Some(settings) = settings_dir.filter(|dir| dir.is_dir()) {
                let dest_dir = settings.join(sanitize_group_path(&preset.group));
                let file_name = Path::new(&preset.path)
                    .file_name()
                    .map(|name| sanitize_file_name(&name.to_string_lossy()))
                    .unwrap_or_else(|| "preset.xmp".to_string());
                let dest = dest_dir.join(&file_name);
                match std::fs::create_dir_all(&dest_dir)
                    .map_err(|e| format!("cannot create {} ({e})", dest_dir.display()))
                    .and_then(|()| copy_exclusive(Path::new(&preset.path), &dest))
                {
                    Ok(CopyOutcome::Copied) => outcome.notes.push(format!(
                        "Preset {:?} was copied into Lightroom Classic's preset folder; \
                         Lightroom Classic must be restarted to see it",
                        preset.name
                    )),
                    Ok(CopyOutcome::AlreadyThere) => outcome.notes.push(format!(
                        "Preset {:?} is already in Lightroom Classic's preset folder",
                        preset.name
                    )),
                    Err(e) => outcome.notes.push(format!(
                        "Preset {:?} could not be copied into Lightroom Classic's preset folder ({e})",
                        preset.name
                    )),
                }
            }
        }
        if preset.format == "lrtemplate" {
            outcome.notes.push(format!(
                "Preset {:?} must be imported in Lightroom Classic",
                preset.name
            ));
        }
        let package = write_preset_package(ctx, job, preset, files, include_edited)?;
        task.progress(files.len() as u64, files.len() as u64);
        task.detail(format!(
            "Preset {:?} is waiting in Lightroom Classic",
            preset.name
        ));
        outcome.waiting = files.len();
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
                .any(|n| n.contains("Lightroom Classic must be restarted to see it")),
            "{:?}",
            outcome.notes
        );
        let copied = settings.join("Racing/Track Warm.xmp");
        assert_eq!(fs::read_to_string(&copied).unwrap(), XMP);

        // A second apply never overwrites what is in the folder.
        fs::write(&copied, "keep me").unwrap();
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
        assert_eq!(fs::read_to_string(&copied).unwrap(), "keep me");
        assert!(outcome.notes.iter().any(|n| n.contains("already in")));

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
        assert_eq!(package["preset"]["group"], json!("Racing"));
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
            outcome
                .notes
                .iter()
                .any(|n| n.contains("must be imported in Lightroom Classic")),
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
        };
        let (ready, note) = LightroomProgram.readiness(&not_ready);
        assert!(!ready);
        assert!(note.contains("was not found"), "{note}");
        let ready_ctx = ProgramContext {
            lightroom_ready: Some(true),
            ..ProgramContext {
                desktop: lib.d(),
                greycard_binary: None,
                lightroom_roots: None,
                lightroom_settings_dir: None,
                lightroom_ready: None,
            }
        };
        assert!(LightroomProgram.readiness(&ready_ctx).0);
    }
}
