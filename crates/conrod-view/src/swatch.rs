// SPDX-License-Identifier: AGPL-3.0-or-later

//! The little square before a car's colour: what colours a colour word names.
//!
//! The model's words are the source ("white", "Light blue", "black and
//! yellow", "red / white"), not a colour measured from the picture: a
//! measured paint is thrown by glare and shadow, and a white car came out
//! black. Each colour in the words is one part of the square, up to four. A
//! word that names nothing gets a neutral "unknown" square, never black.

/// The most parts a square is split into; the rest are counted in `more`.
pub const MOST_PARTS: usize = 4;

/// A colour square: the parts to paint, left to right.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Swatch {
    pub parts: Vec<[u8; 3]>,
    /// Colours named beyond `MOST_PARTS`, for a "+N".
    pub more: usize,
    /// The words named no colour this table knows: draw the neutral square.
    pub unknown: bool,
    /// The words to show beside the square: every colour, "white / red".
    pub label: String,
}

const BASES: &[(&str, [u8; 3])] = &[
    ("white", [244, 244, 244]),
    ("ivory", [240, 236, 220]),
    ("cream", [246, 238, 208]),
    ("silver", [192, 194, 198]),
    ("grey", [128, 128, 128]),
    ("gray", [128, 128, 128]),
    ("charcoal", [64, 66, 70]),
    ("gunmetal", [72, 82, 92]),
    ("black", [24, 24, 26]),
    ("red", [204, 32, 32]),
    ("maroon", [112, 24, 40]),
    ("burgundy", [112, 24, 40]),
    ("crimson", [190, 24, 50]),
    ("orange", [238, 128, 24]),
    ("yellow", [240, 206, 32]),
    ("gold", [212, 175, 55]),
    ("champagne", [232, 216, 182]),
    ("beige", [224, 204, 164]),
    ("tan", [200, 160, 110]),
    ("khaki", [190, 176, 112]),
    ("bronze", [176, 125, 60]),
    ("copper", [184, 115, 51]),
    ("brown", [110, 70, 40]),
    ("green", [34, 140, 62]),
    ("lime", [150, 214, 40]),
    ("olive", [112, 112, 36]),
    ("racing", [20, 80, 50]),
    ("teal", [24, 128, 128]),
    ("turquoise", [52, 200, 190]),
    ("cyan", [32, 200, 230]),
    ("aqua", [60, 210, 220]),
    ("sky", [140, 196, 236]),
    ("blue", [36, 84, 200]),
    ("royal", [48, 80, 200]),
    ("navy", [20, 34, 98]),
    ("purple", [120, 54, 160]),
    ("violet", [140, 84, 200]),
    ("lavender", [186, 160, 224]),
    ("magenta", [200, 32, 160]),
    ("pink", [240, 132, 172]),
];

/// Words that change a shade: toward white, or toward black.
const LIGHTER: &[&str] = &["light", "pale", "pastel", "soft"];
const DARKER: &[&str] = &["dark", "deep", "midnight"];
/// Words about the finish or the sentence, not the colour.
const FILLER: &[&str] = &[
    "matte",
    "matt",
    "metallic",
    "pearl",
    "pearlescent",
    "satin",
    "gloss",
    "glossy",
    "solid",
    "bright",
    "vivid",
    "colour",
    "color",
    "paint",
    "body",
    "livery",
    "car",
    "the",
    "a",
    "of",
    "two",
    "tone",
    "toned",
    "stripe",
    "stripes",
    "roof",
    "bonnet",
    "hood",
    "accents",
    "accent",
    "mostly",
    "mainly",
    "primarily",
];

/// Pairs that are one colour, not two: "navy blue" is navy.
const PAIRS: &[(&str, &str)] = &[
    ("navy blue", "navy"),
    ("royal blue", "royal"),
    ("sky blue", "sky"),
    ("baby blue", "sky"),
    ("lime green", "lime"),
    ("racing green", "racing"),
    ("british racing green", "racing"),
    ("olive green", "olive"),
    ("forest green", "olive"),
    ("hot pink", "pink"),
    ("rose gold", "copper"),
];

fn base(word: &str) -> Option<[u8; 3]> {
    BASES
        .iter()
        .find(|(name, _)| *name == word)
        .map(|(_, rgb)| *rgb)
}

fn shaded(rgb: [u8; 3], toward: u8, share: f32) -> [u8; 3] {
    let mix = |channel: u8| {
        (f32::from(channel) + (f32::from(toward) - f32::from(channel)) * share).round() as u8
    };
    [mix(rgb[0]), mix(rgb[1]), mix(rgb[2])]
}

/// The words as lower case with one space between them, every separator a
/// comma, so "Light-blue", "red/white" and "red & white" split alike.
fn normalised(words: &str) -> String {
    let mut text = words.to_lowercase().replace(['-', '_'], " ");
    for separator in ['/', '&', '+', ';', '|'] {
        text = text.replace(separator, ",");
    }
    for joiner in [" and ", " with ", " over ", " on ", " / "] {
        text = text.replace(joiner, ",");
    }
    for (pair, one) in PAIRS {
        text = text.replace(pair, one);
    }
    text
}

/// One colour of a comma-separated piece: a shade word then a base, or a
/// base alone.
fn colours_of(piece: &str) -> Vec<(String, [u8; 3])> {
    let mut out = Vec::new();
    let mut shade: Option<(&str, bool)> = None;
    for word in piece.split_whitespace() {
        if LIGHTER.contains(&word) {
            shade = Some((word, true));
        } else if DARKER.contains(&word) {
            shade = Some((word, false));
        } else if let Some(rgb) = base(word) {
            let (name, rgb) = match shade.take() {
                Some((shade, true)) => (format!("{shade} {word}"), shaded(rgb, 255, 0.45)),
                Some((shade, false)) => (format!("{shade} {word}"), shaded(rgb, 0, 0.4)),
                None => (word.to_string(), rgb),
            };
            out.push((name, rgb));
        } else if FILLER.contains(&word) {
            continue;
        }
    }
    out
}

/// The square for a car's colour words.
pub fn swatch_of(words: &str) -> Swatch {
    let words = words.trim();
    if words.is_empty() {
        return Swatch::default();
    }
    let mut found: Vec<(String, [u8; 3])> = Vec::new();
    for piece in normalised(words).split(',') {
        for colour in colours_of(piece) {
            if !found.iter().any(|(name, _)| *name == colour.0) {
                found.push(colour);
            }
        }
    }
    if found.is_empty() {
        return Swatch {
            unknown: true,
            label: words.to_string(),
            ..Swatch::default()
        };
    }
    let label = if found.len() == 1 {
        words.to_string()
    } else {
        found
            .iter()
            .map(|(name, _)| name.as_str())
            .collect::<Vec<_>>()
            .join(" / ")
    };
    let more = found.len().saturating_sub(MOST_PARTS);
    found.truncate(MOST_PARTS);
    Swatch {
        parts: found.into_iter().map(|(_, rgb)| rgb).collect(),
        more,
        unknown: false,
        label,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_is_not_black() {
        let white = swatch_of("white");
        assert_eq!(white.parts.len(), 1);
        assert!(white.parts[0].iter().all(|channel| *channel > 220));
        let black = swatch_of("Black");
        assert!(black.parts[0].iter().all(|channel| *channel < 60));
        assert_ne!(white.parts, black.parts);
    }

    #[test]
    fn every_colour_word_the_models_say_has_a_colour() {
        for word in [
            "white",
            "silver",
            "grey",
            "gray",
            "black",
            "red",
            "blue",
            "dark blue",
            "navy",
            "green",
            "yellow",
            "orange",
            "gold",
            "bronze",
            "brown",
            "beige",
            "purple",
            "pink",
            "maroon",
            "teal",
            "matte black",
            "Light blue",
            "light-blue",
            "METALLIC SILVER",
            "gunmetal",
            "burgundy",
        ] {
            let swatch = swatch_of(word);
            assert_eq!(swatch.parts.len(), 1, "{word} is one colour");
            assert!(!swatch.unknown, "{word} is known");
        }
    }

    #[test]
    fn a_light_or_dark_word_shades_the_colour() {
        let plain = swatch_of("blue").parts[0];
        let light = swatch_of("light blue").parts[0];
        let dark = swatch_of("dark blue").parts[0];
        assert!(
            light.iter().map(|c| u32::from(*c)).sum::<u32>()
                > plain.iter().map(|c| u32::from(*c)).sum::<u32>()
        );
        assert!(
            dark.iter().map(|c| u32::from(*c)).sum::<u32>()
                < plain.iter().map(|c| u32::from(*c)).sum::<u32>()
        );
        assert_eq!(swatch_of("light blue").parts, swatch_of("Light-Blue").parts);
        assert_eq!(swatch_of("navy blue").parts.len(), 1);
    }

    #[test]
    fn a_word_that_names_no_colour_is_the_neutral_square_not_black() {
        for word in ["multicolour", "unknown", "xyzzy", "n/a"] {
            let swatch = swatch_of(word);
            assert!(swatch.unknown, "{word}");
            assert!(swatch.parts.is_empty(), "{word} paints nothing");
        }
        assert_eq!(swatch_of(""), Swatch::default());
    }

    #[test]
    fn several_colours_are_one_part_each() {
        for words in [
            "white, red",
            "white and red",
            "white / red",
            "White & Red",
            "white red",
        ] {
            let swatch = swatch_of(words);
            assert_eq!(swatch.parts.len(), 2, "{words}");
            assert_eq!(swatch.label, "white / red", "{words}");
        }
        let three = swatch_of("red, white and blue");
        assert_eq!(three.parts.len(), 3);
        let many = swatch_of("red, orange, yellow, green, blue, purple");
        assert_eq!(many.parts.len(), MOST_PARTS);
        assert_eq!(many.more, 2);
        assert_eq!(
            swatch_of("white and white").parts.len(),
            1,
            "the same colour twice is one"
        );
    }

    #[test]
    fn a_single_colour_keeps_the_words_the_model_gave() {
        assert_eq!(swatch_of("Red").label, "Red");
        assert_eq!(swatch_of("matte black").label, "matte black");
    }
}
