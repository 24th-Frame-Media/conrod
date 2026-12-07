// Added by greycard on 2026-12-04 (GPL-3.0-or-later, as greycard is).
//
// The interface's colors re-encoded for a window whose surface is not
// sRGB. A Mac's window can be tagged with the monitor's color space so
// a picture already encoded for that monitor is shown as it is; the
// interface, drawn as sRGB values, would then be read through that
// space and change (greys darker under Adobe RGB's 2.2 curve). With a
// re-encoding set, every color the renderer draws (fills, strokes,
// text, shadows, gradient stops, the clear) and every pixel buffer it
// uploads (icons, thumbnails, Rust-drawn images) is re-encoded first,
// so the window server shows them as an sRGB window would. A native
// texture, which is how the picture comes, is drawn as it is.
//
// None is set by default, and then nothing changes: every color and
// buffer goes to femtovg as it came.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::{Duration, Instant};

use i_slint_core::graphics::SharedImageBuffer;
#[cfg(feature = "image-pixel-format-gray8")]
use i_slint_core::graphics::{Rgb8Pixel, SharedPixelBuffer};

/// A re-encoding of 8-bit values, in place.
pub trait Reencoder {
    /// Straight (not premultiplied) RGB or RGBA, `bytes_per_pixel` 3
    /// or 4; alpha is left as it is.
    fn straight(&self, px: &mut [u8], bytes_per_pixel: usize);
    /// Premultiplied RGBA.
    fn premultiplied(&self, px: &mut [u8]);
}

pub type Reencode = Rc<dyn Reencoder>;

thread_local! {
    static NOW: RefCell<Option<Reencode>> = const { RefCell::new(None) };
    /// Moved at every `set_interface_colors`: the renderer empties its
    /// caches, made under the last re-encoding, when it sees a change.
    static GENERATION: Cell<u64> = const { Cell::new(0) };
    /// Colors re-encoded since the last change, a frame drawing the
    /// same few hundred over and over.
    static MEMO: RefCell<HashMap<[u8; 4], [u8; 4]>> = RefCell::new(HashMap::new());
    /// The time spent re-encoding pixel buffers, and their pixels,
    /// since `take_spent` last asked.
    static SPENT: Cell<(Duration, u64)> = const { Cell::new((Duration::ZERO, 0)) };
}

/// Sets how what the renderer draws on this thread is re-encoded, or
/// `None` to draw it as it comes, the default. The renderer drops what
/// it has cached at its next frame, so everything is drawn again under
/// the new one; a frame's clear is worked out before its rendering
/// notifier runs, so set it before the frame for that to be right too.
pub fn set_interface_colors(reencode: Option<Reencode>) {
    NOW.with(|n| *n.borrow_mut() = reencode);
    MEMO.with(|m| m.borrow_mut().clear());
    GENERATION.with(|g| g.set(g.get() + 1));
}

/// The time spent re-encoding pixel buffers, and how many pixels,
/// since the last ask.
pub fn take_spent() -> (Duration, u64) {
    SPENT.with(|s| s.replace((Duration::ZERO, 0)))
}

pub(crate) fn generation() -> u64 {
    GENERATION.with(Cell::get)
}

fn now() -> Option<Reencode> {
    NOW.with(|n| n.borrow().clone())
}

fn timed(pixels: usize, f: impl FnOnce()) {
    let started = Instant::now();
    f();
    let took = started.elapsed();
    SPENT.with(|s| {
        let (t, n) = s.get();
        s.set((t + took, n + pixels as u64));
    });
}

/// One straight RGBA color, re-encoded.
pub(crate) fn color(rgba: [u8; 4]) -> [u8; 4] {
    let Some(reencode) = now() else {
        return rgba;
    };
    if let Some(done) = MEMO.with(|m| m.borrow().get(&rgba).copied()) {
        return done;
    }
    let mut px = rgba;
    reencode.straight(&mut px, 4);
    MEMO.with(|m| {
        let mut memo = m.borrow_mut();
        // Fades pass through colors of their own: kept within bounds.
        if memo.len() >= 1 << 16 {
            memo.clear();
        }
        memo.insert(rgba, px);
    });
    px
}

/// Premultiplied RGBA bytes, re-encoded, or `None` with no re-encoding
/// set.
pub(crate) fn premultiplied(data: &[u8]) -> Option<Vec<u8>> {
    let reencode = now()?;
    let mut px = data.to_vec();
    timed(px.len() / 4, || reencode.premultiplied(&mut px));
    Some(px)
}

/// A pixel buffer about to be uploaded, re-encoded, or `None` to upload
/// it as it is: no re-encoding set, or a format left alone. One copy,
/// the buffer being shared, and one pass over it, in its own format.
pub(crate) fn buffer(buffer: &SharedImageBuffer) -> Option<SharedImageBuffer> {
    let reencode = now()?;
    let pixels = (buffer.width() * buffer.height()) as usize;
    Some(match buffer {
        SharedImageBuffer::RGB8(b) => {
            let mut b = b.clone();
            timed(pixels, || reencode.straight(b.make_mut_bytes(), 3));
            SharedImageBuffer::RGB8(b)
        }
        SharedImageBuffer::RGBA8(b) => {
            let mut b = b.clone();
            timed(pixels, || reencode.straight(b.make_mut_bytes(), 4));
            SharedImageBuffer::RGBA8(b)
        }
        SharedImageBuffer::RGBA8Premultiplied(b) => {
            let mut b = b.clone();
            timed(pixels, || reencode.premultiplied(b.make_mut_bytes()));
            SharedImageBuffer::RGBA8Premultiplied(b)
        }
        #[cfg(feature = "image-pixel-format-gray8")]
        SharedImageBuffer::Gray8(b) => {
            let mut out = SharedPixelBuffer::<Rgb8Pixel>::new(b.width(), b.height());
            for (o, p) in out.make_mut_slice().iter_mut().zip(b.as_slice()) {
                *o = Rgb8Pixel { r: p.0, g: p.0, b: p.0 };
            }
            timed(pixels, || reencode.straight(out.make_mut_bytes(), 3));
            SharedImageBuffer::RGB8(out)
        }
        _ => return None,
    })
}
