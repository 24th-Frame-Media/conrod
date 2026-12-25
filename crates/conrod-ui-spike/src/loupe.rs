//! The loupe's arithmetic: where the picture sits in the view for a zoom
//! and a pan, and where a box drawn over a fraction of the frame lands.
//! Pure, so zooming around the cursor can be tested without a window.

/// How far a wheel notch zooms: one notch is 60 logical pixels in the
/// winit backend, and each is a 15 % step.
const NOTCH: f64 = 60.0;
const STEP: f64 = 1.15;
/// The furthest in the loupe zooms: 800 %.
const MOST: f64 = 8.0;

/// Where the picture is drawn, in view pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

/// The loupe's state for one frame.
#[derive(Debug, Default)]
pub struct Loupe {
    pub image_w: f64,
    pub image_h: f64,
    pub view_w: f64,
    pub view_h: f64,
    /// Image pixels to view pixels.
    pub scale: f64,
    /// The scale Fit comes to.
    pub fit: f64,
    /// The picture's top-left in the view.
    x: f64,
    y: f64,
    dragging: bool,
    last: (f64, f64),
}

impl Loupe {
    /// The view changed size: keep the picture in it, at the zoom it had
    /// when there is one, else at Fit.
    pub fn set_view(&mut self, width: f64, height: f64) {
        self.view_w = width.max(1.0);
        self.view_h = height.max(1.0);
        let had_image = self.image_w > 0.0 && self.image_h > 0.0;
        if had_image {
            self.fit = (self.view_w / self.image_w).min(self.view_h / self.image_h);
            if self.scale <= 0.0 {
                self.scale = self.fit;
                self.center();
            } else {
                self.clamp();
            }
        }
    }

    /// A frame came: show it at Fit.
    pub fn open(&mut self, image_w: f64, image_h: f64) {
        self.image_w = image_w.max(1.0);
        self.image_h = image_h.max(1.0);
        self.fit = (self.view_w / self.image_w)
            .min(self.view_h / self.image_h)
            .min(1.0);
        self.scale = self.fit;
        self.center();
    }

    pub fn close(&mut self) {
        self.image_w = 0.0;
        self.image_h = 0.0;
        self.scale = 0.0;
    }

    /// Fit the whole frame in the view, centred.
    pub fn fit(&mut self) {
        if self.image_w > 0.0 {
            self.fit = (self.view_w / self.image_w)
                .min(self.view_h / self.image_h)
                .min(1.0);
            self.scale = self.fit;
            self.center();
        }
    }

    /// One image pixel to one view pixel, centred.
    pub fn one_to_one(&mut self) {
        if self.image_w > 0.0 {
            self.scale = 1.0;
            self.center();
        }
    }

    /// The wheel: zoom by `delta` around the view point `(px, py)`, so
    /// the image under the cursor stays under it.
    pub fn zoom_at(&mut self, px: f64, py: f64, delta: f64) {
        if self.image_w <= 0.0 || self.scale <= 0.0 {
            return;
        }
        let factor = STEP.powf(delta / NOTCH);
        let wanted = (self.scale * factor).clamp(self.fit.clamp(0.01, 1.0), MOST);
        if (wanted - self.scale).abs() < 1e-9 {
            return;
        }
        let ix = (px - self.x) / self.scale;
        let iy = (py - self.y) / self.scale;
        self.scale = wanted;
        self.x = px - ix * self.scale;
        self.y = py - iy * self.scale;
        self.clamp();
    }

    /// A press starts a pan.
    pub fn pan_start(&mut self, px: f64, py: f64) {
        self.dragging = true;
        self.last = (px, py);
    }

    /// The pointer moved while pressed: drag the picture with it.
    pub fn pan_to(&mut self, px: f64, py: f64) {
        if !self.dragging || self.image_w <= 0.0 {
            return;
        }
        self.x += px - self.last.0;
        self.y += py - self.last.1;
        self.last = (px, py);
        self.clamp();
    }

    pub fn pan_end(&mut self) {
        self.dragging = false;
    }

    /// The picture's rect in the view.
    pub fn rect(&self) -> Rect {
        Rect {
            x: self.x,
            y: self.y,
            w: self.image_w * self.scale,
            h: self.image_h * self.scale,
        }
    }

    /// Where a box given as fractions of the frame lands in the view.
    pub fn box_rect(&self, corner: [f32; 4]) -> Rect {
        let r = self.rect();
        let x1 = f64::from(corner[0]).clamp(0.0, 1.0);
        let y1 = f64::from(corner[1]).clamp(0.0, 1.0);
        let x2 = f64::from(corner[2]).clamp(0.0, 1.0);
        let y2 = f64::from(corner[3]).clamp(0.0, 1.0);
        Rect {
            x: r.x + x1.min(x2) * r.w,
            y: r.y + y1.min(y2) * r.h,
            w: (x2 - x1).abs() * r.w,
            h: (y2 - y1).abs() * r.h,
        }
    }

    /// The zoom in words, as the foot shows it.
    pub fn label(&self) -> String {
        if self.image_w <= 0.0 {
            return String::from("no frame");
        }
        let percent = self.scale * 100.0;
        let fit = if (self.scale - self.fit).abs() < 1e-6 {
            " · fit"
        } else {
            ""
        };
        format!("{percent:.0}%{fit}")
    }

    /// Hold the picture inside the view: centred where it is smaller.
    fn clamp(&mut self) {
        let w = self.image_w * self.scale;
        let h = self.image_h * self.scale;
        self.x = if w <= self.view_w {
            (self.view_w - w) / 2.0
        } else {
            self.x.clamp(self.view_w - w, 0.0)
        };
        self.y = if h <= self.view_h {
            (self.view_h - h) / 2.0
        } else {
            self.y.clamp(self.view_h - h, 0.0)
        };
    }

    fn center(&mut self) {
        self.x = (self.view_w - self.image_w * self.scale) / 2.0;
        self.y = (self.view_h - self.image_h * self.scale) / 2.0;
    }
}

/// `rect` as dashes: each side walked in `on`/`off` steps, every dash its
/// own `M … L …` so no stroke joins two.
pub fn dashed_rect(rect: Rect, on: f64, off: f64) -> String {
    let mut path = String::new();
    let (x0, y0) = (rect.x, rect.y);
    let (x1, y1) = (rect.x + rect.w, rect.y + rect.h);
    dash_line(&mut path, (x0, y0), (x1, y0), on, off);
    dash_line(&mut path, (x1, y0), (x1, y1), on, off);
    dash_line(&mut path, (x1, y1), (x0, y1), on, off);
    dash_line(&mut path, (x0, y1), (x0, y0), on, off);
    path
}

fn dash_line(path: &mut String, from: (f64, f64), to: (f64, f64), on: f64, off: f64) {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    let length = (dx * dx + dy * dy).sqrt();
    if length <= 0.0 || on <= 0.0 {
        return;
    }
    let step = on + off;
    let mut at = 0.0;
    while at < length {
        let end = (at + on).min(length);
        let ax = from.0 + dx * (at / length);
        let ay = from.1 + dy * (at / length);
        let bx = from.0 + dx * (end / length);
        let by = from.1 + dy * (end / length);
        path.push_str(&format!("M {ax:.1} {ay:.1} L {bx:.1} {by:.1} "));
        at += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loupe() -> Loupe {
        let mut loupe = Loupe::default();
        loupe.set_view(1000.0, 800.0);
        loupe.open(4000.0, 3000.0);
        loupe
    }

    #[test]
    fn fit_shows_the_whole_frame_centred() {
        let loupe = loupe();
        // 1000/4000 = 0.25, 800/3000 = 0.2667: fit is 0.25.
        assert!((loupe.fit - 0.25).abs() < 1e-9);
        let r = loupe.rect();
        assert!((r.w - 1000.0).abs() < 1e-6);
        assert!((r.h - 750.0).abs() < 1e-6);
        assert!((r.y - 25.0).abs() < 1e-6, "centred vertically");
    }

    #[test]
    fn one_to_one_is_one_pixel_a_pixel() {
        let mut loupe = loupe();
        loupe.one_to_one();
        assert!((loupe.scale - 1.0).abs() < 1e-9);
        let r = loupe.rect();
        assert!((r.w - 4000.0).abs() < 1e-6);
        // Centred: the top-left is half the overflow out, negative.
        assert!((r.x - (1000.0 - 4000.0) / 2.0).abs() < 1e-6);
    }

    #[test]
    fn zooming_around_the_cursor_keeps_the_point_under_it() {
        let mut loupe = loupe();
        let (cx, cy) = (700.0, 300.0);
        let before = {
            let r = loupe.rect();
            ((cx - r.x) / loupe.scale, (cy - r.y) / loupe.scale)
        };
        loupe.zoom_at(cx, cy, 60.0);
        let after = {
            let r = loupe.rect();
            ((cx - r.x) / loupe.scale, (cy - r.y) / loupe.scale)
        };
        assert!((before.0 - after.0).abs() < 0.5, "{before:?} {after:?}");
        assert!((before.1 - after.1).abs() < 0.5, "{before:?} {after:?}");
        assert!(loupe.scale > 0.25);
    }

    #[test]
    fn the_pan_is_held_to_the_picture() {
        let mut loupe = loupe();
        loupe.one_to_one();
        loupe.pan_start(500.0, 400.0);
        loupe.pan_to(500.0 + 100_000.0, 400.0 + 100_000.0);
        let r = loupe.rect();
        assert!(r.x <= 0.0 && r.y <= 0.0);
        loupe.pan_to(-100_000.0, -100_000.0);
        let r = loupe.rect();
        assert!(r.x >= 1000.0 - 4000.0);
        assert!(r.y >= 800.0 - 3000.0);
        // A picture smaller than the view stays centred when dragged.
        let mut small = Loupe::default();
        small.set_view(1000.0, 800.0);
        small.open(500.0, 400.0);
        small.pan_start(10.0, 10.0);
        small.pan_to(600.0, 600.0);
        let r = small.rect();
        assert!((r.x - 250.0).abs() < 1e-6);
        assert!((r.y - 200.0).abs() < 1e-6);
    }

    #[test]
    fn a_box_lands_on_the_picture_as_it_zooms() {
        let mut loupe = loupe();
        let box_rect = [0.25, 0.25, 0.75, 0.75];
        let at_fit = loupe.box_rect(box_rect);
        assert!((at_fit.w - 500.0).abs() < 1e-6);
        loupe.one_to_one();
        let at_one = loupe.box_rect(box_rect);
        assert!((at_one.w - 2000.0).abs() < 1e-6);
        // The box follows the pan.
        let before = at_one.x;
        loupe.pan_start(0.0, 0.0);
        loupe.pan_to(100.0, 0.0);
        assert!((loupe.box_rect(box_rect).x - (before + 100.0)).abs() < 1e-6);
    }

    #[test]
    fn the_dashes_are_each_their_own_segment() {
        let path = dashed_rect(
            Rect {
                x: 0.0,
                y: 0.0,
                w: 100.0,
                h: 50.0,
            },
            10.0,
            5.0,
        );
        // 100 px side at 15 px a step: 7 dashes; the short side: 4.
        assert_eq!(path.matches('M').count(), 7 + 4 + 7 + 4);
        assert!(path.starts_with("M 0.0 0.0 L 10.0 0.0"));
        assert!(path.ends_with(' '));
    }

    #[test]
    fn zooming_out_never_goes_below_fit() {
        let mut loupe = Loupe::default();
        loupe.set_view(100.0, 100.0);
        loupe.open(50.0, 50.0);
        // Fit caps at 1: a small frame is shown at one to one.
        assert_eq!(loupe.fit, 1.0);
        loupe.zoom_at(10.0, 10.0, -600.0);
        assert_eq!(loupe.scale, 1.0);
        // In is allowed, up to the cap.
        for _ in 0..40 {
            loupe.zoom_at(10.0, 10.0, 60.0);
        }
        assert_eq!(loupe.scale, MOST);
    }
}
