//! Noticing that one of Conrod's own models has a newer build.
//!
//! The Spotter and the Decider live in public Hugging Face repositories. A new
//! build arrives either as the same file name with new contents (its LFS
//! SHA-256 changes) or as a new file name: a higher `-vN-` version, or another
//! quantisation of the version the photographer has. This module is the pure
//! half: the file name grammar, the repository listing, the comparison, the
//! once-a-day throttle and the plain reason an update has to wait. Fetching the
//! listing, hashing files and installing live in the engine.

use crate::models;
use serde::{Deserialize, Serialize};

/// One built-in model Conrod checks for updates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tracked {
    /// Stable key in update ids and progress rows. Never shown.
    pub id: &'static str,
    /// The product name the photographer sees.
    pub name: &'static str,
    /// The Hugging Face repository, `owner/name`.
    pub repo: &'static str,
    /// The compiled-in file names. The pointer file may name newer ones.
    pub weights: &'static str,
    pub mmproj: &'static str,
    /// The pointer file's roles for the two files (see [`models::ROLES`]).
    pub weights_role: &'static str,
    pub mmproj_role: &'static str,
    /// The Smaller build's own roles: installing it never replaces the Best
    /// files (see [`crate::model_size`]).
    pub small_weights_role: &'static str,
    pub small_mmproj_role: &'static str,
}

/// The models an update check looks at.
pub const TRACKED: [Tracked; 2] = [
    Tracked {
        id: "spotter",
        name: "Conrod Spotter",
        repo: "kapsikkum/conrod-spotter-2b",
        weights: models::SPOTTER,
        mmproj: models::SPOTTER_MMPROJ,
        weights_role: "spotter",
        mmproj_role: "spotter-mmproj",
        small_weights_role: "spotter-small",
        small_mmproj_role: "spotter-small-mmproj",
    },
    Tracked {
        id: "decider",
        name: "Conrod Decider",
        repo: "kapsikkum/conrod-decider-2b",
        weights: models::DECIDER_2B,
        mmproj: models::DECIDER_2B_MMPROJ,
        weights_role: "decider",
        mmproj_role: "decider-mmproj",
        small_weights_role: "decider-small",
        small_mmproj_role: "decider-small-mmproj",
    },
];

/// A tracked model by its id.
pub fn tracked(id: &str) -> Option<&'static Tracked> {
    TRACKED.iter().find(|model| model.id == id)
}

/// The repository listing: only the repo is named, nothing about this PC.
pub fn tree_url(repo: &str) -> String {
    format!("https://huggingface.co/api/models/{repo}/tree/main")
}

/// Where one file of a repository downloads from.
pub fn file_url(repo: &str, path: &str) -> String {
    format!("https://huggingface.co/{repo}/resolve/main/{path}")
}

/// A Conrod model file name, taken apart:
/// `conrod-<family>-<size>-v<N>-<quant>.gguf`, or the vision projector
/// `mmproj-conrod-<family>-<size>-v<N>-f16.gguf`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileName {
    pub family: String,
    pub size: String,
    pub version: u32,
    /// `q8_0`, `q4_k_m`; the projector's precision (`f16`) for an mmproj.
    pub quant: String,
    pub mmproj: bool,
}

impl FileName {
    /// `v4-q8_0`: the short tag the screen turns into words.
    pub fn tag(&self) -> String {
        format!("v{}-{}", self.version, self.quant)
    }

    fn same_model(&self, other: &FileName) -> bool {
        self.family == other.family && self.size == other.size
    }
}

fn word(part: &str) -> bool {
    !part.is_empty()
        && part
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '.')
}

/// A bare file name with no folder in it, so it can only land in the models folder.
pub fn plain_file_name(name: &str) -> bool {
    !name.is_empty() && !name.starts_with('.') && !name.contains(['/', '\\', ':'])
}

/// Parse a Conrod model file name; anything else is `None`.
pub fn parse_name(name: &str) -> Option<FileName> {
    if !plain_file_name(name) {
        return None;
    }
    let stem = name.strip_suffix(".gguf")?;
    let (mmproj, stem) = match stem.strip_prefix("mmproj-") {
        Some(rest) => (true, rest),
        None => (false, stem),
    };
    let parts: Vec<&str> = stem.strip_prefix("conrod-")?.split('-').collect();
    let n = parts.len();
    if n < 4 {
        return None;
    }
    let quant = parts[n - 1];
    let version = parts[n - 2].strip_prefix('v')?.parse::<u32>().ok()?;
    let size = parts[n - 3];
    let family = &parts[..n - 3];
    if !word(quant) || !word(size) || !family.iter().all(|part| word(part)) {
        return None;
    }
    if !size.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(FileName {
        family: family.join("-"),
        size: size.to_string(),
        version,
        quant: quant.to_string(),
        mmproj,
    })
}

/// One file in the repository listing. `sha256` is the LFS object id, which
/// only big (LFS) files have; a small git file has none and is never offered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteFile {
    pub path: String,
    pub size: u64,
    pub sha256: Option<String>,
}

/// Whether `text` is a full lower- or upper-case SHA-256 in hex.
pub fn is_sha256(text: &str) -> bool {
    text.len() == 64 && text.chars().all(|c| c.is_ascii_hexdigit())
}

/// Read `GET /api/models/<repo>/tree/main`: a list of `{type, path, size,
/// lfs: {oid, size}}`. Folders and entries without a path are skipped.
pub fn parse_tree(text: &str) -> Result<Vec<RemoteFile>, String> {
    let value: serde_json::Value = serde_json::from_str(text)
        .map_err(|e| format!("The model list from Hugging Face could not be read: {e}"))?;
    let list = value
        .as_array()
        .ok_or("The model list from Hugging Face was not a list.")?;
    Ok(list
        .iter()
        .filter(|entry| entry["type"].as_str().is_none_or(|kind| kind == "file"))
        .filter_map(|entry| {
            let path = entry["path"].as_str()?.to_string();
            let lfs = &entry["lfs"];
            let sha256 = lfs["oid"]
                .as_str()
                .map(|oid| oid.trim_start_matches("sha256:").to_ascii_lowercase())
                .filter(|oid| is_sha256(oid));
            let size = lfs["size"]
                .as_u64()
                .or_else(|| entry["size"].as_u64())
                .unwrap_or(0);
            Some(RemoteFile { path, size, sha256 })
        })
        .collect())
}

/// What kind of news an update is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// The same file name, with new contents upstream.
    Changed,
    /// A higher version of the model.
    NewerVersion,
    /// Another quantisation of the version on this PC (a smaller or larger
    /// build). Offered, but not announced as waiting.
    NewVariant,
}

/// One file an update fetches, and the pointer role it takes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateFile {
    pub name: String,
    pub role: String,
    pub size: u64,
    pub sha256: String,
    pub url: String,
}

/// An update Conrod can offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelUpdate {
    /// Names exactly what would be fetched, so a second change upstream is a new offer.
    pub id: String,
    /// The tracked model's id (`spotter`, `decider`).
    pub model: String,
    pub kind: Kind,
    /// The product name.
    pub name: String,
    /// `v4-q8_0` tags, before and after.
    pub from: String,
    pub to: String,
    pub files: Vec<UpdateFile>,
    pub total_bytes: u64,
}

impl ModelUpdate {
    /// Whether this is news worth a dot: a changed or newer model, not a variant.
    pub fn waiting(&self) -> bool {
        self.kind != Kind::NewVariant
    }

    /// Whether this offer adds the Smaller build beside the Best one (its
    /// files take the Smaller roles), rather than replacing what is in use.
    pub fn adds_size(&self) -> bool {
        self.kind == Kind::NewVariant
            && self
                .files
                .iter()
                .any(|file| crate::model_size::small_role(&file.role))
    }
}

/// What is on this PC for one tracked model: the file names in use and their
/// hashes, when known (`None` while a file has not been hashed yet).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Installed {
    pub weights: String,
    pub mmproj: String,
    pub weights_sha256: Option<String>,
    pub mmproj_sha256: Option<String>,
    /// The model's other files already on this PC (the other size's), so a
    /// size that is installed is never offered again.
    pub extra: Vec<String>,
}

fn offer(
    model: &Tracked,
    kind: Kind,
    from: String,
    to: String,
    files: Vec<UpdateFile>,
) -> ModelUpdate {
    let total_bytes = files.iter().map(|file| file.size).sum();
    let label = match kind {
        Kind::Changed => "changed",
        Kind::NewerVersion => "newer",
        Kind::NewVariant => "variant",
    };
    let stamp = files
        .iter()
        .map(|file| file.sha256.get(..12).unwrap_or(file.sha256.as_str()))
        .collect::<Vec<_>>()
        .join("-");
    ModelUpdate {
        id: format!("{}:{label}:{to}:{stamp}", model.id),
        model: model.id.to_string(),
        kind,
        name: model.name.to_string(),
        from,
        to,
        files,
        total_bytes,
    }
}

/// Compare one installed model with its repository listing.
///
/// A newer version (with its projector published) wins and is the only offer.
/// Otherwise a file whose upstream hash differs from the local one is offered
/// as changed. Otherwise every other quantisation of the same version is
/// offered as a variant. Unknown local hashes never count as changed.
pub fn compare(model: &Tracked, have: &Installed, remote: &[RemoteFile]) -> Vec<ModelUpdate> {
    let file = |entry: &RemoteFile, role: &str| {
        entry.sha256.as_ref().map(|sha256| UpdateFile {
            name: entry.path.clone(),
            role: role.to_string(),
            size: entry.size,
            sha256: sha256.clone(),
            url: file_url(model.repo, &entry.path),
        })
    };
    let parsed: Vec<(&RemoteFile, FileName)> = remote
        .iter()
        .filter(|entry| entry.sha256.is_some())
        .filter_map(|entry| parse_name(&entry.path).map(|name| (entry, name)))
        .collect();
    let mine = parse_name(&have.weights).filter(|name| !name.mmproj);
    let projector = |version: u32, mine: &FileName| {
        parsed
            .iter()
            .filter(|(_, name)| name.mmproj && name.same_model(mine) && name.version == version)
            .min_by_key(|(_, name)| (name.quant != "f16", name.quant.clone()))
            .map(|(entry, _)| *entry)
    };

    if let Some(mine) = &mine {
        let newest = parsed
            .iter()
            .filter(|(_, name)| {
                !name.mmproj
                    && name.same_model(mine)
                    && name.version > mine.version
                    && projector(name.version, mine).is_some()
            })
            .map(|(_, name)| name.version)
            .max();
        if let Some(version) = newest {
            // The same quantisation as now when it is there, else the 8-bit build.
            let pick = parsed
                .iter()
                .filter(|(_, name)| {
                    !name.mmproj && name.same_model(mine) && name.version == version
                })
                .min_by_key(|(_, name)| {
                    (
                        name.quant != mine.quant,
                        name.quant != "q8_0",
                        name.quant.clone(),
                    )
                });
            if let (Some((weights, name)), Some(proj)) = (pick, projector(version, mine)) {
                let files: Vec<UpdateFile> = [
                    file(weights, model.weights_role),
                    file(proj, model.mmproj_role),
                ]
                .into_iter()
                .flatten()
                .collect();
                return vec![offer(
                    model,
                    Kind::NewerVersion,
                    mine.tag(),
                    name.tag(),
                    files,
                )];
            }
        }
    }

    let changed: Vec<UpdateFile> = [
        (&have.weights, &have.weights_sha256, model.weights_role),
        (&have.mmproj, &have.mmproj_sha256, model.mmproj_role),
    ]
    .into_iter()
    .filter_map(|(name, local, role)| {
        let local = local.as_deref()?;
        let entry = remote.iter().find(|entry| &entry.path == name)?;
        let upstream = entry.sha256.as_deref()?;
        if upstream.eq_ignore_ascii_case(local) {
            return None;
        }
        file(entry, role)
    })
    .collect();
    if !changed.is_empty() {
        let tag = mine
            .as_ref()
            .map(FileName::tag)
            .unwrap_or_else(|| have.weights.clone());
        return vec![offer(model, Kind::Changed, tag.clone(), tag, changed)];
    }

    let Some(mine) = &mine else {
        return Vec::new();
    };
    let mut variants: Vec<&(&RemoteFile, FileName)> = parsed
        .iter()
        .filter(|(_, name)| {
            !name.mmproj
                && name.same_model(mine)
                && name.version == mine.version
                && name.quant != mine.quant
        })
        .collect();
    variants.sort_by(|a, b| a.1.quant.cmp(&b.1.quant));
    let mut out = Vec::new();
    for (weights, name) in variants {
        // The Smaller build Conrod knows by name is the same model's other
        // size: offered with its own roles and projector, and never again
        // once it is on this PC.
        let known = crate::model_size::variant_for_weights(&weights.path)
            .filter(|variant| variant.model.id() == model.id)
            .filter(|variant| variant.size == crate::model_size::ModelSize::Small);
        if let Some(variant) = known {
            if have.extra.iter().any(|file| file == &weights.path) {
                continue;
            }
            let mut files: Vec<UpdateFile> = file(weights, model.small_weights_role)
                .into_iter()
                .collect();
            let shared = variant.mmproj == have.mmproj;
            if !shared && !have.extra.iter().any(|file| file == variant.mmproj) {
                let Some(proj) = remote.iter().find(|entry| entry.path == variant.mmproj) else {
                    continue;
                };
                let Some(proj) = file(proj, model.small_mmproj_role) else {
                    continue;
                };
                files.push(proj);
            }
            out.push(offer(
                model,
                Kind::NewVariant,
                mine.tag(),
                name.tag(),
                files,
            ));
            continue;
        }
        let Some(proj) = projector(name.version, mine) else {
            continue;
        };
        let mut files: Vec<UpdateFile> = file(weights, model.weights_role).into_iter().collect();
        if proj.path != have.mmproj {
            files.extend(file(proj, model.mmproj_role));
        }
        out.push(offer(
            model,
            Kind::NewVariant,
            mine.tag(),
            name.tag(),
            files,
        ));
    }
    out
}

/// How long a successful check is trusted: once a day.
pub const CHECK_EVERY_SECS: u64 = 24 * 60 * 60;
/// How long after a failed attempt the background check tries again.
pub const RETRY_AFTER_SECS: u64 = 6 * 60 * 60;

/// Whether the background check should run now. `last_ok` is the last check
/// that got an answer, `last_try` the last attempt of any outcome. A clock that
/// went backwards makes a check due rather than never.
pub fn check_due(last_ok: Option<u64>, last_try: Option<u64>, now: u64) -> bool {
    let elapsed = |at: u64, every: u64| now < at || now - at >= every;
    last_ok.is_none_or(|at| elapsed(at, CHECK_EVERY_SECS))
        && last_try.is_none_or(|at| elapsed(at, RETRY_AFTER_SECS))
}

/// Why an update cannot be installed right now, in plain words, or `None`.
pub fn busy_reason(scanning: bool, reading: bool, downloading: bool) -> Option<&'static str> {
    if scanning {
        Some("Conrod is busy with a scan. Update the model when the scan is done.")
    } else if reading {
        Some("Conrod is reading photos right now. Update the model when it is done.")
    } else if downloading {
        Some("Another download is running. Update the model when it finishes.")
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPOTTER_V4: &str = "conrod-spotter-2b-v4-q8_0.gguf";
    const SPOTTER_V4_MMPROJ: &str = "mmproj-conrod-spotter-2b-v4-f16.gguf";

    fn sha(c: char) -> String {
        c.to_string().repeat(64)
    }

    fn spotter() -> &'static Tracked {
        tracked("spotter").unwrap()
    }

    fn have(weights_sha: Option<char>, mmproj_sha: Option<char>) -> Installed {
        Installed {
            weights: SPOTTER_V4.into(),
            mmproj: SPOTTER_V4_MMPROJ.into(),
            weights_sha256: weights_sha.map(sha),
            mmproj_sha256: mmproj_sha.map(sha),
            extra: Vec::new(),
        }
    }

    /// A listing in the shape Hugging Face sends, one entry per (path, hash char, size).
    fn tree(files: &[(&str, char, u64)]) -> String {
        let mut entries = vec![
            r#"{"type":"file","oid":"0123","size":2100,"path":"README.md"}"#.to_string(),
            r#"{"type":"directory","oid":"4567","size":0,"path":"eval"}"#.to_string(),
        ];
        for (path, c, size) in files {
            entries.push(format!(
                r#"{{"type":"file","oid":"abcd","size":{size},"path":"{path}","lfs":{{"oid":"{}","size":{size},"pointerSize":135}}}}"#,
                sha(*c)
            ));
        }
        format!("[{}]", entries.join(","))
    }

    fn remote(files: &[(&str, char, u64)]) -> Vec<RemoteFile> {
        parse_tree(&tree(files)).unwrap()
    }

    #[test]
    fn the_file_name_grammar_reads_weights_and_projectors_and_refuses_the_rest() {
        let v4 = parse_name(SPOTTER_V4).unwrap();
        assert_eq!(v4.family, "spotter");
        assert_eq!(v4.size, "2b");
        assert_eq!(v4.version, 4);
        assert_eq!(v4.quant, "q8_0");
        assert!(!v4.mmproj);
        assert_eq!(v4.tag(), "v4-q8_0");
        let proj = parse_name(SPOTTER_V4_MMPROJ).unwrap();
        assert!(proj.mmproj);
        assert_eq!(proj.quant, "f16");
        assert!(proj.same_model(&v4));
        let small = parse_name("conrod-decider-2b-v12-q4_k_m.gguf").unwrap();
        assert_eq!((small.version, small.quant.as_str()), (12, "q4_k_m"));
        let hyphen = parse_name("conrod-race-cars-2b-v1-q8_0.gguf").unwrap();
        assert_eq!(hyphen.family, "race-cars");
        for bad in [
            "README.md",
            "conrod-spotter-2b-v4-q8_0.bin",
            "conrod-spotter-2b-q8_0.gguf",
            "conrod-spotter-2b-vx-q8_0.gguf",
            "conrod-spotter-big-v4-q8_0.gguf",
            "Qwen3VL-8B-Instruct-Q4_K_M.gguf",
            "sub/conrod-spotter-2b-v4-q8_0.gguf",
            "..\\conrod-spotter-2b-v4-q8_0.gguf",
            "conrod-spotter-2b-v4-Q8_0.gguf",
            "conrod-spotter-2b-v4-.gguf",
        ] {
            assert_eq!(parse_name(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_listing_keeps_lfs_hashes_and_skips_folders_and_git_files() {
        let files = remote(&[(SPOTTER_V4, 'a', 2_000)]);
        assert_eq!(files.len(), 2, "{files:?}");
        let readme = files.iter().find(|f| f.path == "README.md").unwrap();
        assert_eq!(readme.sha256, None, "a git oid is not a SHA-256");
        let weights = files.iter().find(|f| f.path == SPOTTER_V4).unwrap();
        assert_eq!(weights.sha256, Some(sha('a')));
        assert_eq!(weights.size, 2_000);
        assert!(parse_tree("{\"error\":\"nope\"}").is_err());
        assert!(parse_tree("not json").is_err());
        // Upper-case and prefixed oids still compare.
        let odd = format!(
            r#"[{{"type":"file","path":"x.gguf","size":3,"lfs":{{"oid":"sha256:{}","size":3}}}}]"#,
            sha('A')
        );
        assert_eq!(parse_tree(&odd).unwrap()[0].sha256, Some(sha('a')));
    }

    #[test]
    fn nothing_new_offers_nothing() {
        let listing = remote(&[(SPOTTER_V4, 'a', 2_000), (SPOTTER_V4_MMPROJ, 'b', 800)]);
        assert!(compare(spotter(), &have(Some('a'), Some('b')), &listing).is_empty());
        // Hashes not known yet: never guess "changed".
        assert!(compare(spotter(), &have(None, None), &listing).is_empty());
    }

    #[test]
    fn the_same_name_with_a_new_hash_is_a_changed_model() {
        let listing = remote(&[(SPOTTER_V4, 'c', 2_000), (SPOTTER_V4_MMPROJ, 'b', 800)]);
        let offers = compare(spotter(), &have(Some('a'), Some('b')), &listing);
        assert_eq!(offers.len(), 1, "{offers:?}");
        let update = &offers[0];
        assert_eq!(update.kind, Kind::Changed);
        assert_eq!(update.name, "Conrod Spotter");
        assert_eq!(
            (update.from.as_str(), update.to.as_str()),
            ("v4-q8_0", "v4-q8_0")
        );
        assert_eq!(update.files.len(), 1, "only the changed file is fetched");
        assert_eq!(update.files[0].name, SPOTTER_V4);
        assert_eq!(update.files[0].role, "spotter");
        assert_eq!(update.files[0].sha256, sha('c'));
        assert_eq!(
            update.files[0].url,
            "https://huggingface.co/kapsikkum/conrod-spotter-2b/resolve/main/conrod-spotter-2b-v4-q8_0.gguf"
        );
        assert_eq!(update.total_bytes, 2_000);
        assert!(update.waiting());
        assert!(update
            .id
            .starts_with("spotter:changed:v4-q8_0:cccccccccccc"));
    }

    #[test]
    fn a_higher_version_with_its_projector_is_the_only_offer() {
        let listing = remote(&[
            (SPOTTER_V4, 'c', 2_000),
            (SPOTTER_V4_MMPROJ, 'b', 800),
            ("conrod-spotter-2b-v5-q4_k_m.gguf", 'd', 1_100),
            ("conrod-spotter-2b-v5-q8_0.gguf", 'e', 2_100),
            ("mmproj-conrod-spotter-2b-v5-f16.gguf", 'f', 810),
            // A v6 whose projector is not uploaded yet is not offered.
            ("conrod-spotter-2b-v6-q8_0.gguf", '1', 2_200),
            // Another family's newer file is not ours.
            ("conrod-decider-2b-v9-q8_0.gguf", '2', 2_000),
            ("mmproj-conrod-decider-2b-v9-f16.gguf", '3', 800),
        ]);
        let offers = compare(spotter(), &have(Some('a'), Some('b')), &listing);
        assert_eq!(offers.len(), 1, "{offers:?}");
        let update = &offers[0];
        assert_eq!(update.kind, Kind::NewerVersion);
        assert_eq!(
            (update.from.as_str(), update.to.as_str()),
            ("v4-q8_0", "v5-q8_0")
        );
        let names: Vec<_> = update.files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "conrod-spotter-2b-v5-q8_0.gguf",
                "mmproj-conrod-spotter-2b-v5-f16.gguf"
            ]
        );
        let roles: Vec<_> = update.files.iter().map(|f| f.role.as_str()).collect();
        assert_eq!(roles, ["spotter", "spotter-mmproj"]);
        assert_eq!(update.total_bytes, 2_910);
    }

    #[test]
    fn a_newer_version_keeps_the_quantisation_on_this_pc() {
        let listing = remote(&[
            ("conrod-spotter-2b-v5-q4_k_m.gguf", 'd', 1_100),
            ("conrod-spotter-2b-v5-q8_0.gguf", 'e', 2_100),
            ("mmproj-conrod-spotter-2b-v5-f16.gguf", 'f', 810),
        ]);
        let mut small = have(Some('a'), Some('b'));
        small.weights = "conrod-spotter-2b-v4-q4_k_m.gguf".into();
        let offers = compare(spotter(), &small, &listing);
        assert_eq!(offers[0].to, "v5-q4_k_m");
        // Only another quantisation at the new version: the 8-bit one is not
        // there, so the first one in order is offered.
        let listing = remote(&[
            ("conrod-spotter-2b-v5-q5_k_m.gguf", 'd', 1_300),
            ("conrod-spotter-2b-v5-q6_k.gguf", 'e', 1_500),
            ("mmproj-conrod-spotter-2b-v5-f16.gguf", 'f', 810),
        ]);
        let offers = compare(spotter(), &have(Some('a'), Some('b')), &listing);
        assert_eq!(offers[0].to, "v5-q5_k_m");
    }

    #[test]
    fn another_quantisation_of_the_same_version_is_a_variant_without_the_shared_projector() {
        let listing = remote(&[
            (SPOTTER_V4, 'a', 2_000),
            (SPOTTER_V4_MMPROJ, 'b', 800),
            ("conrod-spotter-2b-v4-q4_k_m.gguf", 'd', 1_100),
        ]);
        let offers = compare(spotter(), &have(Some('a'), Some('b')), &listing);
        assert_eq!(offers.len(), 1, "{offers:?}");
        let update = &offers[0];
        assert_eq!(update.kind, Kind::NewVariant);
        assert!(!update.waiting(), "a variant is offered, not announced");
        assert_eq!(update.to, "v4-q4_k_m");
        assert_eq!(update.files.len(), 1, "the projector on this PC is shared");
        assert_eq!(update.files[0].name, "conrod-spotter-2b-v4-q4_k_m.gguf");
        assert_eq!(update.total_bytes, 1_100);
    }

    #[test]
    fn the_smaller_build_is_the_same_models_other_size_and_never_offered_twice() {
        // The Spotter's Smaller build shares the projector on this PC.
        let listing = remote(&[
            (SPOTTER_V4, 'a', 2_000),
            (SPOTTER_V4_MMPROJ, 'b', 800),
            (models::SPOTTER_SMALL, 'd', 1_100),
        ]);
        let offers = compare(spotter(), &have(Some('a'), Some('b')), &listing);
        assert_eq!(offers.len(), 1, "{offers:?}");
        let update = &offers[0];
        assert_eq!(update.kind, Kind::NewVariant);
        assert!(update.adds_size(), "it adds a size, it replaces nothing");
        assert_eq!(update.files.len(), 1);
        assert_eq!(update.files[0].role, "spotter-small");
        // Once it is on this PC it is not an update again.
        let mut both = have(Some('a'), Some('b'));
        both.extra.push(models::SPOTTER_SMALL.into());
        assert!(compare(spotter(), &both, &listing).is_empty());

        // The Decider's Smaller build brings its own 8-bit projector.
        let decider = tracked("decider").unwrap();
        let mine = Installed {
            weights: models::DECIDER_2B.into(),
            mmproj: models::DECIDER_2B_MMPROJ.into(),
            weights_sha256: Some(sha('a')),
            mmproj_sha256: Some(sha('b')),
            extra: Vec::new(),
        };
        let listing = remote(&[
            (models::DECIDER_2B, 'a', 2_000),
            (models::DECIDER_2B_MMPROJ, 'b', 800),
            (models::DECIDER_SMALL, 'd', 1_300),
            (models::DECIDER_SMALL_MMPROJ, 'e', 400),
        ]);
        let offers = compare(decider, &mine, &listing);
        assert_eq!(offers.len(), 1, "{offers:?}");
        let roles: Vec<_> = offers[0].files.iter().map(|f| f.role.as_str()).collect();
        assert_eq!(roles, ["decider-small", "decider-small-mmproj"]);
        assert_eq!(offers[0].total_bytes, 1_700);
        assert!(offers[0].adds_size());
        // Its projector not published yet: not offered.
        let partial = remote(&[(models::DECIDER_SMALL, 'd', 1_300)]);
        assert!(compare(decider, &mine, &partial).is_empty());
        // Installed: quiet.
        let mut both = mine.clone();
        both.extra.push(models::DECIDER_SMALL.into());
        both.extra.push(models::DECIDER_SMALL_MMPROJ.into());
        assert!(compare(decider, &both, &listing).is_empty());
        // A plain newer version still replaces Best, and never adds a size.
        let newer = remote(&[
            ("conrod-decider-2b-v5-q8_0.gguf", 'f', 2_000),
            ("mmproj-conrod-decider-2b-v5-f16.gguf", '1', 800),
        ]);
        let offers = compare(decider, &mine, &newer);
        assert_eq!(offers[0].kind, Kind::NewerVersion);
        assert!(!offers[0].adds_size());
    }

    #[test]
    fn a_pointer_named_newer_install_compares_from_its_own_version() {
        let listing = remote(&[
            ("conrod-spotter-2b-v5-q8_0.gguf", 'e', 2_100),
            ("mmproj-conrod-spotter-2b-v5-f16.gguf", 'f', 810),
        ]);
        let now = Installed {
            weights: "conrod-spotter-2b-v5-q8_0.gguf".into(),
            mmproj: "mmproj-conrod-spotter-2b-v5-f16.gguf".into(),
            weights_sha256: Some(sha('e')),
            mmproj_sha256: Some(sha('f')),
            extra: Vec::new(),
        };
        assert!(compare(spotter(), &now, &listing).is_empty());
    }

    #[test]
    fn the_check_runs_once_a_day_and_a_failure_waits_before_retrying() {
        let day = CHECK_EVERY_SECS;
        let t0 = 1_800_000_000;
        assert!(check_due(None, None, t0), "never checked");
        assert!(!check_due(Some(t0), Some(t0), t0 + 60));
        assert!(!check_due(Some(t0), Some(t0), t0 + day - 1));
        assert!(check_due(Some(t0), Some(t0), t0 + day));
        // A failed attempt an hour ago holds the next try back...
        assert!(!check_due(Some(t0), Some(t0 + day), t0 + day + 3600));
        // ...until the retry gap has passed.
        assert!(check_due(
            Some(t0),
            Some(t0 + day),
            t0 + day + RETRY_AFTER_SECS
        ));
        assert!(
            !check_due(None, Some(t0), t0 + 60),
            "never answered, tried just now"
        );
        // A clock that went backwards does not stop checks for good.
        assert!(check_due(Some(t0), Some(t0), t0 - 10));
    }

    #[test]
    fn an_update_waits_for_a_scan_a_read_or_another_download() {
        assert_eq!(busy_reason(false, false, false), None);
        assert!(busy_reason(true, true, true).unwrap().contains("scan"));
        assert!(busy_reason(false, true, false)
            .unwrap()
            .contains("reading photos"));
        assert!(busy_reason(false, false, true)
            .unwrap()
            .contains("Another download"));
        for reason in [
            busy_reason(true, false, false),
            busy_reason(false, true, false),
            busy_reason(false, false, true),
        ] {
            assert!(!reason.unwrap().contains('\u{2014}'), "no em dashes");
        }
    }

    #[test]
    fn the_urls_name_only_the_repository() {
        assert_eq!(
            tree_url("kapsikkum/conrod-decider-2b"),
            "https://huggingface.co/api/models/kapsikkum/conrod-decider-2b/tree/main"
        );
        for model in TRACKED {
            assert!(model.repo.starts_with("kapsikkum/conrod-"));
            assert_eq!(
                models::role_of(model.weights),
                Some(model.weights_role),
                "{}",
                model.id
            );
            assert_eq!(models::role_of(model.mmproj), Some(model.mmproj_role));
        }
    }
}
