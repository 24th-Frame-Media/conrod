//! Whether a machine can run the decision model, from the video memory it has free.

pub const GIB: u64 = 1 << 30;

/// Video memory the decision model needs free: weights, vision projector and compute
/// buffers for a typical request (measured, see `docs/research/decider-runtime.md`).
/// 2.17 GB weights + 0.82 GB projector + KV/compute: 3.96 GiB measured on an RX 6700 XT
/// (Vulkan/RADV) for a 1.6 MP request.
pub const VRAM_NEEDED: u64 = 4 * GIB + GIB / 4;

/// What the Smaller build needs free: 1.36 GB weights + 0.45 GB 8-bit projector,
/// 3.04 GiB measured, plus the same quarter of a GiB.
pub const VRAM_NEEDED_SMALL: u64 = 33 * GIB / 10;

/// The free video memory one size needs: Best when `small` is false.
pub fn needed(small: bool) -> u64 {
    if small {
        VRAM_NEEDED_SMALL
    } else {
        VRAM_NEEDED
    }
}

/// Whether `free_bytes` of video memory can hold the decision model (Best).
pub fn fits(free_bytes: u64) -> bool {
    fits_size(free_bytes, false)
}

/// Whether `free_bytes` can hold one size of the decision model.
pub fn fits_size(free_bytes: u64, small: bool) -> bool {
    free_bytes >= needed(small)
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

    #[test]
    fn the_smaller_build_fits_a_smaller_card() {
        const { assert!(VRAM_NEEDED_SMALL < VRAM_NEEDED) };
        assert!(fits_size(4 * GIB, true), "4 GiB holds Smaller");
        assert!(!fits_size(4 * GIB, false), "but not Best");
        assert!(fits_size(VRAM_NEEDED_SMALL, true));
        assert!(!fits_size(3 * GIB, true));
        assert_eq!(needed(false), VRAM_NEEDED);
    }
}
