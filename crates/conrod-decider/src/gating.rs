//! Which decision model a machine can run, from the video memory it has: the
//! teacher (`pplx-decider-flash`) at 8 or 4 bits, or the distilled 2B student.

/// What gets installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Quant {
    /// The official Q8_0 GGUF (near-lossless).
    Int8,
    /// Re-quantized from the Q8_0 on the machine (smaller, a little less exact).
    Int4,
    /// `conrod-decider:2b`, the distilled student (Q8_0, its own projector). Smaller
    /// and faster than the teacher at any quantization; the auto choice when the
    /// card cannot hold the teacher, or forced as the fast option.
    Student2b,
}

pub const GIB: u64 = 1 << 30;

impl Quant {
    pub fn label(self) -> &'static str {
        match self {
            Quant::Int8 => "int8",
            Quant::Int4 => "int4",
            Quant::Student2b => "2b",
        }
    }
    /// Video memory it needs free: weights, vision projector and compute buffers for a
    /// typical request (measured, see `docs/research/decider-runtime.md`).
    pub fn vram_needed(self) -> u64 {
        match self {
            Quant::Int8 => 6 * GIB + GIB / 2,
            Quant::Int4 => 4 * GIB + GIB / 2,
            // 2.17 GB weights + 0.82 GB projector + KV/compute: 3.96 GiB measured on an
            // RX 6700 XT (Vulkan/RADV) for a 1.6 MP request, the teacher's int8 being 5.86.
            Quant::Student2b => 4 * GIB + GIB / 4,
        }
    }
}

/// The quantization to use, or `None` when the GPU cannot hold even the smallest.
/// `forced` is the user's override; a forced one that does not fit is still refused.
pub fn choose(free_bytes: u64, forced: Option<Quant>) -> Option<Quant> {
    let fits = |q: Quant| free_bytes >= q.vram_needed();
    match forced {
        Some(q) => fits(q).then_some(q),
        None if fits(Quant::Int8) => Some(Quant::Int8),
        None if fits(Quant::Int4) => Some(Quant::Int4),
        None if fits(Quant::Student2b) => Some(Quant::Student2b),
        None => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_biggest_quantization_that_fits_wins() {
        assert_eq!(choose(12 * GIB, None), Some(Quant::Int8));
        assert_eq!(choose(5 * GIB, None), Some(Quant::Int4));
        assert_eq!(choose(7 * GIB, None), Some(Quant::Int8));
        // Below the teacher's 4-bit, the distilled 2B student is the last resort.
        assert_eq!(choose(4 * GIB + GIB / 3, None), Some(Quant::Student2b));
        assert_eq!(choose(3 * GIB, None), None);
    }

    #[test]
    fn a_forced_choice_must_still_fit() {
        assert_eq!(choose(12 * GIB, Some(Quant::Int4)), Some(Quant::Int4));
        assert_eq!(choose(5 * GIB, Some(Quant::Int8)), None);
        assert_eq!(
            choose(12 * GIB, Some(Quant::Student2b)),
            Some(Quant::Student2b)
        );
        assert_eq!(choose(4 * GIB, Some(Quant::Student2b)), None);
    }
}
