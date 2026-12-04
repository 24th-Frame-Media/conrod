//! Whether a machine can run the decision model, from the video memory it has free.

pub const GIB: u64 = 1 << 30;

/// Video memory the decision model needs free: weights, vision projector and compute
/// buffers for a typical request (measured, see `docs/research/decider-runtime.md`).
/// 2.17 GB weights + 0.82 GB projector + KV/compute: 3.96 GiB measured on an RX 6700 XT
/// (Vulkan/RADV) for a 1.6 MP request.
pub const VRAM_NEEDED: u64 = 4 * GIB + GIB / 4;

/// Whether `free_bytes` of video memory can hold the decision model.
pub fn fits(free_bytes: u64) -> bool {
    free_bytes >= VRAM_NEEDED
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_fits_only_with_the_measured_headroom() {
        assert!(fits(12 * GIB));
        assert!(fits(VRAM_NEEDED));
        assert!(fits(4 * GIB + GIB / 3));
        assert!(!fits(4 * GIB));
        assert!(!fits(3 * GIB));
    }
}
