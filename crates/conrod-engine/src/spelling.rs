//! How a folder is spelled. On Windows the same place has several names: a
//! mapped drive `Z:\shoot` is `\\?\UNC\server\share\shoot` to the system, and
//! Lightroom says `Z:\shoot`. The photographer's spelling is kept as long as
//! the system's name for the place is on another drive or share than the one
//! they used; an album that already exists under the system's name keeps being
//! used, so that nothing is added twice. Everything here that takes text works
//! on any system, so that the rules are tested everywhere.
use std::io;
use std::path::{Path, PathBuf};

use rusqlite::{Connection, OptionalExtension};

use crate::desktop::Result;
use crate::err;

/// `path` as the photographer sees it: without the `\\?\` of the system's own
/// spelling. `\\?\UNC\server\share\x` is `\\server\share\x`, `\\?\C:\x` is `C:\x`.
pub(crate) fn plain(path: &str) -> String {
    let path = path.trim();
    if let Some(rest) = path.strip_prefix(r"\\?\") {
        if let Some(share) = rest
            .get(..4)
            .filter(|head| head.eq_ignore_ascii_case(r"UNC\"))
        {
            return format!(r"\\{}", &rest[share.len()..]);
        }
        let bytes = rest.as_bytes();
        if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
            return rest.to_string();
        }
    }
    path.to_string()
}

/// The drive (`z:`) or share (`\\server\share`) a path is on, in lower case.
pub(crate) fn volume(path: &str) -> Option<String> {
    let path = plain(path).replace('/', "\\");
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some(path[..2].to_lowercase());
    }
    let rest = path.strip_prefix(r"\\")?;
    let mut names = rest.split('\\').filter(|name| !name.is_empty());
    let server = names.next()?;
    Some(match names.next() {
        Some(share) => format!(r"\\{server}\{share}").to_lowercase(),
        None => format!(r"\\{server}").to_lowercase(),
    })
}

/// A path in the one spelling that is compared: plain, `\` between, lower case.
pub(crate) fn windows_key(path: &str) -> String {
    plain(path).replace('/', "\\").to_lowercase()
}

/// A path without `.`, `..`, doubled or trailing separators, `\` between and
/// plain, as the photographer's own spelling of an absolute path.
pub(crate) fn tidy(path: &str) -> String {
    let (head, names) = split(path);
    join(&head, &names)
}

fn split(path: &str) -> (String, Vec<String>) {
    let path = plain(path).replace('/', "\\");
    let head = &path[..head_len(&path)];
    let mut names: Vec<String> = Vec::new();
    for name in path[head.len()..].split('\\') {
        match name {
            "" | "." => {}
            ".." => {
                names.pop();
            }
            name => names.push(name.to_string()),
        }
    }
    (head.to_string(), names)
}

/// How much of a plain path with `\` between is its drive or share.
fn head_len(path: &str) -> usize {
    let bytes = path.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return 2;
    }
    if !path.starts_with(r"\\") {
        return 0;
    }
    let mut at = 2;
    for _ in 0..2 {
        let rest = &path[at..];
        let start = at + rest.len() - rest.trim_start_matches('\\').len();
        let end = path[start..].find('\\').map_or(path.len(), |i| start + i);
        at = end;
        if end == start {
            break;
        }
    }
    at
}

fn join(head: &str, names: &[String]) -> String {
    if names.is_empty() {
        return if head.ends_with(':') {
            format!(r"{head}\")
        } else if head.is_empty() {
            r"\".to_string()
        } else {
            head.to_string()
        };
    }
    format!(r"{head}\{}", names.join(r"\"))
}

/// Whether the system's name for a place is on another drive or share than the
/// one that was given: then the given one is kept.
pub(crate) fn keep_given(given: &str, canonical: &str) -> bool {
    match (volume(given), volume(canonical)) {
        (Some(given), Some(canonical)) => given != canonical,
        (Some(_), None) => true,
        (None, _) => false,
    }
}

/// `path` with its first part `from` put as `to`, when it lies under `from`
/// (letters and separators as Windows takes them). `None` when it does not.
pub(crate) fn swap_root(path: &str, from: &str, to: &str) -> Option<String> {
    let path = plain(path);
    let from = plain(from);
    let from = from.trim_end_matches(['\\', '/']);
    let same = |a: char, b: char| {
        (matches!(a, '/' | '\\') && matches!(b, '/' | '\\'))
            || a.to_lowercase().eq(b.to_lowercase())
    };
    let mut have = path.char_indices();
    for want in from.chars() {
        let (_, got) = have.next()?;
        if !same(got, want) {
            return None;
        }
    }
    let rest = match have.next() {
        None => "",
        Some((at, '\\' | '/')) => &path[at..],
        Some(_) => return None,
    };
    if rest.trim_start_matches(['\\', '/']).is_empty() {
        return Some(to.to_string());
    }
    Some(format!("{}{rest}", to.trim_end_matches(['\\', '/'])))
}

/// What Lightroom calls the folder of an album that is stored under another
/// spelling: the request named `request`, which the system calls `canonical`,
/// and the album's folder is `album_root` (the same folder or one above). The
/// request's own spelling is cut down to that folder. `None` when the names do
/// not line up (a junction in the middle, say).
pub(crate) fn sent_root(request: &str, canonical: &str, album_root: &str) -> Option<String> {
    let (_, canon) = split(canonical);
    let (_, root) = split(album_root);
    let (head, asked) = split(request);
    let lower = |names: &[String]| {
        names
            .iter()
            .map(|name| name.to_lowercase())
            .collect::<Vec<_>>()
    };
    if canon.len() < root.len() || lower(&canon[..root.len()]) != lower(&root) {
        return None;
    }
    let extra = &canon[root.len()..];
    if asked.len() < extra.len() {
        return None;
    }
    let keep = asked.len() - extra.len();
    if lower(&asked[keep..]) != lower(extra) {
        return None;
    }
    Some(join(&head, &asked[..keep]))
}

/// The drive letters that stand for another place: `(Z, \\server\share)` for a
/// mapped network drive, `(S, C:\real\folder)` for a `subst` drive. Asked of
/// Windows' own list of connections, which it keeps in the session: the
/// server is not asked, so a NAS that sleeps or is gone holds nobody. Nothing
/// on other systems. The answer is kept for half a minute.
pub(crate) fn shares() -> Vec<(char, String)> {
    #[cfg(test)]
    if let Some(fixed) = FIXED_SHARES.with(|fixed| fixed.borrow().clone()) {
        return fixed;
    }
    #[cfg(windows)]
    {
        use std::sync::Mutex;
        use std::time::{Duration, Instant};
        static LAST: Mutex<Option<(Instant, Vec<(char, String)>)>> = Mutex::new(None);
        let mut last = crate::lock(&LAST);
        if let Some((at, found)) = last.as_ref() {
            if at.elapsed() < Duration::from_secs(30) {
                return found.clone();
            }
        }
        let found = windows::connections();
        *last = Some((Instant::now(), found.clone()));
        found
    }
    #[cfg(not(windows))]
    Vec::new()
}

#[cfg(test)]
thread_local! {
    static FIXED_SHARES: std::cell::RefCell<Option<Vec<(char, String)>>> =
        const { std::cell::RefCell::new(None) };
}

/// Tests: what [`shares`] says on this thread, until the guard is dropped.
#[cfg(test)]
pub(crate) fn fixed_shares(letters: &[(char, &str)]) -> impl Drop {
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            FIXED_SHARES.with(|fixed| *fixed.borrow_mut() = None);
        }
    }
    let list = letters
        .iter()
        .map(|(letter, place)| (*letter, place.to_string()))
        .collect();
    FIXED_SHARES.with(|fixed| *fixed.borrow_mut() = Some(list));
    Reset
}

#[cfg(windows)]
mod windows {
    #[link(name = "mpr")]
    extern "system" {
        fn WNetGetConnectionW(local: *const u16, remote: *mut u16, length: *mut u32) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn QueryDosDeviceW(name: *const u16, target: *mut u16, max: u32) -> u32;
    }

    /// A connection that is remembered but not made (the NAS is off): its name
    /// is still given.
    const CONNECTION_UNAVAILABLE: u32 = 1201;

    pub(super) fn connections() -> Vec<(char, String)> {
        let mut found = Vec::new();
        for letter in 'A'..='Z' {
            let local: Vec<u16> = format!("{letter}:\0").encode_utf16().collect();
            let mut name = [0u16; 1024];
            let mut length = name.len() as u32;
            let code =
                unsafe { WNetGetConnectionW(local.as_ptr(), name.as_mut_ptr(), &mut length) };
            if code == 0 || code == CONNECTION_UNAVAILABLE {
                if let Some(share) = text(&name).filter(|share| share.starts_with(r"\\")) {
                    found.push((letter, share));
                }
                continue;
            }
            let mut target = [0u16; 1024];
            let written = unsafe {
                QueryDosDeviceW(local.as_ptr(), target.as_mut_ptr(), target.len() as u32)
            };
            if written == 0 {
                continue;
            }
            // `subst S: C:\real` is `\??\C:\real`; a real drive is `\Device\...`.
            if let Some(place) =
                text(&target).and_then(|text| text.strip_prefix(r"\??\").map(str::to_string))
            {
                if place.as_bytes().get(1) == Some(&b':') {
                    found.push((letter, place));
                }
            }
        }
        found
    }

    fn text(buffer: &[u16]) -> Option<String> {
        let end = buffer.iter().position(|unit| *unit == 0)?;
        Some(String::from_utf16_lossy(&buffer[..end])).filter(|text| !text.is_empty())
    }
}

/// The other ways `path` can be spelled through the drive letters: the place
/// a letter stands for, the letters that stand for the place it is in. Not
/// `path` itself.
pub(crate) fn spellings(path: &str, shares: &[(char, String)]) -> Vec<String> {
    let mut found: Vec<String> = vec![path.to_string()];
    let key = |path: &str| windows_key(path).trim_end_matches('\\').to_string();
    let mut seen = vec![key(path)];
    let mut at = 0;
    while at < found.len() && found.len() < 32 {
        let here = found[at].clone();
        at += 1;
        for (letter, place) in shares {
            let drive = format!("{letter}:\\");
            for other in [
                swap_root(&here, &drive, place),
                swap_root(&here, place, &drive),
            ]
            .into_iter()
            .flatten()
            {
                let other_key = key(&other);
                if !seen.contains(&other_key) {
                    seen.push(other_key);
                    found.push(other);
                }
            }
        }
    }
    found.remove(0);
    found
}

/// The other spellings of an album's folder through the drive letters, for the
/// plug-in to compare as well: only ever a folder on a share or a `subst`
/// drive has any.
pub(crate) fn aliases_of(root: &str, shares: &[(char, String)], known: &[String]) -> Vec<String> {
    let root = plain(root);
    let mut found = spellings(&root, shares);
    // The spellings Lightroom used for this folder (a junction, a short
    // name), kept on the album when it was made from a request, and the
    // letters that stand for those.
    let mut seen: Vec<String> = found.iter().map(|path| same_key(path)).collect();
    seen.push(same_key(&root));
    for spelling in known {
        let spelling = plain(spelling);
        for other in std::iter::once(spelling.clone()).chain(spellings(&spelling, shares)) {
            if !seen.contains(&same_key(&other)) {
                seen.push(same_key(&other));
                found.push(other);
            }
        }
    }
    found
}

/// A folder's key for telling whether two spellings are one: no case, one
/// kind of separator, none at the end.
pub(crate) fn same_key(path: &str) -> String {
    windows_key(path).trim_end_matches('\\').to_string()
}

/// `key` under every other spelling in `roots` of the folder that holds it
/// (all normalised, as `normalize_path` does): own key not included.
pub(crate) fn respelled(key: &str, roots: &[String]) -> Vec<String> {
    let base = |root: &str| root.trim_end_matches('\\').to_string();
    for root in roots {
        let from = base(root);
        if from.is_empty() || !(key == from || key.starts_with(&format!("{from}\\"))) {
            continue;
        }
        let rest = &key[from.len()..];
        return roots
            .iter()
            .map(|other| base(other))
            .filter(|to| *to != from)
            .map(|to| {
                if rest.is_empty() && to.ends_with(':') {
                    format!("{to}\\")
                } else {
                    format!("{to}{rest}")
                }
            })
            .collect();
    }
    Vec::new()
}

/// A folder opened: where the system says it is, and the photographer's own
/// spelling of it when that has to be kept.
pub(crate) struct Opened {
    canonical: PathBuf,
    kept: Option<PathBuf>,
    /// The given path, tidy, when it is not the system's name for the folder
    /// (a junction, a short name): the root stays the system's, but Lightroom
    /// and the photographer know the folder by this one.
    spelled: Option<PathBuf>,
}

/// The spelling an album is stored and its photos are listed under, and the
/// other names of the same place, so that a photo already in the library under
/// any of them is found.
pub(crate) struct Folder {
    pub(crate) root: PathBuf,
    pub(crate) aliases: Vec<PathBuf>,
    /// How the photographer spelled the folder when that is not how it is
    /// stored: an album made for Lightroom remembers it.
    pub(crate) given: Option<PathBuf>,
}

/// Open a folder: the system's name for it, except on Windows when that is on
/// another drive or share than the one given (a mapped or `subst` drive); then
/// the given path, absolute and tidy. Folders on `C:` and everything on other
/// systems come out as `dunce::canonicalize` gives them.
pub(crate) fn open_folder(given: &Path) -> io::Result<Opened> {
    let canonical = dunce::canonicalize(given)?;
    let spelled = if cfg!(windows) {
        std::path::absolute(given)
            .ok()
            .and_then(|absolute| absolute.to_str().map(tidy))
            .filter(|spelled| same_key(spelled) != same_key(&canonical.to_string_lossy()))
            .map(PathBuf::from)
    } else {
        None
    };
    let kept = spelled
        .clone()
        .filter(|spelled| keep_given(&spelled.to_string_lossy(), &canonical.to_string_lossy()));
    Ok(Opened {
        canonical,
        kept,
        spelled,
    })
}

impl Opened {
    /// Whether the folder is a directory.
    pub(crate) fn is_dir(&self) -> bool {
        self.canonical.is_dir()
    }

    /// Which spelling the library goes on with: the first of the given one,
    /// the system's name and the spellings through drive letters under which
    /// an album exists already; else the given one.
    pub(crate) fn settle(self, db: &Connection) -> Result<Folder> {
        let mut names = vec![self.kept.clone().unwrap_or_else(|| self.canonical.clone())];
        if self.kept.is_some() {
            names.push(self.canonical.clone());
        }
        let letters = shares();
        for other in spellings(&names[0].to_string_lossy(), &letters) {
            names.push(PathBuf::from(other));
        }
        let mut first = 0;
        for (at, name) in names.iter().enumerate() {
            if album_of_root(db, name)?.is_some() {
                first = at;
                break;
            }
        }
        let root = names.remove(first);
        // The root's rules do not change, but the given spelling is one of
        // the folder's names whenever it is not the root itself.
        let given = self.spelled.filter(|spelled| {
            same_key(&spelled.to_string_lossy()) != same_key(&root.to_string_lossy())
        });
        if let Some(given) = &given {
            if !names
                .iter()
                .any(|name| same_key(&name.to_string_lossy()) == same_key(&given.to_string_lossy()))
            {
                names.push(given.clone());
            }
        }
        Ok(Folder {
            root,
            aliases: names,
            given,
        })
    }
}

impl Folder {
    /// The folder as the system names it, without anything else known about it.
    #[cfg(test)]
    pub(crate) fn only(root: PathBuf) -> Folder {
        Folder {
            root,
            aliases: Vec::new(),
            given: None,
        }
    }

    /// A photo's other names: the same file under the folder's other
    /// spellings.
    pub(crate) fn other_names(&self, path: &Path) -> Vec<PathBuf> {
        let text = path.to_string_lossy();
        let root = self.root.to_string_lossy();
        self.aliases
            .iter()
            .filter_map(|alias| swap_root(&text, &root, &alias.to_string_lossy()))
            .map(PathBuf::from)
            .collect()
    }

    /// A photo a request named, spelled as listing the folder would give it
    /// (on Windows: the folder's letters, whichever of its names the request
    /// used).
    pub(crate) fn as_listed(&self, named: &str) -> PathBuf {
        if !cfg!(windows) {
            return PathBuf::from(named);
        }
        self.listed(named)
    }

    /// [`Folder::as_listed`] with Windows' rules, whatever system this is.
    fn listed(&self, named: &str) -> PathBuf {
        let root = self.root.to_string_lossy();
        let swapped = swap_root(named, &root, &root).or_else(|| {
            self.aliases
                .iter()
                .find_map(|alias| swap_root(named, &alias.to_string_lossy(), &root))
        });
        PathBuf::from(swapped.unwrap_or_else(|| named.to_string()))
    }
}

/// The album whose root is `root`: spelled as stored (letters of any case),
/// and on Windows also in another spelling of the same text.
pub(crate) fn album_of_root(db: &Connection, root: &Path) -> Result<Option<i64>> {
    let text = root.to_string_lossy();
    let found: Option<i64> = db
        .query_row(
            "SELECT id FROM jobs WHERE root=?1 COLLATE NOCASE ORDER BY id LIMIT 1",
            [text.as_ref()],
            |r| r.get(0),
        )
        .optional()
        .map_err(err)?;
    if found.is_some() || !cfg!(windows) {
        return Ok(found);
    }
    let key = windows_key(&tidy(&text));
    let mut roots = db
        .prepare("SELECT id,root FROM jobs ORDER BY id")
        .map_err(err)?;
    let rows = roots
        .query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?)))
        .map_err(err)?;
    for row in rows {
        let (id, stored) = row.map_err(err)?;
        if windows_key(&tidy(&stored)) == key {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_s_own_spelling_is_taken_off_for_the_photographer() {
        assert_eq!(plain(r"\\?\UNC\nas\shoot\a.CR3"), r"\\nas\shoot\a.CR3");
        assert_eq!(plain(r"\\?\unc\nas\shoot"), r"\\nas\shoot");
        assert_eq!(plain(r"\\?\C:\Photos\a.CR3"), r"C:\Photos\a.CR3");
        assert_eq!(plain(r"Z:\shoot\a.CR3"), r"Z:\shoot\a.CR3");
        assert_eq!(plain(r"\\nas\shoot\a.CR3"), r"\\nas\shoot\a.CR3");
        assert_eq!(plain("/mnt/photos/a.CR3"), "/mnt/photos/a.CR3");
        assert_eq!(plain(r"\\?\Volume{1234}\a"), r"\\?\Volume{1234}\a");
    }

    #[test]
    fn a_drive_and_a_share_are_told_apart() {
        assert_eq!(volume(r"Z:\shoot"), Some("z:".into()));
        assert_eq!(volume("z:/shoot"), Some("z:".into()));
        assert_eq!(volume(r"\\?\C:\x"), Some("c:".into()));
        assert_eq!(volume(r"\\NAS\Shoot\day"), Some(r"\\nas\shoot".into()));
        assert_eq!(
            volume(r"\\?\UNC\NAS\Shoot\day"),
            Some(r"\\nas\shoot".into())
        );
        assert_eq!(volume(r"\\nas"), Some(r"\\nas".into()));
        assert_eq!(volume("/mnt/photos"), None);
        assert_eq!(volume(r"relative\path"), None);
    }

    #[test]
    fn a_given_path_is_tidied() {
        assert_eq!(tidy(r"Z:\shoot\day\..\day2\."), r"Z:\shoot\day2");
        assert_eq!(tidy("Z:/shoot//day/"), r"Z:\shoot\day");
        assert_eq!(tidy(r"Z:\"), r"Z:\");
        assert_eq!(tidy(r"Z:\..\.."), r"Z:\");
        assert_eq!(tidy(r"\\nas\share\a\..\b"), r"\\nas\share\b");
        assert_eq!(tidy(r"\\nas\share"), r"\\nas\share");
        assert_eq!(tidy(r"\\nas\share\"), r"\\nas\share");
        assert_eq!(tidy(r"\\nas\share\..\.."), r"\\nas\share");
        assert_eq!(tidy(r"\\?\UNC\nas\share\x"), r"\\nas\share\x");
        assert_eq!(tidy(r"\\?\C:\x\y"), r"C:\x\y");
    }

    #[test]
    fn the_given_spelling_is_kept_only_off_the_given_drive_or_share() {
        // a mapped drive, a share, a `subst` drive
        assert!(keep_given(r"Z:\shoot", r"\\?\UNC\nas\share\shoot"));
        assert!(keep_given(
            r"\\nas\share\shoot",
            r"\\?\UNC\other\share\shoot"
        ));
        assert!(keep_given(r"S:\shoot", r"C:\real\shoot"));
        // the same drive or share, whatever the letters or the verbatim prefix
        assert!(!keep_given(r"C:\Photos", r"\\?\C:\photos"));
        assert!(!keep_given(r"c:\link", r"C:\target"));
        assert!(!keep_given(
            r"\\NAS\share\shoot",
            r"\\?\UNC\nas\SHARE\shoot"
        ));
        // nothing here but a POSIX path
        assert!(!keep_given("/mnt/photos", "/srv/photos"));
        assert!(!keep_given("/mnt/photos", r"C:\x"));
    }

    #[test]
    fn a_path_is_put_under_another_spelling_of_its_folder() {
        let swap = |path, from, to| swap_root(path, from, to);
        assert_eq!(
            swap(
                r"Z:\shoot\day\a.CR3",
                r"Z:\shoot",
                r"\\?\UNC\nas\share\shoot"
            ),
            Some(r"\\?\UNC\nas\share\shoot\day\a.CR3".into())
        );
        assert_eq!(
            swap("z:/SHOOT/a.CR3", r"Z:\shoot\", r"\\?\UNC\nas\share\shoot"),
            Some(r"\\?\UNC\nas\share\shoot/a.CR3".into())
        );
        assert_eq!(
            swap(r"Z:\shoot", r"Z:\shoot", r"Y:\x"),
            Some(r"Y:\x".into())
        );
        assert_eq!(swap(r"Z:\shoot2\a.CR3", r"Z:\shoot", "Y:"), None);
        assert_eq!(swap(r"Z:\other\a.CR3", r"Z:\shoot", "Y:"), None);
        assert_eq!(swap(r"Z:\sho", r"Z:\shoot", "Y:"), None);
        assert_eq!(
            swap(r"Z:\a.CR3", r"Z:\", r"\\nas\share"),
            Some(r"\\nas\share\a.CR3".into())
        );
        assert_eq!(
            swap(r"\\?\UNC\nas\share\a.CR3", r"\\nas\share", r"Z:\"),
            Some(r"Z:\a.CR3".into())
        );
    }

    #[test]
    fn a_folder_lightroom_names_is_cut_down_to_the_albums_folder() {
        // the album stored as the system names it, Lightroom's own drive letter
        let root = r"\\?\UNC\nas\share\shoot";
        assert_eq!(
            sent_root(r"Z:\shoot", r"\\?\UNC\nas\share\shoot", root),
            Some(r"Z:\shoot".into())
        );
        assert_eq!(
            sent_root(r"Z:\shoot\day 2\", r"\\?\UNC\nas\share\shoot\day 2", root),
            Some(r"Z:\shoot".into())
        );
        assert_eq!(
            sent_root(r"z:\Shoot", r"\\?\UNC\nas\share\SHOOT", root),
            Some(r"z:\Shoot".into())
        );
        // a drive that is the share itself
        assert_eq!(
            sent_root(r"Z:\day", r"\\?\UNC\nas\share\day", r"\\nas\share"),
            Some(r"Z:\".into())
        );
        // names that do not line up, or an album elsewhere
        assert_eq!(
            sent_root(r"Z:\shoot\a", r"\\?\UNC\nas\share\shoot\b", root),
            None
        );
        assert_eq!(
            sent_root(r"Z:\shoot", r"\\?\UNC\nas\share\other", root),
            None
        );
        assert_eq!(
            sent_root(r"Z:\x", r"\\?\UNC\nas\share\a\b\x", r"\\nas\share\a"),
            None
        );
    }

    #[test]
    fn paths_are_compared_the_way_windows_does() {
        assert_eq!(
            windows_key(r"\\?\UNC\NAS\Share\A.cr3"),
            r"\\nas\share\a.cr3"
        );
        assert_eq!(windows_key("Z:/Shoot/A.CR3"), r"z:\shoot\a.cr3");
        assert_eq!(windows_key(r"\\?\C:\x"), windows_key(r"c:\X"));
    }

    fn album(db: &Connection, root: &str) -> i64 {
        conrod_store::create_job(db, Path::new(root), Some("A"), &serde_json::json!({})).unwrap()
    }

    fn opened(canonical: &str, kept: &str) -> Opened {
        Opened {
            canonical: PathBuf::from(canonical),
            kept: Some(PathBuf::from(kept)),
            spelled: Some(PathBuf::from(kept)),
        }
    }

    #[test]
    fn an_album_that_exists_under_the_systems_name_is_the_one_that_is_used() {
        let lib = crate::testkit::Lib::new("spelling");
        let db = lib.db();
        let canonical = r"\\?\UNC\nas\share\shoot";
        let fresh = opened(canonical, r"Z:\shoot").settle(&db).unwrap();
        assert_eq!(
            fresh.root,
            PathBuf::from(r"Z:\shoot"),
            "no album yet: as given"
        );
        assert_eq!(fresh.aliases, [PathBuf::from(canonical)]);

        album(&db, canonical);
        let old = opened(canonical, r"Z:\shoot").settle(&db).unwrap();
        assert_eq!(old.root, PathBuf::from(canonical), "beta 2's album wins");
        assert_eq!(old.aliases, [PathBuf::from(r"Z:\shoot")]);

        album(&db, r"Z:\shoot");
        let both = opened(canonical, r"Z:\shoot").settle(&db).unwrap();
        assert_eq!(both.root, PathBuf::from(r"Z:\shoot"), "the given one first");

        let plain = Opened {
            canonical: PathBuf::from("/photos/day"),
            kept: None,
            spelled: None,
        }
        .settle(&db)
        .unwrap();
        assert_eq!(
            (plain.root, plain.aliases),
            (PathBuf::from("/photos/day"), vec![])
        );
    }

    #[test]
    fn an_album_under_another_drive_letter_of_the_share_is_the_one_that_is_used() {
        let lib = crate::testkit::Lib::new("spelling-letters");
        let db = lib.db();
        let _letters = fixed_shares(&[('Z', r"\\nas\share"), ('Y', r"\\nas\share")]);
        album(&db, r"Y:\shoot");
        // asked for by its UNC name, as the system says it
        let folder = Opened {
            canonical: PathBuf::from(r"\\?\UNC\nas\share\shoot"),
            kept: None,
            spelled: None,
        }
        .settle(&db)
        .unwrap();
        assert_eq!(folder.root, PathBuf::from(r"Y:\shoot"));
        assert_eq!(folder.aliases.len(), 2, "{:?}", folder.aliases);
        let photo = Path::new(r"Y:\shoot\day\a.CR3");
        let others: Vec<String> = folder
            .other_names(photo)
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        assert!(
            others.contains(&r"Z:\shoot\day\a.CR3".to_string()),
            "{others:?}"
        );
        assert!(
            others
                .iter()
                .any(|other| other.ends_with(r"\shoot\day\a.CR3") && other.contains("nas")),
            "{others:?}"
        );
    }

    #[test]
    fn a_folder_has_a_spelling_for_every_letter_that_stands_for_its_share() {
        let letters = |list: &[(char, &str)]| -> Vec<(char, String)> {
            list.iter().map(|(l, p)| (*l, p.to_string())).collect()
        };
        let shares = letters(&[
            ('Z', r"\\nas\share"),
            ('Y', r"\\NAS\Share"),
            ('S', r"C:\real\day"),
        ]);
        let mut found = spellings(r"\\nas\share\shoot", &shares);
        found.sort();
        assert_eq!(found, [r"Y:\shoot", r"Z:\shoot"]);
        let mut found = spellings(r"Z:\shoot\a.CR3", &shares);
        found.sort();
        assert_eq!(found, [r"Y:\shoot\a.CR3", r"\\nas\share\shoot\a.CR3"]);
        assert_eq!(spellings(r"S:\", &shares), [r"C:\real\day"]);
        assert_eq!(spellings(r"C:\real\day\x", &shares), [r"S:\x"]);
        assert_eq!(spellings(r"Z:", &shares).len(), 2);
        assert!(spellings(r"D:\shoot", &shares).is_empty());
        assert!(spellings(r"\\nas\other\shoot", &shares).is_empty());
        assert!(spellings("/mnt/photos", &shares).is_empty());
        assert!(spellings(r"Z:\shoot", &[]).is_empty());
        assert_eq!(
            aliases_of(r"\\?\UNC\nas\share\shoot", &shares[..1], &[]),
            [r"Z:\shoot"]
        );
    }

    #[test]
    fn a_photo_is_known_by_either_name_of_its_folder() {
        let folder = Folder {
            root: PathBuf::from(r"Z:\shoot"),
            aliases: vec![PathBuf::from(r"\\?\UNC\nas\share\shoot")],
            given: None,
        };
        assert_eq!(
            folder.other_names(Path::new(r"Z:\shoot\day\a.CR3")),
            [PathBuf::from(r"\\?\UNC\nas\share\shoot\day\a.CR3")]
        );
        assert!(folder
            .other_names(Path::new(r"Z:\elsewhere\a.CR3"))
            .is_empty());
        assert!(Folder::only(PathBuf::from("/a"))
            .other_names(Path::new("/a/b"))
            .is_empty());
    }

    #[test]
    fn a_named_photo_is_spelled_as_listing_the_folder_would_give_it() {
        let folder = Folder {
            root: PathBuf::from(r"\\?\UNC\nas\share\shoot"),
            aliases: vec![PathBuf::from(r"Z:\shoot")],
            given: None,
        };
        let listed = folder.as_listed(r"Z:\shoot\day\a.CR3");
        let want = if cfg!(windows) {
            r"\\?\UNC\nas\share\shoot\day\a.CR3"
        } else {
            r"Z:\shoot\day\a.CR3"
        };
        assert_eq!(listed, PathBuf::from(want));
        let folder = Folder::only(PathBuf::from(r"Z:\Shoot"));
        let listed = folder.as_listed(r"z:\shoot\a.CR3");
        let want = if cfg!(windows) {
            r"Z:\Shoot\a.CR3"
        } else {
            r"z:\shoot\a.CR3"
        };
        assert_eq!(listed, PathBuf::from(want));
    }

    #[test]
    fn a_junction_or_short_name_on_the_same_drive_is_a_name_of_the_folder_too() {
        let lib = crate::testkit::Lib::new("spelling-junction");
        let db = lib.db();
        // the root stays the system's; the given spelling is one of its names
        let given = r"C:\Users\me\Pictures";
        let folder = Opened {
            canonical: PathBuf::from(r"C:\Data\Pictures"),
            kept: None,
            spelled: Some(PathBuf::from(given)),
        }
        .settle(&db)
        .unwrap();
        assert_eq!(folder.root, PathBuf::from(r"C:\Data\Pictures"));
        assert_eq!(folder.aliases, [PathBuf::from(given)]);
        assert_eq!(folder.given, Some(PathBuf::from(given)));
        assert_eq!(
            folder.other_names(Path::new(r"C:\Data\Pictures\day\a.CR3")),
            [PathBuf::from(r"C:\Users\me\Pictures\day\a.CR3")]
        );
        assert_eq!(
            folder.listed(r"c:\users\ME\pictures\day\a.CR3"),
            PathBuf::from(r"C:\Data\Pictures\day\a.CR3"),
            "a named photo is spelled as listing gives it"
        );

        // given as the system's own name: nothing more to know
        let same = Opened {
            canonical: PathBuf::from(r"C:\Data\Pictures"),
            kept: None,
            spelled: None,
        }
        .settle(&db)
        .unwrap();
        assert!(same.aliases.is_empty() && same.given.is_none());

        // an album under the system's name is the one that is used
        album(&db, r"C:\Data\Pictures");
        let again = Opened {
            canonical: PathBuf::from(r"C:\Data\Pictures"),
            kept: None,
            spelled: Some(PathBuf::from(given)),
        }
        .settle(&db)
        .unwrap();
        assert_eq!(again.root, PathBuf::from(r"C:\Data\Pictures"));
    }

    #[test]
    fn a_collection_and_then_the_folder_through_a_junction_add_nothing_twice() {
        let lib = crate::testkit::Lib::new("spelling-junction-twice");
        let image = lib.frame("a", None);
        // the collection named its photo by the junction
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            rusqlite::params![r"C:\Users\me\Pictures\a.CR3", image],
        );
        let db = lib.db();
        let folder = Opened {
            canonical: PathBuf::from(r"C:\Data\Pictures"),
            kept: None,
            spelled: Some(PathBuf::from(r"C:\Users\me\Pictures")),
        }
        .settle(&db)
        .unwrap();
        let listed = [
            PathBuf::from(r"C:\Data\Pictures\a.CR3"),
            PathBuf::from(r"C:\Data\Pictures\b.CR3"),
        ];
        let plan = crate::desktop::plan_import(&db, &folder, &listed).unwrap();
        assert_eq!(plan.fresh, [PathBuf::from(r"C:\Data\Pictures\b.CR3")]);
    }

    #[test]
    fn spellings_known_for_a_folder_are_told_to_the_plug_in_once() {
        let letters: Vec<(char, String)> = vec![('Z', r"\\nas\share".into())];
        let known = vec![
            r"C:\Users\me\Pictures".to_string(),
            r"c:/users/ME/pictures/".to_string(),
            r"C:\Data\Pictures".to_string(),
            r"Z:\Pictures".to_string(),
        ];
        assert_eq!(
            aliases_of(r"C:\Data\Pictures", &[], &known),
            [r"C:\Users\me\Pictures", r"Z:\Pictures"]
        );
        // the share's letters ride along with a spelling that is on a share
        let found = aliases_of(
            r"\\?\UNC\nas\share\Pictures",
            &letters,
            &[r"Z:\Pictures".into()],
        );
        assert_eq!(found, [r"Z:\Pictures"]);
        assert_eq!(
            aliases_of(r"C:\Data\Pictures", &letters, &[]),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_path_is_found_under_the_other_spellings_of_its_folder_and_nowhere_else() {
        let roots: Vec<String> = [r"\\nas\share\shoot", r"z:\shoot", r"c:\users\me\shoot"]
            .iter()
            .map(|root| root.to_string())
            .collect();
        assert_eq!(
            respelled(r"z:\shoot\day\a.cr3", &roots),
            [
                r"\\nas\share\shoot\day\a.cr3",
                r"c:\users\me\shoot\day\a.cr3"
            ]
        );
        assert_eq!(respelled(r"z:\shoot", &roots).len(), 2);
        assert!(respelled(r"z:\other\a.cr3", &roots).is_empty());
        assert!(respelled(r"z:\shoot2\a.cr3", &roots).is_empty());
        assert!(respelled(r"z:\shoot\a.cr3", &[]).is_empty());
        assert_eq!(
            respelled(
                r"\\nas\share\a.cr3",
                &[r"\\nas\share".into(), r"z:\".into()]
            ),
            [r"z:\a.cr3"]
        );
        assert_eq!(
            respelled(r"\\nas\share", &[r"\\nas\share".into(), r"z:\".into()]),
            [r"z:\"]
        );
    }

    #[test]
    fn a_photo_in_the_library_under_another_spelling_of_its_folder_is_not_imported_again() {
        let lib = crate::testkit::Lib::new("spelling-twice");
        let _letters = fixed_shares(&[('Z', r"\\nas\share")]);
        // beta 2 made the album above, from the system's name for the share
        let old = r"\\?\UNC\nas\share\shoot";
        lib.sql(
            "UPDATE jobs SET root=? WHERE id=?",
            rusqlite::params![old, lib.job],
        );
        let image = lib.frame("a", None);
        lib.sql(
            "UPDATE images SET path=? WHERE id=?",
            rusqlite::params![format!(r"{old}\day2\a.CR3"), image],
        );
        let db = lib.db();
        let plan = |opened: Opened, names: &[&str]| {
            let folder = opened.settle(&db).unwrap();
            let paths: Vec<PathBuf> = names
                .iter()
                .map(|name| {
                    PathBuf::from(format!(
                        r"{}\{name}",
                        folder.root.to_string_lossy().trim_end_matches('\\')
                    ))
                })
                .collect();
            let plan = crate::desktop::plan_import(&db, &folder, &paths).unwrap();
            (folder.root, plan.album, plan.fresh.len())
        };

        // a folder below that album, as Lightroom (the letter) says it
        let below = opened(r"\\?\UNC\nas\share\shoot\day2", r"Z:\shoot\day2");
        let (root, album, fresh) = plan(below, &["a.CR3", "b.CR3"]);
        assert_eq!(
            root,
            PathBuf::from(r"Z:\shoot\day2"),
            "no album of its own: as given"
        );
        assert_eq!((album, fresh), (None, 1), "a.CR3 is in the library already");

        // the folder above it
        let above = opened(r"\\?\UNC\nas\share", r"Z:\");
        let (_, _, fresh) = plan(above, &[r"shoot\day2\a.CR3", r"shoot\day2\c.CR3"]);
        assert_eq!(fresh, 1);

        // the album's own folder: its root is the one that is used
        let own = opened(old, r"Z:\shoot");
        let (root, album, fresh) = plan(own, &["a.CR3", "b.CR3"]);
        assert_eq!((root, album), (PathBuf::from(old), Some(lib_job(&lib))));
        assert_eq!(
            fresh, 2,
            "a.CR3 lies in the album's day2 folder, not its root"
        );
    }

    fn lib_job(lib: &crate::testkit::Lib) -> i64 {
        lib.job
    }
}

/// Real `subst` drives, which only Windows has. Each test makes its own drive
/// letter (a letter that is free, taken for good by `subst` itself, so tests
/// running side by side never get the same one) and gives it back, whatever
/// happens to the test.
#[cfg(all(test, windows))]
mod subst {
    use super::*;
    use crate::testkit::Lib;
    use serde_json::{json, Value};
    use std::process::Command;

    struct Drive(char);

    impl Drive {
        /// One at a time: two `subst` at once can both take the same letter,
        /// and then the later folder answers for both. The folder goes by its
        /// long name (the temporary folder may be given by its short one).
        fn of(folder: &Path) -> Drive {
            static TAKING: std::sync::Mutex<()> = std::sync::Mutex::new(());
            let _one = crate::lock(&TAKING);
            let folder = dunce::canonicalize(folder).unwrap();
            for letter in ('D'..='Z').rev() {
                let name = format!("{letter}:");
                if Path::new(&format!(r"{name}\")).exists() {
                    continue;
                }
                let made = Command::new("subst")
                    .arg(&name)
                    .arg(&folder)
                    .status()
                    .is_ok_and(|status| status.success());
                if made {
                    return Drive(letter);
                }
            }
            panic!("there is no drive letter free for subst");
        }

        fn root(&self) -> String {
            format!(r"{}:\", self.0)
        }
    }

    impl Drop for Drive {
        fn drop(&mut self) {
            let _ = Command::new("subst")
                .arg(format!("{}:", self.0))
                .arg("/d")
                .status();
        }
    }

    fn shoot(lib: &Lib) -> PathBuf {
        let shoot = lib.root.join("shoot");
        std::fs::create_dir_all(shoot.join("day")).unwrap();
        for name in ["a.CR3", r"day\b.CR3"] {
            std::fs::write(shoot.join(name), b"").unwrap();
        }
        shoot
    }

    fn scan(lib: &Lib, root: &str, only: &[&str]) -> Value {
        lib.run(
            "scan",
            json!({ "root": root, "stage": "index", "onlyPhotos": only }),
        )
        .unwrap()
    }

    fn paths(lib: &Lib, job: i64) -> Vec<String> {
        let db = lib.db();
        let mut found = db
            .prepare("SELECT path FROM images WHERE job_id=? ORDER BY path")
            .unwrap();
        found
            .query_map([job], |row| row.get::<_, String>(0))
            .unwrap()
            .map(|path| path.unwrap())
            .collect()
    }

    fn albums(lib: &Lib) -> i64 {
        lib.one("SELECT count(*) FROM jobs WHERE id<>?", [lib.job])
    }

    #[test]
    fn a_folder_on_a_subst_drive_keeps_its_letter() {
        let lib = Lib::new("subst-letter");
        let drive = Drive::of(&shoot(&lib));
        let root = drive.root();
        let reply = scan(&lib, &root, &[]);
        let job = reply["jobId"].as_i64().unwrap();
        assert_eq!(reply["added"], 2, "{reply}");
        let stored: String = lib.one("SELECT root FROM jobs WHERE id=?", [job]);
        assert_eq!(stored, root);
        assert_eq!(
            paths(&lib, job),
            [format!(r"{root}a.CR3"), format!(r"{root}day\b.CR3")]
        );
        // the same folder asked for in another way is the same album
        let again = scan(&lib, &root.to_lowercase(), &[]);
        assert_eq!(
            (&again["jobId"], &again["added"]),
            (&json!(job), &json!(0)),
            "{:?}",
            paths(&lib, job)
        );
        assert_eq!(albums(&lib), 1);
    }

    #[test]
    fn photos_named_by_a_collection_and_then_the_folder_are_not_added_twice() {
        let lib = Lib::new("subst-twice");
        let drive = Drive::of(&shoot(&lib));
        let root = drive.root();
        let first = scan(&lib, &root, &[&format!(r"{root}a.CR3")]);
        assert_eq!(first["added"], 1, "{first}");
        let job = first["jobId"].as_i64().unwrap();
        let second = scan(&lib, &root, &[]);
        assert_eq!(second["jobId"], job);
        assert_eq!(
            (&second["added"], &second["duplicates"]),
            (&json!(1), &json!(1))
        );
        assert_eq!(
            paths(&lib, job),
            [format!(r"{root}a.CR3"), format!(r"{root}day\b.CR3")]
        );
        assert_eq!(albums(&lib), 1);
    }

    #[test]
    fn an_album_made_under_the_canonical_root_is_used_again() {
        let lib = Lib::new("subst-canonical");
        let shoot = shoot(&lib);
        let old = scan(&lib, &shoot.to_string_lossy(), &[]);
        let job = old["jobId"].as_i64().unwrap();
        let canonical = paths(&lib, job);
        assert_eq!(canonical.len(), 2);
        let drive = Drive::of(&shoot);
        let root = drive.root();

        let again = scan(&lib, &root, &[]);
        assert_eq!(again["jobId"], job, "the old album is the one: {again}");
        assert_eq!(again["added"], 0);
        let named = scan(
            &lib,
            &root,
            &[&format!(r"{root}a.CR3"), &format!(r"{root}day\b.CR3")],
        );
        assert_eq!((&named["jobId"], &named["added"]), (&json!(job), &json!(0)));
        // a photo that arrived since joins it, spelled as the album is
        std::fs::write(shoot.join("c.CR3"), b"").unwrap();
        let more = scan(&lib, &root, &[]);
        assert_eq!((&more["jobId"], &more["added"]), (&json!(job), &json!(1)));
        let after = paths(&lib, job);
        assert_eq!(after.len(), 3);
        assert!(
            after.iter().all(|path| !path.starts_with(&root)),
            "{after:?}"
        );
        assert_eq!(albums(&lib), 1, "no second album");
        assert_eq!(
            lib.one::<String>("SELECT root FROM jobs WHERE id=?", [job]),
            dunce::canonicalize(&shoot).unwrap().to_string_lossy()
        );
    }

    #[test]
    fn what_goes_to_the_plug_in_has_the_letter() {
        let lib = Lib::new("subst-results");
        let drive = Drive::of(&shoot(&lib));
        let root = drive.root();
        let job = scan(&lib, &root, &[])["jobId"].as_i64().unwrap();
        lib.sql("UPDATE jobs SET status='done' WHERE id=?", [job]);
        lib.sql("UPDATE images SET status='done' WHERE job_id=?", [job]);
        let status = crate::lightroom_requests::albums_payload(lib.d()).unwrap();
        let album = status["albums"]
            .as_array()
            .unwrap()
            .iter()
            .find(|album| album["id"] == job)
            .unwrap();
        assert_eq!(album["root"], root.as_str());
        let written = lib
            .run("lightroom_export", json!({ "jobId": job }))
            .unwrap();
        let text = std::fs::read_to_string(written["path"].as_str().unwrap()).unwrap();
        let package: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(package["album"]["root"], root.as_str());
        let photos = package["photos"].as_array().unwrap();
        assert_eq!(photos.len(), 2);
        assert!(photos
            .iter()
            .all(|photo| photo["path"].as_str().unwrap().starts_with(&root)));
        assert!(!text.contains(r"\\\\?\\"));
    }

    #[test]
    fn windows_says_which_folder_a_subst_drive_stands_for() {
        let lib = Lib::new("subst-shares");
        let shoot = shoot(&lib);
        let drive = Drive::of(&shoot);
        let found = windows::connections();
        let place = found
            .iter()
            .find(|(letter, _)| *letter == drive.0)
            .map(|(_, place)| place.clone())
            .expect("the drive is in the list");
        assert_eq!(
            windows_key(&place),
            windows_key(&dunce::canonicalize(&shoot).unwrap().to_string_lossy())
        );
        let canonical = dunce::canonicalize(&shoot).unwrap();
        let other = aliases_of(&canonical.to_string_lossy(), &found, &[]);
        assert!(other.contains(&format!(r"{}:\", drive.0)), "{other:?}");
    }

    #[test]
    fn an_old_album_is_found_by_the_letter_of_a_subst_drive() {
        let lib = Lib::new("subst-lightroom");
        let shoot = shoot(&lib);
        let job = scan(&lib, &shoot.to_string_lossy(), &[])["jobId"]
            .as_i64()
            .unwrap();
        lib.sql("UPDATE jobs SET status='done' WHERE id=?", [job]);
        lib.sql("UPDATE images SET status='done' WHERE job_id=?", [job]);
        let drive = Drive::of(&shoot);
        let root = drive.root();
        let list = windows::connections();
        let letters: Vec<(char, &str)> = list
            .iter()
            .map(|(letter, place)| (*letter, place.as_str()))
            .collect();
        let _fixed = fixed_shares(&letters);

        let status = crate::lightroom_requests::albums_payload(lib.d()).unwrap();
        let album = status["albums"]
            .as_array()
            .unwrap()
            .iter()
            .find(|album| album["id"] == job)
            .unwrap();
        assert!(
            album["aliases"].as_array().unwrap().contains(&json!(root)),
            "{album}"
        );

        let inbox = lib.root.join(r"bridge\in");
        std::fs::create_dir_all(&inbox).unwrap();
        let ask = |name: &str, kind: &str, path: &str| {
            let request = json!({
                "format": "conrod.lightroom.bridge", "version": 2,
                "direction": "to-conrod", "kind": kind,
                "created_at": crate::lightroom::iso_from_epoch(crate::now()),
                "path": path,
            });
            std::fs::write(inbox.join(format!("{name}.json")), request.to_string()).unwrap();
            let out = lib.run("lightroom_requests", json!({})).unwrap();
            let file = format!("{name}.json");
            out["requests"]
                .as_array()
                .unwrap()
                .iter()
                .find(|request| request["file"] == file.as_str())
                .unwrap()
                .clone()
        };
        let shown = ask("open-photo", "open", &format!(r"{root}a.CR3"));
        assert_eq!(shown["known"], true, "{shown}");
        assert_eq!(shown["jobId"], job);
        let results = ask("results", "results", &root);
        assert_eq!(
            (&results["ok"], &results["jobId"]),
            (&json!(true), &json!(job)),
            "{results}"
        );
    }

    /// A junction to a folder on the same drive, removed again when it goes
    /// out of scope: the junction itself, never what it points to.
    struct Junction(PathBuf);

    impl Junction {
        fn to(link: PathBuf, target: &Path) -> Junction {
            let made = Command::new("cmd")
                .args(["/c", "mklink", "/J"])
                .arg(&link)
                .arg(target)
                .output()
                .is_ok_and(|out| out.status.success());
            assert!(made, "mklink /J {} failed", link.display());
            Junction(link)
        }
    }

    impl Drop for Junction {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir(&self.0);
        }
    }

    #[test]
    fn a_folder_reached_through_a_junction_is_stored_as_today_and_known_by_both_names() {
        let lib = Lib::new("junction");
        let real = shoot(&lib);
        let link = Junction::to(lib.root.join("link"), &real);
        let canonical = dunce::canonicalize(&real).unwrap();
        let through = link.0.to_string_lossy().into_owned();
        let named = |name: &str| format!(r"{through}\{name}");

        // a Lightroom collection, then the whole folder
        let first = lib
            .run(
                "scan",
                json!({
                    "root": through, "stage": "index", "lightroomOrigin": "Pictures",
                    "onlyPhotos": [named("a.CR3")],
                }),
            )
            .unwrap();
        assert_eq!(first["added"], 1, "{first}");
        let job = first["jobId"].as_i64().unwrap();
        let root = canonical.to_string_lossy().into_owned();
        assert_eq!(
            lib.one::<String>("SELECT root FROM jobs WHERE id=?", [job]),
            root
        );
        let second = scan(&lib, &through, &[]);
        assert_eq!(second["jobId"], job);
        assert_eq!(
            (&second["added"], &second["duplicates"]),
            (&json!(1), &json!(1))
        );
        let stored = paths(&lib, job);
        assert_eq!(stored.len(), 2, "{stored:?}");
        assert!(
            stored.iter().all(|path| path.starts_with(&root)),
            "{stored:?}"
        );
        assert_eq!(albums(&lib), 1);

        // Lightroom's spelling is told to the plug-in
        let status = crate::lightroom_requests::albums_payload(lib.d()).unwrap();
        let album = status["albums"]
            .as_array()
            .unwrap()
            .iter()
            .find(|album| album["id"] == job)
            .unwrap();
        assert_eq!(album["root"], root.as_str());
        let told: Vec<String> = album["aliases"]
            .as_array()
            .unwrap()
            .iter()
            .map(|alias| alias.as_str().unwrap().to_string())
            .collect();
        assert!(
            told.iter()
                .any(|alias| same_key(alias) == same_key(&through)),
            "{told:?}"
        );
    }
}
