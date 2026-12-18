//! How much video memory the machine has, so it is known before the (optional,
//! multi-GB) model is downloaded. Windows asks DXGI (any GPU vendor); Linux reads
//! the amdgpu sysfs counters, falling back to `nvidia-smi`.

#[derive(Debug, Clone, PartialEq)]
pub struct GpuMemory {
    pub name: String,
    /// Dedicated video memory, bytes.
    pub total: u64,
    /// What the OS budget lets this process still allocate, bytes (total minus
    /// what every process on the adapter already uses).
    pub free: u64,
}

/// The discrete (most dedicated memory) hardware adapter, or `None` without one.
#[cfg(windows)]
pub fn query() -> Option<GpuMemory> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{
        CreateDXGIFactory1, IDXGIAdapter3, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE,
        DXGI_MEMORY_SEGMENT_GROUP_LOCAL, DXGI_QUERY_VIDEO_MEMORY_INFO,
    };
    unsafe {
        let factory: IDXGIFactory1 = CreateDXGIFactory1().ok()?;
        let mut best: Option<GpuMemory> = None;
        let mut i = 0;
        while let Ok(adapter) = factory.EnumAdapters1(i) {
            i += 1;
            let Ok(desc) = adapter.GetDesc1() else {
                continue;
            };
            if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
                continue;
            }
            let total = desc.DedicatedVideoMemory as u64;
            let mut info = DXGI_QUERY_VIDEO_MEMORY_INFO::default();
            let free = match adapter.cast::<IDXGIAdapter3>() {
                Ok(a3)
                    if a3
                        .QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &mut info)
                        .is_ok() =>
                {
                    info.Budget.saturating_sub(info.CurrentUsage).min(total)
                }
                _ => total,
            };
            let len = desc.Description.iter().position(|c| *c == 0).unwrap_or(128);
            let name = String::from_utf16_lossy(&desc.Description[..len]);
            if best.as_ref().is_none_or(|b| total > b.total) {
                best = Some(GpuMemory { name, total, free });
            }
        }
        best.filter(|b| b.total > 0)
    }
}

/// The discrete (most dedicated memory) GPU, or `None` without one: amdgpu's
/// `mem_info_vram_*` sysfs files first, then `nvidia-smi`.
#[cfg(target_os = "linux")]
pub fn query() -> Option<GpuMemory> {
    query_sysfs(std::path::Path::new("/sys/class/drm")).or_else(query_nvidia_smi)
}

#[cfg(not(any(windows, target_os = "linux")))]
pub fn query() -> Option<GpuMemory> {
    None
}

#[cfg(target_os = "linux")]
fn query_sysfs(drm: &std::path::Path) -> Option<GpuMemory> {
    let read_u64 = |p: std::path::PathBuf| -> Option<u64> {
        std::fs::read_to_string(p).ok()?.trim().parse().ok()
    };
    let mut best: Option<GpuMemory> = None;
    for entry in std::fs::read_dir(drm).ok()?.flatten() {
        let file = entry.file_name();
        let file = file.to_string_lossy();
        // `card0`, not `card0-DP-1` (a connector) or `renderD128`.
        let Some(index) = file.strip_prefix("card") else {
            continue;
        };
        if index.is_empty() || !index.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let dev = entry.path().join("device");
        let Some(total) = read_u64(dev.join("mem_info_vram_total")) else {
            continue;
        };
        let used = read_u64(dev.join("mem_info_vram_used")).unwrap_or(0);
        let name = std::fs::read_to_string(dev.join("product_name"))
            .ok()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| {
                let id = std::fs::read_to_string(dev.join("device"))
                    .map(|d| d.trim().to_string())
                    .unwrap_or_default();
                format!("AMD GPU {id}").trim().to_string()
            });
        let free = total.saturating_sub(used);
        if total > 0 && best.as_ref().is_none_or(|b| total > b.total) {
            best = Some(GpuMemory { name, total, free });
        }
    }
    best
}

#[cfg(target_os = "linux")]
fn query_nvidia_smi() -> Option<GpuMemory> {
    let out = std::process::Command::new("nvidia-smi")
        .args([
            "--query-gpu=name,memory.total,memory.used",
            "--format=csv,noheader,nounits",
        ])
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| parse_nvidia_smi(&String::from_utf8_lossy(&out.stdout)))
        .flatten()
}

/// The biggest card in `nvidia-smi --query-gpu=name,memory.total,memory.used
/// --format=csv,noheader,nounits` output (MiB figures).
#[cfg(target_os = "linux")]
fn parse_nvidia_smi(text: &str) -> Option<GpuMemory> {
    const MIB: u64 = 1 << 20;
    text.lines()
        .filter_map(|line| {
            let mut f = line.rsplitn(3, ',');
            let used: u64 = f.next()?.trim().parse().ok()?;
            let total: u64 = f.next()?.trim().parse().ok()?;
            let name = f.next()?.trim().to_string();
            let total_bytes = total.checked_mul(MIB)?;
            let free_bytes = total.saturating_sub(used).saturating_mul(MIB);
            Some(GpuMemory {
                name,
                total: total_bytes,
                free: free_bytes,
            })
        })
        .filter(|g| g.total > 0)
        .max_by_key(|g| g.total)
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn card(root: &std::path::Path, name: &str, files: &[(&str, &str)]) {
        let dev = root.join(name).join("device");
        std::fs::create_dir_all(&dev).unwrap();
        for (f, v) in files {
            std::fs::write(dev.join(f), v).unwrap();
        }
    }

    #[test]
    fn sysfs_picks_the_card_with_the_most_memory_and_subtracts_use() {
        let root = std::env::temp_dir().join(format!("conrod-drm-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        card(&root, "card0", &[("mem_info_vram_total", "536870912\n")]);
        card(
            &root,
            "card1",
            &[
                ("mem_info_vram_total", "12868124672\n"),
                ("mem_info_vram_used", "2147483648\n"),
                ("device", "0x73df\n"),
            ],
        );
        card(
            &root,
            "card1-DP-1",
            &[("mem_info_vram_total", "99999999999999")],
        );
        card(&root, "card2", &[("vendor", "0x8086")]);
        let gpu = query_sysfs(&root).unwrap();
        assert_eq!(gpu.total, 12868124672);
        assert_eq!(gpu.free, 12868124672 - 2147483648);
        assert_eq!(gpu.name, "AMD GPU 0x73df");
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(query_sysfs(&root), None);
    }

    #[test]
    fn nvidia_smi_output_is_read_in_mib() {
        let gpu = parse_nvidia_smi("NVIDIA GeForce RTX 3070 Ti, 8192, 1024\n").unwrap();
        assert_eq!(gpu.name, "NVIDIA GeForce RTX 3070 Ti");
        assert_eq!(gpu.total, 8192 << 20);
        assert_eq!(gpu.free, 7168 << 20);
        assert_eq!(parse_nvidia_smi(""), None);
    }
}
