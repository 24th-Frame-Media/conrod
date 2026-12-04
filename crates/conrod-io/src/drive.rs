//! What kind of drive the photos are on, and a gentle way to read from a slow
//! one.
//!
//! A spinning hard drive (a 5400 rpm laptop disk in a USB case, say) reads one
//! file fast and sixteen files at once very slowly: every switch between files
//! is a seek. A network share is the same story with a round trip instead of a
//! seek. So a scan asks [`classify`] once, and when the answer is
//! [`DriveClass::Slow`] or [`DriveClass::Network`] it opens a [`gentle`] scope:
//! inside it, [`turn`] hands the file reads out one at a time, in the order the
//! workers asked, while decoding still runs on every core.
//!
//! On Linux the answer comes from `/proc/self/mountinfo` and the block
//! device's `queue/rotational` flag. On Windows a local drive letter is asked,
//! through the storage API, whether its disk reports a seek penalty (the test
//! the system's own defragmenter uses), and a UNC path or a mapped network
//! drive is a share. Everything else, and anything that cannot be told, is
//! `Fast`, which is how every drive was treated before.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, OnceLock, PoisonError};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriveClass {
    /// An SSD, a memory card, or a drive whose kind could not be told.
    Fast,
    /// A spinning hard drive.
    Slow,
    /// A network share.
    Network,
}

impl DriveClass {
    /// The wire name: `fast`, `slow` or `network`.
    pub fn as_str(self) -> &'static str {
        match self {
            DriveClass::Fast => "fast",
            DriveClass::Slow => "slow",
            DriveClass::Network => "network",
        }
    }

    /// Whether reads from this drive go one at a time.
    pub fn gentle(self) -> bool {
        self != DriveClass::Fast
    }
}

/// Classes already worked out, per volume (a mount point, a drive letter or a
/// share), for the life of the process.
fn known() -> &'static Mutex<HashMap<PathBuf, DriveClass>> {
    static KNOWN: OnceLock<Mutex<HashMap<PathBuf, DriveClass>>> = OnceLock::new();
    KNOWN.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The kind of drive `path` is on. Anything that cannot be told is `Fast`.
pub fn classify(path: &Path) -> DriveClass {
    let path = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    let (volume, work) = volume_of(&path);
    if let Some(class) = known()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&volume)
    {
        return *class;
    }
    let class = work();
    known()
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(volume, class);
    class
}

/// The volume `path` is on, and how to classify it.
#[cfg(target_os = "linux")]
fn volume_of(path: &Path) -> (PathBuf, Box<dyn FnOnce() -> DriveClass>) {
    let mounts = std::fs::read_to_string("/proc/self/mountinfo")
        .map(|text| linux::parse_mountinfo(&text))
        .unwrap_or_default();
    match linux::mount_for(&mounts, path).cloned() {
        Some(mount) => (
            mount.point.clone(),
            Box::new(move || linux::class_of(Path::new("/sys"), &mount)),
        ),
        None => (PathBuf::new(), Box::new(|| DriveClass::Fast)),
    }
}

#[cfg(all(not(target_os = "linux"), not(windows)))]
fn volume_of(path: &Path) -> (PathBuf, Box<dyn FnOnce() -> DriveClass>) {
    use std::path::{Component, Prefix};
    match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            let network = matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..));
            (
                PathBuf::from(prefix.as_os_str()),
                Box::new(move || {
                    if network {
                        DriveClass::Network
                    } else {
                        DriveClass::Fast
                    }
                }),
            )
        }
        _ => (PathBuf::new(), Box::new(|| DriveClass::Fast)),
    }
}

#[cfg(windows)]
fn volume_of(path: &Path) -> (PathBuf, Box<dyn FnOnce() -> DriveClass>) {
    if let Some(volume) = unc_volume(path) {
        return (volume, Box::new(|| DriveClass::Network));
    }
    match windows_drive_letter(path) {
        Some(letter) => (
            PathBuf::from(volume_root_path(letter)),
            Box::new(move || windows::class_of(letter)),
        ),
        // A device name or any path with no drive letter.
        None => (PathBuf::new(), Box::new(|| DriveClass::Fast)),
    }
}

/// The share a UNC path names (`\\server\share`), or `None` for any other path.
#[cfg(windows)]
fn unc_volume(path: &Path) -> Option<PathBuf> {
    use std::path::{Component, Prefix};
    match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            let network = matches!(prefix.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..));
            network.then(|| PathBuf::from(prefix.as_os_str()))
        }
        _ => None,
    }
}

// --- Windows: drive letters and the seek penalty test --------------------------

/// The drive letter at the start of a Windows path, uppercase.
///
/// `C:\Users\a`, `c:/photos` and the verbatim form `\\?\C:\x` give `Some('C')`.
/// A UNC share (`\\server\share\x`, `\\?\UNC\server\share\x`) has no drive
/// letter and gives `None`, as does any other path. It reads the path as text,
/// so it can be tested on Linux.
#[cfg_attr(not(windows), allow(dead_code))]
fn windows_drive_letter(path: &Path) -> Option<char> {
    let text = path.to_str()?;
    let rest = text
        .strip_prefix("\\\\?\\")
        .or_else(|| text.strip_prefix("\\\\.\\"))
        .unwrap_or(text);
    if rest.starts_with("\\\\") {
        return None;
    }
    let bytes = rest.as_bytes();
    let letter = *bytes.first()?;
    if !letter.is_ascii_alphabetic() || bytes.get(1) != Some(&b':') {
        return None;
    }
    Some(letter.to_ascii_uppercase() as char)
}

/// `\\.\C:`: the volume a drive letter names, opened for queries only.
#[cfg_attr(not(windows), allow(dead_code))]
fn volume_device_path(letter: char) -> String {
    format!("\\\\.\\{}:", letter.to_ascii_uppercase())
}

/// `C:\`: the root directory of the volume a drive letter names.
#[cfg_attr(not(windows), allow(dead_code))]
fn volume_root_path(letter: char) -> String {
    format!("{}:\\", letter.to_ascii_uppercase())
}

/// The class a seek penalty reading gives: a disk that pays a seek penalty
/// spins, anything else (an SSD, a card, a missing reading, a failure) is fast.
#[cfg_attr(not(windows), allow(dead_code))]
fn seek_penalty_class(incurs: Option<bool>) -> DriveClass {
    if incurs == Some(true) {
        DriveClass::Slow
    } else {
        DriveClass::Fast
    }
}

/// The Windows storage API, declared by hand so the crate needs no binding
/// crate: four functions from kernel32, and the two structs they exchange.
#[cfg(windows)]
mod windows {
    use super::{seek_penalty_class, volume_device_path, volume_root_path, DriveClass};
    use core::ffi::c_void;
    use std::ptr;

    const FILE_SHARE_READ: u32 = 1;
    const FILE_SHARE_WRITE: u32 = 2;
    const OPEN_EXISTING: u32 = 3;
    const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 0x002D_1400;
    const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: u32 = 7;
    const PROPERTY_STANDARD_QUERY: u32 = 0;
    const DRIVE_REMOVABLE: u32 = 2;
    const DRIVE_REMOTE: u32 = 4;

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateFileW(
            file_name: *const u16,
            desired_access: u32,
            share_mode: u32,
            security_attributes: *mut c_void,
            creation_disposition: u32,
            flags_and_attributes: u32,
            template_file: *mut c_void,
        ) -> *mut c_void;
        fn DeviceIoControl(
            device: *mut c_void,
            control_code: u32,
            in_buffer: *const c_void,
            in_size: u32,
            out_buffer: *mut c_void,
            out_size: u32,
            returned: *mut u32,
            overlapped: *mut c_void,
        ) -> i32;
        fn CloseHandle(object: *mut c_void) -> i32;
        fn GetDriveTypeW(root: *const u16) -> u32;
    }

    /// `STORAGE_PROPERTY_QUERY`, whose last field is a one byte array; the
    /// structure is padded to a multiple of four. Only the memory layout is
    /// used, so the fields are never read.
    #[repr(C)]
    #[allow(dead_code)]
    struct StoragePropertyQuery {
        property_id: u32,
        query_type: u32,
        additional_parameters: [u8; 1],
    }

    /// `DEVICE_SEEK_PENALTY_DESCRIPTOR`; a Windows BOOLEAN is one byte. The
    /// header fields are part of the layout only.
    #[repr(C)]
    #[allow(dead_code)]
    struct DeviceSeekPenaltyDescriptor {
        version: u32,
        size: u32,
        incurs_seek_penalty: u8,
    }

    /// A volume handle that closes when it goes out of scope.
    struct Volume(*mut c_void);

    impl Volume {
        /// Open `letter`'s volume to ask about it: no access to its files, so
        /// it works for a mounted or in-use disk too.
        fn open(letter: char) -> Option<Volume> {
            let name = wide(&volume_device_path(letter));
            let handle = unsafe {
                CreateFileW(
                    name.as_ptr(),
                    0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    ptr::null_mut(),
                    OPEN_EXISTING,
                    0,
                    ptr::null_mut(),
                )
            };
            if handle.is_null() || handle as isize == -1 {
                None
            } else {
                Some(Volume(handle))
            }
        }
    }

    impl Drop for Volume {
        fn drop(&mut self) {
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    /// A UTF-16, null terminated copy of `text`, for the wide API calls.
    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// What Windows calls the drive: fixed, removable, remote and so on.
    fn drive_type(letter: char) -> u32 {
        let root = wide(&volume_root_path(letter));
        unsafe { GetDriveTypeW(root.as_ptr()) }
    }

    /// The class of a local drive letter: a mapped network drive is a share,
    /// removable media is fast, and otherwise the disk is asked whether it
    /// pays a seek penalty.
    pub(super) fn class_of(letter: char) -> DriveClass {
        match drive_type(letter) {
            DRIVE_REMOTE => DriveClass::Network,
            DRIVE_REMOVABLE => DriveClass::Fast,
            _ => seek_penalty_class(seek_penalty(letter)),
        }
    }

    /// Whether the disk under `letter` reports a seek penalty. `None` when the
    /// volume cannot be opened or does not report the property.
    fn seek_penalty(letter: char) -> Option<bool> {
        let volume = Volume::open(letter)?;
        let query = StoragePropertyQuery {
            property_id: STORAGE_DEVICE_SEEK_PENALTY_PROPERTY,
            query_type: PROPERTY_STANDARD_QUERY,
            additional_parameters: [0],
        };
        let mut out = DeviceSeekPenaltyDescriptor {
            version: 0,
            size: 0,
            incurs_seek_penalty: 0,
        };
        let mut returned = 0u32;
        let ok = unsafe {
            DeviceIoControl(
                volume.0,
                IOCTL_STORAGE_QUERY_PROPERTY,
                ptr::addr_of!(query).cast(),
                std::mem::size_of::<StoragePropertyQuery>() as u32,
                ptr::addr_of_mut!(out).cast(),
                std::mem::size_of::<DeviceSeekPenaltyDescriptor>() as u32,
                &mut returned,
                ptr::null_mut(),
            )
        };
        if ok == 0 {
            return None;
        }
        Some(out.incurs_seek_penalty != 0)
    }
}

/// The deepest folder every one of `paths` sits in: the folder a scan reads.
pub fn common_folder(paths: &[PathBuf]) -> Option<PathBuf> {
    let mut common: Option<PathBuf> = None;
    for path in paths {
        let folder = path.parent()?;
        common = Some(match common {
            None => folder.to_path_buf(),
            Some(so_far) => so_far
                .components()
                .zip(folder.components())
                .take_while(|(a, b)| a == b)
                .map(|(a, _)| a)
                .collect(),
        });
    }
    common.filter(|folder| folder.components().next().is_some())
}

// --- One reader at a time ------------------------------------------------------

/// The read queue of one slow volume: tickets handed out in arrival order and
/// served in that order, so the disk reads the files in the order the workers
/// took them (path order) instead of hopping between them.
struct Lane {
    tickets: Mutex<(u64, u64)>,
    served: Condvar,
}

impl Lane {
    fn new() -> Lane {
        Lane {
            tickets: Mutex::new((0, 0)),
            served: Condvar::new(),
        }
    }
}

/// A folder a scan reads gently, and the queue of the volume it is on.
struct Registration {
    id: u64,
    folder: PathBuf,
    volume: PathBuf,
    lane: Arc<Lane>,
}

static GENTLE: Mutex<Vec<Registration>> = Mutex::new(Vec::new());
static NEXT_ID: Mutex<u64> = Mutex::new(0);

thread_local! {
    /// Set while this thread holds a turn, so a nested read never waits on itself.
    static HOLDING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Reads under `folder` go one at a time until this is dropped. Two scopes on
/// the same volume share one queue.
pub struct Gentle {
    id: u64,
    folder: PathBuf,
}

/// Open a gentle scope for `folder`: the folder of a scan on a slow drive.
pub fn gentle(folder: &Path) -> Gentle {
    // Matched against the scan's own paths as they are written, so it is not
    // canonicalised; the volume is worked out from the real location.
    let real = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let volume = volume_key(&real);
    let folder = folder.to_path_buf();
    let id = {
        let mut next = NEXT_ID.lock().unwrap_or_else(PoisonError::into_inner);
        *next += 1;
        *next
    };
    let mut gentle = GENTLE.lock().unwrap_or_else(PoisonError::into_inner);
    let lane = gentle
        .iter()
        .find(|r| r.volume == volume)
        .map_or_else(|| Arc::new(Lane::new()), |r| r.lane.clone());
    gentle.push(Registration {
        id,
        folder: folder.clone(),
        volume,
        lane,
    });
    Gentle { id, folder }
}

#[cfg(target_os = "linux")]
fn volume_key(folder: &Path) -> PathBuf {
    std::fs::read_to_string("/proc/self/mountinfo")
        .ok()
        .and_then(|text| {
            linux::mount_for(&linux::parse_mountinfo(&text), folder).map(|m| m.point.clone())
        })
        .unwrap_or_default()
}

#[cfg(not(target_os = "linux"))]
fn volume_key(folder: &Path) -> PathBuf {
    match folder.components().next() {
        Some(std::path::Component::Prefix(prefix)) => PathBuf::from(prefix.as_os_str()),
        _ => PathBuf::new(),
    }
}

impl Drop for Gentle {
    fn drop(&mut self) {
        GENTLE
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .retain(|r| r.id != self.id);
        crate::raw::forget_kept(&self.folder);
    }
}

/// The right to read from a slow volume; the next reader goes when it drops.
pub struct Turn(Arc<Lane>);

impl Drop for Turn {
    fn drop(&mut self) {
        HOLDING.with(|holding| holding.set(false));
        self.0
            .tickets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .1 += 1;
        self.0.served.notify_all();
    }
}

/// Wait for this file's turn when it is inside a gentle scope; `None` (at once)
/// for every other file, and for a thread that already holds a turn.
pub fn turn(path: &Path) -> Option<Turn> {
    let lane = {
        let gentle = GENTLE.lock().unwrap_or_else(PoisonError::into_inner);
        if gentle.is_empty() {
            return None;
        }
        gentle
            .iter()
            .find(|r| path.starts_with(&r.folder))
            .map(|r| r.lane.clone())?
    };
    if HOLDING.with(std::cell::Cell::get) {
        return None;
    }
    Some(wait_for(lane))
}

/// Whether `path` is read gently: inside a gentle scope.
pub fn is_gentle(path: &Path) -> bool {
    GENTLE
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .any(|r| path.starts_with(&r.folder))
}

fn wait_for(lane: Arc<Lane>) -> Turn {
    let mut tickets = lane.tickets.lock().unwrap_or_else(PoisonError::into_inner);
    let mine = tickets.0;
    tickets.0 += 1;
    while tickets.1 != mine {
        tickets = lane
            .served
            .wait(tickets)
            .unwrap_or_else(PoisonError::into_inner);
    }
    drop(tickets);
    HOLDING.with(|holding| holding.set(true));
    Turn(lane)
}

// --- Linux: mountinfo and sysfs ------------------------------------------------

#[cfg(any(target_os = "linux", test))]
mod linux {
    use super::DriveClass;
    use std::path::{Path, PathBuf};

    /// One line of `/proc/self/mountinfo`, the parts the class needs.
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct Mount {
        /// The device's major and minor number.
        pub dev: (u32, u32),
        pub point: PathBuf,
        pub fstype: String,
        /// What was mounted: `/dev/sdb1`, `server:/share`, `//nas/photos`.
        pub source: String,
    }

    /// File systems that live on another computer.
    const NETWORK: &[&str] = &[
        "nfs",
        "nfs4",
        "cifs",
        "smb3",
        "smbfs",
        "ncpfs",
        "afs",
        "ceph",
        "davfs",
        "fuse.sshfs",
        "fuse.rclone",
        "fuse.s3fs",
        "fuse.glusterfs",
        "fuse.gvfsd-fuse",
    ];

    /// Mountinfo writes a space, tab, newline or backslash in a path as `\040`
    /// and friends: three octal digits after a backslash.
    fn unescape(field: &str) -> String {
        let bytes = field.as_bytes();
        let mut out = Vec::with_capacity(bytes.len());
        let mut at = 0;
        while at < bytes.len() {
            let octal = bytes.get(at + 1..at + 4).filter(|digits| {
                bytes[at] == b'\\' && digits.iter().all(|d| (b'0'..=b'7').contains(d))
            });
            match octal {
                Some(digits) => {
                    let value = digits.iter().fold(0u32, |n, d| n * 8 + u32::from(d - b'0'));
                    out.push(value as u8);
                    at += 4;
                }
                None => {
                    out.push(bytes[at]);
                    at += 1;
                }
            }
        }
        String::from_utf8_lossy(&out).into_owned()
    }

    pub(super) fn parse_mountinfo(text: &str) -> Vec<Mount> {
        text.lines()
            .filter_map(|line| {
                let fields: Vec<&str> = line.split(' ').collect();
                let (major, minor) = fields.get(2)?.split_once(':')?;
                let point = unescape(fields.get(4)?);
                // Optional fields run up to a lone "-"; the file system type
                // and the source follow it.
                let dash = fields.iter().skip(6).position(|f| *f == "-")? + 6;
                Some(Mount {
                    dev: (major.parse().ok()?, minor.parse().ok()?),
                    point: PathBuf::from(point),
                    fstype: unescape(fields.get(dash + 1)?),
                    source: fields
                        .get(dash + 2)
                        .map(|s| unescape(s))
                        .unwrap_or_default(),
                })
            })
            .collect()
    }

    /// The mount `path` is under: the deepest mount point holding it, and of
    /// two at the same place the later one, which hides the first.
    pub(super) fn mount_for<'a>(mounts: &'a [Mount], path: &Path) -> Option<&'a Mount> {
        mounts
            .iter()
            .filter(|m| path.starts_with(&m.point))
            .max_by_key(|m| m.point.components().count())
    }

    pub(super) fn class_of(sys: &Path, mount: &Mount) -> DriveClass {
        if NETWORK.contains(&mount.fstype.as_str()) || mount.fstype.starts_with("nfs") {
            return DriveClass::Network;
        }
        if spinning(sys, mount) == Some(true) {
            DriveClass::Slow
        } else {
            DriveClass::Fast
        }
    }

    /// Whether the mount's block device is a spinning disk, from sysfs under
    /// `sys` (normally `/sys`). `None` when sysfs does not say.
    pub(super) fn spinning(sys: &Path, mount: &Mount) -> Option<bool> {
        let device = if mount.dev.0 != 0 {
            sys.join(format!("dev/block/{}:{}", mount.dev.0, mount.dev.1))
        } else {
            // Btrfs and FUSE file systems such as ntfs-3g report an anonymous
            // device number; their source names the real one.
            let source = Path::new(&mount.source);
            if !source.starts_with("/dev") {
                return None;
            }
            let name = std::fs::canonicalize(source).ok()?.file_name()?.to_owned();
            sys.join("class/block").join(name)
        };
        disk_spins(&std::fs::canonicalize(device).ok()?, 0)
    }

    /// A block device's sysfs folder: a partition defers to its disk, a
    /// device-mapper or RAID device (LVM, LUKS) to the disks under it.
    fn disk_spins(device: &Path, depth: usize) -> Option<bool> {
        if depth > 4 {
            return None;
        }
        let under: Vec<PathBuf> = std::fs::read_dir(device.join("slaves"))
            .map(|entries| {
                entries
                    .filter_map(|e| std::fs::canonicalize(e.ok()?.path()).ok())
                    .collect()
            })
            .unwrap_or_default();
        if !under.is_empty() {
            let spins: Vec<Option<bool>> = under.iter().map(|d| disk_spins(d, depth + 1)).collect();
            return if spins.contains(&Some(true)) {
                Some(true)
            } else {
                spins.into_iter().flatten().next()
            };
        }
        let disk = if device.join("partition").exists() {
            device.parent()?
        } else {
            device
        };
        let flag = |name: &str| {
            std::fs::read_to_string(disk.join(name))
                .ok()
                .map(|text| text.trim() == "1")
        };
        let rotational = flag("queue/rotational")?;
        // A card reader says "rotational" for want of knowing better; its
        // media are removable, which a hard drive's are not.
        Some(rotational && flag("removable") != Some(true))
    }
}

#[cfg(test)]
mod tests {
    use super::linux::{class_of, mount_for, parse_mountinfo, Mount};
    use super::*;

    const MOUNTINFO: &str = "\
22 1 259:2 / / rw,relatime shared:1 - ext4 /dev/nvme0n1p2 rw
40 22 8:17 / /mnt/photo\\040drive rw,nosuid shared:30 - exfat /dev/sdb1 rw,fmask=0022
41 22 0:45 / /mnt/nas rw,relatime shared:31 - cifs //nas/photos rw,vers=3.0
42 22 0:46 / /home rw,relatime shared:32 master:2 - btrfs /dev/mapper/home rw
43 41 0:47 / /mnt/nas/sub rw - nfs4 nas:/sub rw
";

    #[test]
    fn mountinfo_lines_give_device_mount_point_type_and_source() {
        let mounts = parse_mountinfo(MOUNTINFO);
        assert_eq!(mounts.len(), 5);
        assert_eq!(
            mounts[1],
            Mount {
                dev: (8, 17),
                point: PathBuf::from("/mnt/photo drive"),
                fstype: "exfat".into(),
                source: "/dev/sdb1".into(),
            }
        );
        assert_eq!(mounts[3].fstype, "btrfs", "optional fields are skipped");
        assert!(parse_mountinfo("garbage\n\n1 2 3").is_empty());
    }

    #[test]
    fn the_deepest_mount_holding_a_path_is_its_volume() {
        let mounts = parse_mountinfo(MOUNTINFO);
        let point = |path: &str| {
            mount_for(&mounts, Path::new(path)).map(|m| m.point.to_string_lossy().into_owned())
        };
        assert_eq!(
            point("/mnt/photo drive/2026/IMG_1.CR3").as_deref(),
            Some("/mnt/photo drive")
        );
        assert_eq!(point("/mnt/photo drivex/IMG_1.CR3").as_deref(), Some("/"));
        assert_eq!(point("/mnt/nas/sub/a.cr3").as_deref(), Some("/mnt/nas/sub"));
        assert_eq!(point("/home/me/a.cr3").as_deref(), Some("/home"));
    }

    #[test]
    fn network_file_systems_are_network_whatever_sysfs_says() {
        let mounts = parse_mountinfo(MOUNTINFO);
        let nowhere = Path::new("/nonexistent-sysfs");
        assert_eq!(class_of(nowhere, &mounts[2]), DriveClass::Network);
        assert_eq!(class_of(nowhere, &mounts[4]), DriveClass::Network);
        assert_eq!(
            class_of(nowhere, &mounts[1]),
            DriveClass::Fast,
            "unknown is fast"
        );
    }

    /// A small sysfs: a spinning `sda` with a partition, a card reader `sdc`,
    /// an NVMe disk, and a device-mapper volume over `sda1`.
    #[cfg(unix)]
    fn fake_sysfs(root: &Path) {
        use std::fs::{create_dir_all, write};
        use std::os::unix::fs::symlink;
        let disk = |name: &str, rotational: &str, removable: &str| {
            let dir = root.join("devices/block").join(name);
            create_dir_all(dir.join("queue")).unwrap();
            write(dir.join("queue/rotational"), format!("{rotational}\n")).unwrap();
            write(dir.join("removable"), format!("{removable}\n")).unwrap();
            let part = dir.join(format!("{name}1"));
            create_dir_all(&part).unwrap();
            write(part.join("partition"), "1\n").unwrap();
            part
        };
        let sda1 = disk("sda", "1", "0");
        let sdc1 = disk("sdc", "1", "1");
        let nvme = disk("nvme0n1", "0", "0");
        let dm = root.join("devices/virtual/block/dm-0");
        create_dir_all(dm.join("slaves")).unwrap();
        create_dir_all(dm.join("queue")).unwrap();
        write(dm.join("queue/rotational"), "0\n").unwrap();
        symlink(&sda1, dm.join("slaves/sda1")).unwrap();
        create_dir_all(root.join("dev/block")).unwrap();
        create_dir_all(root.join("class/block")).unwrap();
        for (dev, target) in [
            ("8:1", &sda1),
            ("8:33", &sdc1),
            ("259:1", &nvme),
            ("253:0", &dm),
        ] {
            symlink(target, root.join("dev/block").join(dev)).unwrap();
        }
        symlink(&dm, root.join("class/block/dm-0")).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn sysfs_says_which_disks_spin_through_partitions_and_device_mapper() {
        use super::linux::spinning;
        let root = std::env::temp_dir().join(format!("conrod-sysfs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        fake_sysfs(&root);
        let mount = |major: u32, minor: u32| Mount {
            dev: (major, minor),
            point: PathBuf::from("/x"),
            fstype: "ext4".into(),
            source: String::new(),
        };
        assert_eq!(
            spinning(&root, &mount(8, 1)),
            Some(true),
            "a hard drive partition"
        );
        assert_eq!(spinning(&root, &mount(8, 33)), Some(false), "a card reader");
        assert_eq!(
            spinning(&root, &mount(259, 1)),
            Some(false),
            "an NVMe partition"
        );
        assert_eq!(
            spinning(&root, &mount(253, 0)),
            Some(true),
            "LVM over a hard drive"
        );
        assert_eq!(
            spinning(&root, &mount(9, 9)),
            None,
            "a device sysfs does not know"
        );
        assert_eq!(class_of(&root, &mount(8, 1)), DriveClass::Slow);
        assert_eq!(class_of(&root, &mount(259, 1)), DriveClass::Fast);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn the_common_folder_of_a_scan_is_the_deepest_shared_one() {
        let paths = [
            PathBuf::from("/photos/2026/day1/a.cr3"),
            PathBuf::from("/photos/2026/day2/b.cr3"),
            PathBuf::from("/photos/2026/day1/c.cr3"),
        ];
        assert_eq!(common_folder(&paths), Some(PathBuf::from("/photos/2026")));
        assert_eq!(
            common_folder(&paths[..1]),
            Some(PathBuf::from("/photos/2026/day1"))
        );
        assert_eq!(common_folder(&[]), None);
    }

    #[test]
    fn a_gentle_folder_reads_one_file_at_a_time_in_the_order_asked() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let folder = std::env::temp_dir().join(format!("conrod-gentle-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("a.cr3");
        assert!(
            turn(&file).is_none(),
            "outside a gentle scope nothing waits"
        );
        let scope = gentle(&folder);
        assert!(is_gentle(&file));
        let inside = AtomicUsize::new(0);
        let most = AtomicUsize::new(0);
        let order = Mutex::new(Vec::new());
        // Hold the first turn while every worker queues up behind it, one at
        // a time, so the order they asked in is known.
        let first = turn(&file).expect("a turn inside the scope");
        assert!(
            turn(&file).is_none(),
            "a thread holding a turn never waits on itself"
        );
        std::thread::scope(|s| {
            for n in 0..6 {
                let (path, inside, most, order) = (&file, &inside, &most, &order);
                s.spawn(move || {
                    let _turn = turn(path).expect("a turn");
                    let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now, Ordering::SeqCst);
                    order.lock().unwrap().push(n);
                    std::thread::sleep(std::time::Duration::from_millis(2));
                    inside.fetch_sub(1, Ordering::SeqCst);
                });
                // Let this worker take its ticket before the next one asks.
                while tickets_taken(&file) < n + 2 {
                    std::thread::yield_now();
                }
            }
            drop(first);
        });
        assert_eq!(most.load(Ordering::SeqCst), 1, "never two readers at once");
        assert_eq!(*order.lock().unwrap(), (0..6).collect::<Vec<_>>());
        drop(scope);
        assert!(!is_gentle(&file));
        assert!(turn(&file).is_none());
        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn windows_drive_letters_come_from_plain_verbatim_and_unc_paths() {
        let letter = |path: &str| windows_drive_letter(Path::new(path));
        assert_eq!(letter("C:\\Users\\a"), Some('C'));
        assert_eq!(letter("c:/photos"), Some('C'));
        assert_eq!(letter("\\\\?\\C:\\x"), Some('C'), "canonicalize form");
        assert_eq!(letter("\\\\?\\c:\\x"), Some('C'));
        assert_eq!(letter("\\\\server\\share\\x"), None, "a UNC share");
        assert_eq!(letter("\\\\?\\UNC\\server\\share\\x"), None);
        assert_eq!(letter("\\\\?\\Volume{1234}\\x"), None, "a volume GUID");
        assert_eq!(letter("/photos"), None);
    }

    #[test]
    fn a_windows_volume_is_named_by_its_drive_letter() {
        assert_eq!(volume_device_path('c'), "\\\\.\\C:");
        assert_eq!(volume_root_path('c'), "C:\\");
    }

    #[test]
    fn a_seek_penalty_reading_says_slow_only_for_a_spinning_disk() {
        assert_eq!(seek_penalty_class(Some(true)), DriveClass::Slow);
        assert_eq!(seek_penalty_class(Some(false)), DriveClass::Fast);
        assert_eq!(
            seek_penalty_class(None),
            DriveClass::Fast,
            "unknown is fast"
        );
    }

    /// Tickets handed out so far on the queue `path` reads from.
    fn tickets_taken(path: &Path) -> usize {
        let gentle = GENTLE.lock().unwrap();
        let lane = &gentle
            .iter()
            .find(|r| path.starts_with(&r.folder))
            .unwrap()
            .lane;
        let tickets = lane.tickets.lock().unwrap().0;
        tickets as usize
    }
}
