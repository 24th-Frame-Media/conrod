//! Image work in flight, and the one number the capture needs from it.
//!
//! The thumbnail and preview pools (L30) add to [`PENDING`] before a decode
//! starts and subtract once it lands or fails. `--snapshot` waits for it to be
//! zero, so a capture never grabs the window while a cell is still empty.

use std::sync::atomic::AtomicUsize;

/// Decodes asked for and not yet landed.
pub static PENDING: AtomicUsize = AtomicUsize::new(0);

/// The `--mock` album's pictures (L26).
pub mod mock;
