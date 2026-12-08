//! WCAG 2.x relative luminance and contrast ratios.
//!
//! The theme's palettes promise that words stay readable on the surfaces
//! they sit on: a primary button's ink on its amber fill, accent words on
//! a panel, body text, and secondary text. `ui/theme.slint` and
//! `tests::palettes` below hold the same numbers; a change to one has to
//! change the other, and the tests are what say whether the pair still
//! passes.

/// One sRGB colour, 8 bits per channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub const fn new(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b }
    }

    /// The relative luminance of WCAG 2.x (0.0 black to 1.0 white).
    pub fn luminance(self) -> f64 {
        fn linear(channel: u8) -> f64 {
            let c = f64::from(channel) / 255.0;
            if c <= 0.040_45 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * linear(self.r) + 0.7152 * linear(self.g) + 0.0722 * linear(self.b)
    }

    /// The contrast ratio between two colours, from 1.0 (none) to 21.0
    /// (black on white), in either order.
    pub fn contrast(self, other: Self) -> f64 {
        let a = self.luminance();
        let b = other.luminance();
        let (lighter, darker) = if a >= b { (a, b) } else { (b, a) };
        (lighter + 0.05) / (darker + 0.05)
    }
}

/// The contrast ratio between two colours, in either order.
pub fn contrast_ratio(a: Rgb, b: Rgb) -> f64 {
    a.contrast(b)
}

/// Whether `foreground` reaches `least` on `background`.
pub fn is_readable(foreground: Rgb, background: Rgb, least: f64) -> bool {
    foreground.contrast(background) >= least
}

#[cfg(test)]
mod tests {
    use super::Rgb;

    // Keep in step with `ui/theme.slint`: the same palettes and the same
    // semantic pairs. The Light accent and fill are one 2 % lightness
    // step darker than the brief's #a86c0c, which read only 4.19:1
    // against `on-accent`; the step takes it to 4.63:1. `text-muted` is
    // also checked on a chip's plate (`base`) and on a raised plate (the
    // spinner's ring), where a dimmed zero chip and the ring that has no
    // accent arc yet must still be seen.
    struct Palette {
        name: &'static str,
        surface: Rgb,
        base: Rgb,
        raised: Rgb,
        text: Rgb,
        text_secondary: Rgb,
        text_muted: Rgb,
        accent: Rgb,
        accent_text: Rgb,
        on_accent: Rgb,
    }

    const CHARCOAL: Palette = Palette {
        name: "charcoal",
        surface: Rgb::new(0x1e, 0x1e, 0x1e),
        base: Rgb::new(0x17, 0x17, 0x17),
        raised: Rgb::new(0x26, 0x26, 0x26),
        text: Rgb::new(0xec, 0xec, 0xec),
        text_secondary: Rgb::new(0xa9, 0xa9, 0xa9),
        text_muted: Rgb::new(0x73, 0x73, 0x73),
        accent: Rgb::new(0xe3, 0xa8, 0x3a),
        accent_text: Rgb::new(0xe3, 0xa8, 0x3a),
        on_accent: Rgb::new(0x1a, 0x14, 0x07),
    };

    const GREY: Palette = Palette {
        name: "grey",
        surface: Rgb::new(0x49, 0x49, 0x49),
        base: Rgb::new(0x41, 0x41, 0x41),
        raised: Rgb::new(0x4f, 0x4f, 0x4f),
        text: Rgb::new(0xf4, 0xf4, 0xf4),
        text_secondary: Rgb::new(0xd2, 0xd2, 0xd2),
        text_muted: Rgb::new(0xa3, 0xa3, 0xa3),
        accent: Rgb::new(0xe3, 0xa8, 0x3a),
        accent_text: Rgb::new(0xef, 0xbb, 0x58),
        on_accent: Rgb::new(0x1a, 0x14, 0x07),
    };

    const LIGHT: Palette = Palette {
        name: "light",
        surface: Rgb::new(0xf4, 0xf4, 0xf4),
        base: Rgb::new(0xed, 0xed, 0xed),
        raised: Rgb::new(0xfa, 0xfa, 0xfa),
        text: Rgb::new(0x16, 0x16, 0x16),
        text_secondary: Rgb::new(0x3f, 0x3f, 0x3f),
        text_muted: Rgb::new(0x5f, 0x5f, 0x5f),
        accent: Rgb::new(0x9e, 0x66, 0x0b),
        accent_text: Rgb::new(0x7a, 0x52, 0x00),
        on_accent: Rgb::new(0xff, 0xfa, 0xf0),
    };

    const PALETTES: [&Palette; 3] = [&CHARCOAL, &GREY, &LIGHT];

    // Keep in step with `ui/theme.slint`'s `overlay-*`: the pills over a
    // photograph are the same in every palette, since a picture's
    // brightness does not follow the page's. Charcoal's dark words on
    // Light's pale surface would vanish on the plate.
    const OVERLAY_PLATE: Rgb = Rgb::new(0x00, 0x00, 0x00);
    const OVERLAY_ALPHA: f64 = 0.8;
    const OVERLAY_TEXT: Rgb = Rgb::new(0xf2, 0xf2, 0xf2);
    const OVERLAY_DIM: Rgb = Rgb::new(0xb9, 0xb9, 0xbe);
    const OVERLAY_BAD: Rgb = Rgb::new(0xf0, 0x78, 0x7c);
    const OVERLAY_GOOD: Rgb = Rgb::new(0x4c, 0xc3, 0x8a);
    const OVERLAY_WARN: Rgb = Rgb::new(0xcf, 0xae, 0x5a);

    /// `top` drawn at `alpha` over `under`, as the renderer composites a
    /// pill's translucent plate on the picture beneath it.
    fn over(top: Rgb, alpha: f64, under: Rgb) -> Rgb {
        let mix = |a: u8, b: u8| {
            (f64::from(a) * alpha + f64::from(b) * (1.0 - alpha)).round() as u8
        };
        Rgb::new(
            mix(top.r, under.r),
            mix(top.g, under.g),
            mix(top.b, under.b),
        )
    }

    /// The pairs every palette promises, with the least ratio allowed.
    const PAIRS: [(&str, fn(&Palette) -> Rgb, fn(&Palette) -> Rgb, f64); 6] = [
        ("on-accent on accent", |p| p.on_accent, |p| p.accent, 4.5),
        (
            "accent-text on surface",
            |p| p.accent_text,
            |p| p.surface,
            4.5,
        ),
        ("text on surface", |p| p.text, |p| p.surface, 7.0),
        (
            "text-secondary on surface",
            |p| p.text_secondary,
            |p| p.surface,
            4.5,
        ),
        (
            "a zero chip's label on its plate",
            |p| p.text_muted,
            |p| p.base,
            3.0,
        ),
        (
            "the spinner's ring on a raised plate",
            |p| p.text_muted,
            |p| p.raised,
            3.0,
        ),
    ];

    #[test]
    fn black_on_white_is_twenty_one_to_one() {
        let ratio = Rgb::new(0, 0, 0).contrast(Rgb::new(255, 255, 255));
        assert!(
            (ratio - 21.0).abs() < 1e-9,
            "black on white measured {ratio:.4}:1"
        );
    }

    #[test]
    fn a_colour_against_itself_is_one_to_one() {
        assert_eq!(
            Rgb::new(0x6e, 0xa8, 0xff).contrast(Rgb::new(0x6e, 0xa8, 0xff)),
            1.0
        );
    }

    #[test]
    fn contrast_does_not_depend_on_the_order() {
        let a = Rgb::new(0x1e, 0x1e, 0x1e);
        let b = Rgb::new(0xec, 0xec, 0xec);
        assert!((a.contrast(b) - b.contrast(a)).abs() < 1e-12);
    }

    #[test]
    fn palettes_keep_their_contrast_promises() {
        for palette in PALETTES {
            for (what, foreground, background, least) in PAIRS {
                let fg = foreground(palette);
                let bg = background(palette);
                let ratio = fg.contrast(bg);
                assert!(
                    ratio >= least,
                    "{}: {what} is {ratio:.2}:1, below {least:.1}:1",
                    palette.name
                );
            }
        }
    }

    #[test]
    fn on_accent_also_reads_on_the_primary_fill() {
        // §1.1: a primary button fills with `fill` and writes `on-accent`
        // on it. `fill` is the accent in every palette, and the test
        // above covers it, but a button's ink is the pair users meet.
        for palette in PALETTES {
            let ratio = palette.on_accent.contrast(palette.accent);
            assert!(
                ratio >= 4.5,
                "{}: on-accent on the primary fill is {ratio:.2}:1, below 4.5:1",
                palette.name
            );
        }
    }

    #[test]
    fn muted_text_is_a_label_only() {
        // Documented rather than enforced: Charcoal keeps `text-muted` at
        // 3.6:1 on its surface, for the labels of disabled controls only.
        let ratio = Rgb::new(0x73, 0x73, 0x73).contrast(CHARCOAL.surface);
        assert!(
            (3.5..4.5).contains(&ratio),
            "charcoal muted text measured {ratio:.2}:1"
        );
    }

    #[test]
    fn every_pill_reads_on_its_plate_over_a_white_frame() {
        // The plate's worst ground is a blown white photograph: 80 % black
        // over it is #333333. Every mark the grid draws on the plate (the
        // stars, the state marks, the burst's rank) must still read there,
        // in every palette, since the plate does not change with the page.
        let plate = over(OVERLAY_PLATE, OVERLAY_ALPHA, Rgb::new(255, 255, 255));
        for (what, ink) in [
            ("overlay-text", OVERLAY_TEXT),
            ("overlay-dim", OVERLAY_DIM),
            ("overlay-bad", OVERLAY_BAD),
            ("overlay-good", OVERLAY_GOOD),
            ("overlay-warn", OVERLAY_WARN),
        ] {
            let ratio = ink.contrast(plate);
            assert!(
                ratio >= 4.5,
                "{what} on the overlay plate is {ratio:.2}:1, below 4.5:1"
            );
        }
        // And a plate never brightens a mark: its own ink on it, over the
        // darkest picture, reads too.
        let dark = over(OVERLAY_PLATE, OVERLAY_ALPHA, Rgb::new(0, 0, 0));
        assert!(OVERLAY_DIM.contrast(dark) > OVERLAY_DIM.contrast(plate));
    }
}
