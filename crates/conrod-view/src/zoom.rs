// SPDX-License-Identifier: AGPL-3.0-or-later
// Adapted from greycard crates/greycard-ui/src/zoom.rs @0f3e037
//
//! Zoom geometry for the photo viewer: how a photo fits the stage, how far it
//! may pan, where a click lands when the view zooms, and what shape the stage
//! takes.
//!
//! Port of `frontend/src/lib/zoom.mjs`, merged with the greycard viewport's
//! zoom ideas: a fit never enlarges the photo, a wheel pan stops at the frame's
//! edge instead of running the picture off the view, and a compare view's tiles
//! each measure the pointer from their own middle. Everything here is about the
//! PHOTO, not the frame, so zooming a tall photo never crops it to a wide box.

/// The photo's size inside the stage (fit-contained, so the whole frame stays
/// visible) and the scale that shows it at its own pixels (1:1).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FitScale {
    pub scale1to1: f64,
    pub image_w: f64,
    pub image_h: f64,
}

/// The view after a zoom or a focus: the photo's scale and its offset.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct View {
    pub scale: f64,
    pub x: f64,
    pub y: f64,
}

impl View {
    pub fn identity() -> View {
        View {
            scale: 1.0,
            x: 0.0,
            y: 0.0,
        }
    }
}

/// The photo's size inside the stage and the 1:1 scale.
pub fn fit_scale_and_size(
    container_w: f64,
    container_h: f64,
    natural_w: f64,
    natural_h: f64,
) -> FitScale {
    if container_w == 0.0 || container_h == 0.0 || natural_w == 0.0 || natural_h == 0.0 {
        return FitScale {
            scale1to1: 2.5,
            image_w: if container_w != 0.0 {
                container_w
            } else {
                800.0
            },
            image_h: if container_h != 0.0 {
                container_h
            } else {
                600.0
            },
        };
    }
    let image_aspect = natural_w / natural_h;
    let stage_aspect = container_w / container_h;
    let (image_w, image_h) = if image_aspect > stage_aspect {
        (container_w, container_w / image_aspect)
    } else {
        (container_h * image_aspect, container_h)
    };
    FitScale {
        scale1to1: (natural_w / image_w).max(1.0),
        image_w,
        image_h,
    }
}

/// How far the photo may move from the middle: its own edges stop at the
/// stage's edges.
pub fn clamp_pan(value: f64, scale: f64, image_dimension: f64, container_dimension: f64) -> f64 {
    let max = ((image_dimension * scale - container_dimension) / 2.0).max(0.0);
    value.clamp(-max, max)
}

/// The state one zoom starts from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ZoomToPoint {
    /// The pointer's distance from the middle of the stage, in stage pixels.
    pub offset_x: Option<f64>,
    pub offset_y: Option<f64>,
    pub view: View,
    pub scale: f64,
    /// The photo's size at 1:1 with the stage.
    pub image_w: f64,
    pub image_h: f64,
    pub container_w: f64,
    pub container_h: f64,
    /// A click zooms to the point and puts it in the middle.
    pub centre: bool,
}

/// The view after a zoom: the photo keeps the point under the cursor (or the
/// cursor's point moves to the middle on a click), and never slides past its
/// own edges.
pub fn zoom_to_point(input: ZoomToPoint) -> View {
    let (target_x, target_y) = match (input.offset_x, input.offset_y) {
        (Some(offset_x), Some(offset_y)) => {
            // The point under the cursor, in the photo's own pixels.
            let image_x = (offset_x - input.view.x) / input.view.scale;
            let image_y = (offset_y - input.view.y) / input.view.scale;
            if input.centre || input.view.scale <= 1.01 {
                // A click zooms to that point and puts it in the middle.
                (-image_x * input.scale, -image_y * input.scale)
            } else {
                // A wheel keeps the point under the cursor where it is.
                (
                    offset_x - image_x * input.scale,
                    offset_y - image_y * input.scale,
                )
            }
        }
        _ => (
            (input.view.x / input.view.scale) * input.scale,
            (input.view.y / input.view.scale) * input.scale,
        ),
    };
    View {
        scale: input.scale,
        x: clamp_pan(target_x, input.scale, input.image_w, input.container_w),
        y: clamp_pan(target_y, input.scale, input.image_h, input.container_h),
    }
}

/// Scale and pan that put the middle of `box` (a fraction of the photo) in the
/// middle of the stage.
pub fn focus_view(
    box_: [f64; 4],
    container_w: f64,
    container_h: f64,
    image_w: f64,
    image_h: f64,
    scale1to1: f64,
) -> View {
    let [x1, y1, x2, y2] = box_;
    let cx = (x1 + x2) / 2.0;
    let cy = (y1 + y2) / 2.0;
    let bw = (x2 - x1).max(0.01);
    let bh = (y2 - y1).max(0.01);
    let fit_subject_scale = 0.75 / bw.max(bh);
    let scale = scale1to1.max(fit_subject_scale.min(scale1to1 * 2.0));
    let raw_x = -(cx - 0.5) * image_w * scale;
    let raw_y = -(cy - 0.5) * image_h * scale;
    View {
        scale,
        x: clamp_pan(raw_x, scale, image_w, container_w),
        y: clamp_pan(raw_y, scale, image_h, container_h),
    }
}

/// The zoom in display pixels per image pixel: `asked` when it is one, else the
/// fit of an `image` into a `cell`. A fit never enlarges.
pub fn effective(asked: f64, cell: (f64, f64), image: (f64, f64)) -> f64 {
    if asked > 0.0 {
        return asked;
    }
    if image.0 <= 0.0 || image.1 <= 0.0 {
        return 1.0;
    }
    (cell.0 / image.0).min(cell.1 / image.1).min(1.0)
}

/// The zoom a wheel notch asks for, from the delta Slint reports. Slint's
/// delta is positive when the wheel is rolled away from you (the gesture that
/// scrolls a page up), and that zooms in, as it does in a browser or a photo
/// viewer.
pub fn wheel_factor(delta: f64) -> f64 {
    (delta * 0.0025).exp()
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_wheel_rolled_away_zooms_in_and_the_other_way_zooms_out() {
        assert!(super::wheel_factor(120.0) > 1.0);
        assert!(super::wheel_factor(-120.0) < 1.0);
        assert_eq!(super::wheel_factor(0.0), 1.0);
    }

    use super::*;

    /// Where a point of the photo (in photo pixels, from the photo's middle)
    /// sits in the stage.
    fn on_stage(image_x: f64, image_y: f64, view: View) -> (f64, f64) {
        (view.x + image_x * view.scale, view.y + image_y * view.scale)
    }

    fn zoom(
        offset_x: Option<f64>,
        offset_y: Option<f64>,
        view: View,
        scale: f64,
        image_w: f64,
        image_h: f64,
        container_w: f64,
        container_h: f64,
        centre: bool,
    ) -> View {
        zoom_to_point(ZoomToPoint {
            offset_x,
            offset_y,
            view,
            scale,
            image_w,
            image_h,
            container_w,
            container_h,
            centre,
        })
    }

    #[test]
    fn a_photo_is_fitted_inside_the_stage_whole_whatever_its_shape() {
        let tall = fit_scale_and_size(900.0, 600.0, 800.0, 1200.0);
        assert_eq!(tall.image_h, 600.0);
        assert_eq!(tall.image_w, 400.0);
        assert_eq!(tall.scale1to1, 2.0);
        let wide = fit_scale_and_size(900.0, 600.0, 1800.0, 1200.0);
        assert_eq!(wide.image_w, 900.0);
        assert_eq!(wide.image_h, 600.0);
        assert_eq!(wide.scale1to1, 2.0);
        let none = fit_scale_and_size(0.0, 0.0, 0.0, 0.0);
        assert_eq!(none.image_w, 800.0);
        assert_eq!(none.image_h, 600.0);
    }

    #[test]
    fn the_photo_stops_at_its_own_edges() {
        assert_eq!(clamp_pan(999.0, 2.0, 900.0, 600.0), 600.0);
        assert_eq!(clamp_pan(-999.0, 2.0, 900.0, 600.0), -600.0);
        assert_eq!(clamp_pan(999.0, 2.0, 400.0, 900.0), 0.0);
        assert!(clamp_pan(-999.0, 2.0, 400.0, 900.0).abs() < 1e-9);
    }

    #[test]
    fn a_click_zooms_to_that_point_and_puts_it_in_the_middle() {
        let view = View::identity();
        let zoomed = zoom(
            Some(-100.0),
            Some(-150.0),
            view,
            2.0,
            900.0,
            600.0,
            900.0,
            600.0,
            true,
        );
        assert_eq!(zoomed.x, 200.0);
        assert_eq!(zoomed.y, 300.0);
        let after = on_stage(-100.0, -150.0, zoomed);
        assert_eq!(after.0, 0.0);
        assert_eq!(after.1, 0.0);
    }

    #[test]
    fn a_tall_photo_in_a_wide_stage_stays_whole_and_only_its_tall_edges_move() {
        let zoomed = zoom(
            Some(-100.0),
            Some(-150.0),
            View::identity(),
            2.0,
            400.0,
            600.0,
            900.0,
            600.0,
            true,
        );
        assert_eq!(zoomed.x, 0.0);
        assert_eq!(zoomed.y, 300.0);
    }

    #[test]
    fn a_wheel_keeps_the_point_under_the_cursor_where_it_is() {
        let view = View {
            scale: 2.0,
            x: 0.0,
            y: 0.0,
        };
        let zoomed = zoom(
            Some(-100.0),
            Some(-150.0),
            view,
            4.0,
            900.0,
            600.0,
            900.0,
            600.0,
            false,
        );
        assert_eq!(zoomed.x, 100.0);
        assert_eq!(zoomed.y, 150.0);
        let after = on_stage(-50.0, -75.0, zoomed);
        assert_eq!(after.0, -100.0);
        assert_eq!(after.1, -150.0);
    }

    #[test]
    fn the_detection_box_lands_in_the_middle_of_the_stage() {
        let view = focus_view([0.1, 0.3, 0.3, 0.5], 533.0, 800.0, 533.0, 800.0, 1.5);
        assert!(view.scale >= 1.5);
        assert!(view.x > 0.0);
        assert!(view.y > 0.0);
        assert!((view.x + (0.2 - 0.5) * 533.0 * view.scale).abs() < 0.001);
        assert!((view.y + (0.4 - 0.5) * 800.0 * view.scale).abs() < 0.001);
    }

    #[test]
    fn a_fit_brings_the_whole_picture_in_and_never_enlarges() {
        assert!((effective(0.0, (1000.0, 1000.0), (6000.0, 4000.0)) - 1.0 / 6.0).abs() < 1e-6);
        assert!((effective(0.0, (1000.0, 1000.0), (4000.0, 6000.0)) - 1.0 / 6.0).abs() < 1e-6);
        assert_eq!(effective(0.0, (1000.0, 1000.0), (400.0, 300.0)), 1.0);
        assert_eq!(effective(2.0, (1000.0, 1000.0), (6000.0, 4000.0)), 2.0);
        assert_eq!(effective(0.25, (10.0, 10.0), (6000.0, 4000.0)), 0.25);
    }
}
