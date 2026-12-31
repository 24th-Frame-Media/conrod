//! What there is to import: the photos of a folder, and the folders that stand
//! beside the library's albums, where the rest of a shoot usually is.
use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::commands::FolderArgs;
use crate::desktop::{plan_import, Desktop, Result};
use crate::{err, is_photo, lock};

/// The most folders of one place that are looked into and offered.
const BESIDE: usize = 24;
/// How far down a folder is searched for a first photo.
const DEEP: usize = 2;

/// Where `path` is from `root` down, with `/` between on every system: how the
/// window names a photo it was told of by [`folder_photos`].
pub(crate) fn within(root: &Path, path: &Path) -> String {
    let parts: Vec<_> = path
        .strip_prefix(root)
        .unwrap_or(path)
        .iter()
        .map(|part| part.to_string_lossy())
        .collect();
    parts.join("/")
}

/// The photos an import of the folder would find, by the folder they are in,
/// each with whether the library has it already; how many there are and how many
/// of them are new; and the album the folder already is.
pub fn folder_photos(d: &Desktop, a: &FolderArgs) -> Result<Value> {
    let opened = crate::spelling::open_folder(Path::new(&a.root))
        .map_err(|e| format!("Could not open folder: {e}"))?;
    if !opened.is_dir() {
        return Err("Choose a photo folder".into());
    }
    let folder = opened.settle(&lock(&d.reader))?;
    let root = folder.root.clone();
    // Only the named photos are looked at (a Lightroom collection or
    // selection): their folders are read, never the whole listing under
    // `root`, and the wall shows only them. Named photos that are gone are
    // counted in `missingPhotos`, not hidden.
    let (skipped, found, missing_photos) = if a.only.is_empty() {
        let discovered = crate::discover_files(&root, a.recursive);
        (discovered.skipped, discovered.paths, 0)
    } else {
        let mut there = Vec::new();
        let mut gone = 0usize;
        for name in &a.only {
            let path = folder.as_listed(name);
            if path.is_file() {
                there.push(path);
            } else {
                gone += 1;
            }
        }
        (Vec::new(), there, gone)
    };
    if found.is_empty() && !skipped.is_empty() {
        return Err(format!(
            "No photos could be imported from that folder: {} photo{} skipped because {} path is not valid UTF-8 ({}); rename {} to a UTF-8 name and import again",
            skipped.len(),
            if skipped.len() == 1 { "" } else { "s" },
            if skipped.len() == 1 { "its" } else { "their" },
            skipped
                .iter()
                .map(|path| path.display().to_string())
                .collect::<Vec<_>>()
                .join(", "),
            if skipped.len() == 1 { "it" } else { "them" },
        ));
    }
    let db = lock(&d.reader);
    let plan = plan_import(&db, &folder, &found)?;
    let album: Option<String> = plan
        .album
        .map(|job| db.query_row("SELECT label FROM jobs WHERE id=?", [job], |r| r.get(0)))
        .transpose()
        .map_err(err)?;
    drop(db);
    let fresh: HashSet<&PathBuf> = plan.fresh.iter().collect();
    let mut folders: BTreeMap<String, Vec<Value>> = BTreeMap::new();
    for path in &found {
        let folder = path
            .parent()
            .map_or_else(String::new, |dir| within(&root, dir));
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        folders
            .entry(folder)
            .or_default()
            .push(json!({ "name": name, "known": !fresh.contains(path) }));
    }
    let folders: Vec<Value> = folders
        .into_iter()
        .map(|(path, photos)| json!({ "path": path, "photos": photos }))
        .collect();
    let mut reply = json!({
        "root": root.to_string_lossy(),
        "photos": found.len(),
        "fresh": plan.fresh.len(),
        "album": album,
        "folders": folders,
    });
    if missing_photos > 0 {
        reply["missingPhotos"] = json!(missing_photos);
    }
    if !skipped.is_empty() {
        reply["skippedNonUtf8"] = json!(skipped
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect::<Vec<_>>());
    }
    Ok(reply)
}

/// External catalog/library paths inspected read-only by [`import_places_from`].
#[derive(Debug, Default)]
pub struct PlaceSources {
    pub lightroom_catalogs: Vec<PathBuf>,
    pub greycard_db: Option<PathBuf>,
    pub darktable_db: Option<PathBuf>,
}

impl PlaceSources {
    #[cfg(not(test))]
    pub fn system() -> PlaceSources {
        PlaceSources {
            lightroom_catalogs: crate::lightroom::default_catalogs(),
            greycard_db: crate::greycard::default_library_db(),
            darktable_db: crate::presets::darktable::find_library_db(),
        }
    }

    #[cfg(test)]
    pub fn system() -> PlaceSources {
        PlaceSources::default()
    }
}

/// Folders with photos in them that stand beside an album's or come from a
/// Lightroom Classic catalog, Greycard library, or darktable library (all read-only).
pub fn import_places(d: &Desktop) -> Result<Value> {
    import_places_from(d, &PlaceSources::system())
}

pub fn import_places_from(d: &Desktop, sources: &PlaceSources) -> Result<Value> {
    let albums: Vec<PathBuf> = {
        let db = lock(&d.reader);
        let mut roots = db
            .prepare("SELECT root FROM jobs ORDER BY id DESC")
            .map_err(err)?;
        let found = roots
            .query_map([], |row| row.get::<_, String>(0))
            .map_err(err)?;
        found
            .filter_map(|root| root.ok().map(PathBuf::from))
            .collect()
    };
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut places: Vec<Value> = Vec::new();
    let mut push_place = |dir: PathBuf, source: &str| {
        if !dir.is_dir() {
            return;
        }
        let canon = dunce::canonicalize(&dir).unwrap_or_else(|_| dir.clone());
        if albums.iter().any(|album| {
            let ac = dunce::canonicalize(album).unwrap_or_else(|_| album.clone());
            ac == canon || (source == "nearby" && ac.starts_with(&canon))
        }) {
            return;
        }
        if !seen.insert(canon) {
            return;
        }
        let within = dir
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        places.push(json!({
            "path": dir.to_string_lossy(),
            "name": named(&dir),
            "within": within,
            "source": source,
        }));
    };

    let mut beside: Vec<&Path> = Vec::new();
    for parent in albums.iter().filter_map(|root| root.parent()) {
        if !beside.contains(&parent) {
            beside.push(parent);
        }
    }
    for parent in beside {
        for dir in folders_of(parent)
            .into_iter()
            .filter(|dir| !albums.iter().any(|album| album.starts_with(dir)))
            .take(BESIDE)
            .filter(|dir| holds_photos(dir, DEEP))
        {
            push_place(dir, "nearby");
        }
    }
    for catalog in &sources.lightroom_catalogs {
        if let Ok(dirs) = crate::lightroom::catalog_folders(catalog) {
            for dir in dirs.into_iter().take(BESIDE) {
                push_place(dir, "lightroom");
            }
        }
    }
    if let Some(db) = sources.greycard_db.as_deref() {
        if let Ok(dirs) = crate::greycard::library_folders(db) {
            for dir in dirs.into_iter().take(BESIDE) {
                push_place(PathBuf::from(dir), "greycard");
            }
        }
    }
    if let Some(db) = sources.darktable_db.as_deref() {
        if let Ok(dirs) = conrod_io::darktable::film_roll_folders(db) {
            for dir in dirs.into_iter().take(BESIDE) {
                push_place(PathBuf::from(dir), "darktable");
            }
        }
    }
    Ok(json!({ "places": places }))
}

fn named(dir: &Path) -> String {
    dir.file_name()
        .unwrap_or(dir.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// The folders right inside `dir` by name, without the hidden ones.
fn folders_of(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<PathBuf> = entries
        .flatten()
        .filter(|entry| !entry.file_name().to_string_lossy().starts_with('.'))
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .collect();
    found.sort();
    found
}

/// Whether there is a photo in `dir`, or in a folder at most `deep` levels down.
fn holds_photos(dir: &Path, deep: usize) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut under = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if is_photo(&path) {
            return true;
        }
        if deep > 0 && entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            under.push(path);
        }
    }
    under.iter().any(|dir| holds_photos(dir, deep - 1))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testkit::Lib;
    use rusqlite::params;

    fn put(folder: &Path, names: &[&str]) {
        for name in names {
            let path = folder.join(name);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"").unwrap();
        }
    }

    #[test]
    fn a_folder_says_what_an_import_of_it_would_find() {
        let lib = Lib::new("folder-photos");
        let folder = lib.root.join("photos");
        put(&folder, &["a.CR3", "b.jpg", "notes.txt", "day two/c.jpg"]);
        let root = dunce::canonicalize(&folder).unwrap();
        let ask = |recursive: bool| {
            let args = json!({ "root": folder, "recursive": recursive });
            lib.run("folder_photos", args).unwrap()
        };
        let photo = |name: &str, known: bool| json!({ "name": name, "known": known });
        assert_eq!(
            ask(true),
            json!({
                "root": root.to_string_lossy(), "photos": 3, "fresh": 3, "album": null,
                "folders": [
                    { "path": "", "photos": [photo("a.CR3", false), photo("b.jpg", false)] },
                    { "path": "day two", "photos": [photo("c.jpg", false)] },
                ],
            })
        );
        assert_eq!(ask(false)["photos"], 2, "the folder inside is left out");

        // The same folder once it is an album that has one of them.
        lib.sql(
            "UPDATE jobs SET root=?,label='Day one' WHERE id=?",
            params![root.to_string_lossy(), lib.job],
        );
        let image = lib.frame("a", None);
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            params![root.join("a.CR3").to_string_lossy(), image],
        );
        let again = ask(true);
        assert_eq!(again["fresh"], 2);
        assert_eq!(again["album"], "Day one");
        assert_eq!(
            again["folders"][0]["photos"],
            json!([photo("a.CR3", true), photo("b.jpg", false)])
        );
        let gone = json!({ "root": folder.join("gone") });
        assert!(lib.run("folder_photos", gone).is_err());
    }

    #[test]
    fn a_photo_that_is_left_out_stays_out_until_the_folder_is_imported_again() {
        let lib = Lib::new("leave-out");
        let folder = lib.root.join("day");
        put(&folder, &["a.jpg", "b.jpg", "exports/a.jpg"]);
        let scan = |leave_out: Value| {
            let args = json!({ "root": folder, "stage": "index", "leaveOut": leave_out });
            lib.run("scan", args)
        };
        let first = scan(json!(["b.jpg", "exports/a.jpg"])).unwrap();
        assert_eq!(first["added"], 1);
        let found = lib.run("folder_photos", json!({ "root": folder })).unwrap();
        assert_eq!((&found["photos"], &found["fresh"]), (&json!(3), &json!(2)));
        let again = scan(json!(["exports/a.jpg"])).unwrap();
        assert_eq!(
            (&again["jobId"], &again["added"]),
            (&first["jobId"], &json!(1))
        );
        assert!(scan(json!(["a.jpg", "b.jpg", "exports/a.jpg"])).is_err());
    }

    #[test]
    fn the_folders_beside_an_album_are_places_to_import_from() {
        let lib = Lib::new("import-places");
        let event = lib.root.join("event");
        put(
            &event,
            &[
                "friday/1.CR3",
                "saturday/card a/100EOS/2.CR3",
                "sunday/3.CR3",
                "notes/plan.txt",
                ".trash/4.CR3",
                "loose.CR3",
            ],
        );
        lib.sql(
            "UPDATE jobs SET root=? WHERE id=?",
            params![event.join("sunday").to_string_lossy(), lib.job],
        );
        let places = lib.run("import_places", json!({})).unwrap();
        let names: Vec<&str> = places["places"]
            .as_array()
            .unwrap()
            .iter()
            .map(|place| place["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, ["friday", "saturday"], "the album itself is not one");
        assert_eq!(
            places["places"][0]["within"],
            json!(event.to_string_lossy())
        );
        assert_eq!(
            places["places"][0]["path"],
            json!(event.join("friday").to_string_lossy())
        );
        // An album whose drive is not there offers nothing and fails nothing.
        lib.sql(
            "UPDATE jobs SET root='/gone/event/sunday' WHERE id=?",
            [lib.job],
        );
        let places = lib.run("import_places", json!({})).unwrap();
        assert_eq!(places, json!({ "places": [] }));
    }

    #[test]
    fn import_places_discovers_and_deduplicates_external_catalog_folders() {
        let lib = Lib::new("import-places-external");
        let shared = lib.root.join("shared-shoot");
        let lr_only = lib.root.join("lr-only");
        let gc_only = lib.root.join("gc-only");
        let dt_only = lib.root.join("dt-only");
        for dir in [&shared, &lr_only, &gc_only, &dt_only] {
            std::fs::create_dir_all(dir).unwrap();
        }
        // Scratch Lightroom catalog.
        let lrcat = lib.root.join("scratch.lrcat");
        let conn = rusqlite::Connection::open(&lrcat).unwrap();
        conn.execute_batch(
            "CREATE TABLE AgLibraryRootFolder (id INTEGER PRIMARY KEY, absolutePath TEXT);
             CREATE TABLE AgLibraryFolder (id INTEGER PRIMARY KEY, rootFolder INTEGER, pathFromRoot TEXT);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryRootFolder VALUES (1, ?1)",
            [lib.root.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute("INSERT INTO AgLibraryFolder VALUES (1, 1, 'lr-only/')", [])
            .unwrap();
        conn.execute(
            "INSERT INTO AgLibraryFolder VALUES (2, 1, 'shared-shoot/')",
            [],
        )
        .unwrap();
        drop(conn);

        // Scratch Greycard library.
        let gc_db = lib.root.join("greycard.sqlite");
        let conn = rusqlite::Connection::open(&gc_db).unwrap();
        conn.execute_batch(
            "CREATE TABLE files (id INTEGER PRIMARY KEY, path BLOB, folder_text TEXT, name TEXT, missing_since INTEGER);",
        )
        .unwrap();
        conn.execute(
            "INSERT INTO files VALUES (1, X'00', ?1, 'a.jpg', NULL)",
            [gc_only.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO files VALUES (2, X'01', ?1, 'b.jpg', NULL)",
            [shared.to_string_lossy().as_ref()],
        )
        .unwrap();
        drop(conn);

        // Scratch darktable library.
        let dt_db = lib.root.join("dt-library.db");
        let conn = rusqlite::Connection::open(&dt_db).unwrap();
        conn.execute_batch("CREATE TABLE film_rolls (id INTEGER PRIMARY KEY, folder TEXT);")
            .unwrap();
        conn.execute(
            "INSERT INTO film_rolls VALUES (1, ?1)",
            [dt_only.to_string_lossy().as_ref()],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO film_rolls VALUES (2, ?1)",
            [shared.to_string_lossy().as_ref()],
        )
        .unwrap();
        drop(conn);

        let sources = PlaceSources {
            lightroom_catalogs: vec![lrcat],
            greycard_db: Some(gc_db),
            darktable_db: Some(dt_db),
        };
        let out = import_places_from(lib.d(), &sources).unwrap();
        let places = out["places"].as_array().unwrap();
        let pairs: Vec<(&str, &str)> = places
            .iter()
            .map(|p| (p["name"].as_str().unwrap(), p["source"].as_str().unwrap()))
            .collect();
        assert!(pairs.contains(&("lr-only", "lightroom")), "{pairs:?}");
        assert!(pairs.contains(&("shared-shoot", "lightroom")), "{pairs:?}");
        assert!(pairs.contains(&("gc-only", "greycard")), "{pairs:?}");
        assert!(pairs.contains(&("dt-only", "darktable")), "{pairs:?}");
        let shared_count = pairs.iter().filter(|(n, _)| *n == "shared-shoot").count();
        assert_eq!(shared_count, 1, "canonical path deduplicated: {pairs:?}");
    }
}
