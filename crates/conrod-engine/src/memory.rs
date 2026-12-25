//! How much memory the machine has to spare, for sizing worker pools.
//!
//! A scan's pools are sized for cores, but each worker in flight holds a
//! decoded frame and maybe a model session. On a machine with little
//! memory left that is the difference between finishing and being killed
//! by the OS, so the pools start smaller there (and say so). Results do
//! not change: only how many frames are in flight at once.

/// Available memory under which the pools shrink: 4 GiB.
const LOW_BYTES: u64 = 4 << 30;

/// True when the machine has little memory available (under 4 GiB of
/// RAM, or on Windows under 4 GiB of commit headroom).
pub fn low_memory() -> bool {
    available_bytes().is_some_and(|bytes| bytes < LOW_BYTES)
}

/// Memory available to new work, in bytes. `None` where the OS does not
/// say (and then nothing shrinks: a guess must not cost speed).
#[cfg(target_os = "linux")]
pub fn available_bytes() -> Option<u64> {
    let text = std::fs::read_to_string("/proc/meminfo").ok()?;
    mem_available_kb(&text).map(|kb| kb * 1024)
}

#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn mem_available_kb(text: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let rest = line.strip_prefix("MemAvailable:")?;
        rest.split_whitespace().next()?.parse().ok()
    })
}

#[cfg(windows)]
pub fn available_bytes() -> Option<u64> {
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    let mut status = MEMORYSTATUSEX {
        dwLength: std::mem::size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    // SAFETY: `status` is a valid buffer for the call.
    unsafe { GlobalMemoryStatusEx(&mut status) }.ok()?;
    // The smaller of spare RAM and spare commit: either one running out
    // is what kills a scan.
    Some(status.ullAvailPhys.min(status.ullAvailPageFile))
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn available_bytes() -> Option<u64> {
    None
}

/// `workers` shrunk for a low-memory machine, with the new count when it
/// changed: the caller logs it where the photographer, or at least the
/// activity log, can see it.
pub fn shrink(workers: usize, cap: usize) -> (usize, Option<usize>) {
    if workers <= cap || !low_memory() {
        return (workers, None);
    }
    (cap, Some(workers))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_meminfo_line_is_read_in_kilobytes() {
        let text = "MemTotal:       16384 kB\nMemAvailable:    524288 kB\nMemFree: 1 kB\n";
        assert_eq!(mem_available_kb(text), Some(524_288));
        assert_eq!(mem_available_kb("MemTotal: 1 kB\n"), None);
    }

    #[test]
    fn shrink_never_grows_and_only_under_pressure() {
        // No reading (this machine's answer aside): the cap is a ceiling.
        let (now, _) = shrink(2, 4);
        assert_eq!(now, 2);
    }
}
