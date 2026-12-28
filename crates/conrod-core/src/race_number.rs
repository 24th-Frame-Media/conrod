//! Race numbers, which may carry the class letter written with them.
//!
//! A competition number is normally plain digits (`46`, `220`). On some cars and
//! bikes the class letter is painted as part of the same plate, so the number is
//! `C151` or `103F`. The letter belongs to the number as written: it is kept in
//! the stored value, and it is optional when numbers are compared, because an
//! entry list often lists `151` where the car reads `C151`.
//!
//! A token with no digit is never a number (a class label on its own, `A` or
//! `GT3`), and a four-digit number in 1900..=2099 is a year the model misread,
//! not a race number.

/// Uppercase ASCII alphanumerics of `raw`, spaces and punctuation dropped.
fn compact(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphanumeric)
        .flat_map(char::to_uppercase)
        .collect()
}

/// The ASCII digits of `raw`.
pub fn digits(raw: &str) -> String {
    raw.chars().filter(char::is_ascii_digit).collect()
}

/// The ASCII letters of `raw`, uppercased.
pub fn letters(raw: &str) -> String {
    raw.chars()
        .filter(char::is_ascii_alphabetic)
        .flat_map(char::to_uppercase)
        .collect()
}

/// Digits with leading zeros dropped; empty when there are none.
///
/// An all-zero run is kept as written: `0` and `00` are two different
/// competitors on a real grid, and only *leading* zeros are insignificant.
fn digit_run(raw: &str) -> String {
    let digits = digits(raw);
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        digits
    } else {
        significant.into()
    }
}

/// Whether every character from the first digit to the last is a digit.
///
/// A letter inside the number (`1A51`) is not a number: folding it to `151`
/// would name a different competitor.
fn one_digit_run(token: &str) -> bool {
    match (
        token.find(|c: char| c.is_ascii_digit()),
        token.rfind(|c: char| c.is_ascii_digit()),
    ) {
        (Some(first), Some(last)) => token[first..=last].chars().all(|c| c.is_ascii_digit()),
        _ => false,
    }
}

/// A compact token split into the class letters before its digit run, the
/// digits, and the class letters after them. `None` when there is no digit or
/// a letter sits between digits.
fn split(token: &str) -> Option<(&str, &str, &str)> {
    let first = token.find(|c: char| c.is_ascii_digit())?;
    let last = token.rfind(|c: char| c.is_ascii_digit())?;
    if !one_digit_run(token) {
        return None;
    }
    Some((&token[..first], &token[first..=last], &token[last + 1..]))
}

/// A number as it is stored: uppercase alphanumerics only, at least one digit,
/// no bare year, and within `min_len..=max_len` characters.
pub fn normalise(raw: &str, min_len: usize, max_len: usize) -> Option<String> {
    let token = compact(raw);
    if token.is_empty() {
        return None;
    }
    let digits = digits(&token);
    if digits.is_empty() {
        return None;
    }
    if !(min_len..=max_len).contains(&token.len()) {
        return None;
    }
    if let Ok(year) = digits.parse::<u32>() {
        // A windshield date sticker reads as a year; no race number does.
        if (1900..=2099).contains(&year) {
            return None;
        }
    }
    // A class letter is written flush with the number, one on either side at
    // most (`C151`, `103F`). Two or more letters is a class or model label
    // (`GT3`), not a number. A letter *between* digits (`1A51`) is not a
    // number either: it would fold to the same key as `151`.
    let (before, _, after) = split(&token)?;
    if before.len() > 1 || after.len() > 1 || !before.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(token)
}

/// Comparison key: the class letters kept, the digit run with its leading zeros
/// dropped, and the letters that follow the digits kept in place.
///
/// `C0151` and `c151` share the key `C151`; `0151` keys as `151`. An all-zero
/// number keeps its length (`0` and `00` never share a key), and a token with a
/// letter inside its digits keeps that letter (`1A51` does not key as `151`).
pub fn key(raw: &str) -> String {
    let token = compact(raw);
    let Some((before, digits, after)) = split(&token) else {
        return token;
    };
    format!("{before}{}{after}", digit_run(digits))
}

/// Whether two numbers name the same competitor.
///
/// The digit run decides; the class letter must agree when both sides carry
/// one, and it must be on the same side: `C151` and `151C` are different
/// entries. A number with no class letter (`151`) matches either, because an
/// entry list often omits it -- but only up to one letter on either side of
/// the digits, as [`normalise`] allows. More than that is a class or model
/// label (`GT3`, `RS3`), never the letterless car with the same
/// digits; identical labels still match each other exactly.
pub fn same(a: &str, b: &str) -> bool {
    let (ta, tb) = (compact(a), compact(b));
    if ta.is_empty() || tb.is_empty() {
        return false;
    }
    let (Some((pa, da, sa)), Some((pb, db, sb))) = (split(&ta), split(&tb)) else {
        // A class label alone (`A`) matches itself; a token split by a letter
        // inside its digits names no car at all.
        return digits(&ta).is_empty() && digits(&tb).is_empty() && ta == tb;
    };
    if digit_run(da) != digit_run(db) {
        return false;
    }
    let letterless = |before: &str, after: &str| before.is_empty() && after.is_empty();
    if letterless(pa, sa) || letterless(pb, sb) {
        return pa.len() <= 1 && sa.len() <= 1 && pb.len() <= 1 && sb.len() <= 1;
    }
    pa == pb && sa == sb
}

/// A number typed by hand, where a stray word may sit in front of it (`no. 12`,
/// `#4 7a`): the digits are kept, a single class letter flush with them is kept,
/// and a longer run of letters before the number is treated as a label and
/// dropped.
pub fn typed(raw: &str) -> Option<String> {
    let token = compact(raw);
    let first = token.find(|c: char| c.is_ascii_digit())?;
    let prefix = &token[..first];
    let rest = if prefix.len() > 1 {
        &token[first..]
    } else {
        &token[..]
    };
    normalise(rest, 1, 8).or_else(|| {
        let digits = digits(rest);
        // A letter *inside* the number is not a label to drop: `1A51` would
        // otherwise become `151`, which names a different car.
        (one_digit_run(rest) && !digits.is_empty()).then_some(digits)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_a_class_letter() {
        assert_eq!(normalise("C151", 1, 6).as_deref(), Some("C151"));
        assert_eq!(normalise("103f", 1, 6).as_deref(), Some("103F"));
        assert_eq!(normalise("c 151", 1, 6).as_deref(), Some("C151"));
    }

    #[test]
    fn plain_numbers_still_work() {
        assert_eq!(normalise("46", 1, 4).as_deref(), Some("46"));
        assert_eq!(normalise(" 007 ", 1, 4).as_deref(), Some("007"));
        assert_eq!(normalise("46", 1, 1), None);
    }

    #[test]
    fn refuses_non_numbers() {
        assert_eq!(
            normalise("A", 1, 6),
            None,
            "a class label alone is not a number"
        );
        assert_eq!(normalise("GT3", 1, 6), None);
        assert_eq!(normalise("1998", 1, 6), None, "a year is not a race number");
        assert_eq!(normalise("", 1, 6), None);
    }

    #[test]
    fn comparison_ignores_leading_zeros_and_a_missing_class_letter() {
        assert!(same("0151", "151"));
        assert!(same("C151", "151"));
        assert!(same("151F", "151"));
        assert!(same("C0151", "c151"));
        assert!(!same("C151", "A151"));
        assert!(!same("151", "152"));
        assert!(!same("A", "B"));
    }

    #[test]
    fn a_multi_letter_label_is_not_the_letterless_car_with_the_same_digits() {
        // Class/model labels are not race numbers (see `normalise`), so they
        // must not fuzzy-match a plain entry by digits alone (#46).
        for label in ["GT3", "RS3", "3GT"] {
            let plain = digits(label);
            assert!(!same(label, &plain), "{label} vs {plain}");
            assert!(!same(&plain, label), "{plain} vs {label}");
        }
        // Identical labels still match, and one class letter is still
        // optional on either side.
        assert!(same("GT3", "GT3"));
        assert!(same("C151", "151"));
        assert!(same("151", "151C"));
    }

    #[test]
    fn typed_numbers_drop_a_leading_label_but_keep_a_class_letter() {
        assert_eq!(typed("#4 7a").as_deref(), Some("47A"));
        assert_eq!(typed("no. 12").as_deref(), Some("12"));
        assert_eq!(typed("c151").as_deref(), Some("C151"));
        assert_eq!(typed(" 007 ").as_deref(), Some("007"));
        assert_eq!(typed("no number"), None);
        // Hand-entered garbage inside the digits is not a number either.
        assert_eq!(typed("1A51"), None);
    }

    #[test]
    fn a_letter_inside_the_digits_is_not_a_number() {
        assert_eq!(normalise("1A51", 1, 6), None);
        assert_eq!(normalise("C1A51", 1, 6), None);
        assert_eq!(normalise("10A51", 1, 6), None);
        assert_eq!(typed("1A51"), None);
        assert!(!same("1A51", "151"));
        assert!(!same("1A51", "A151"));
        // A letter flush with either end is still fine.
        assert_eq!(normalise("C151", 1, 6).as_deref(), Some("C151"));
    }

    #[test]
    fn a_prefix_and_a_suffix_class_letter_are_different() {
        assert!(!same("C151", "151C"));
        assert!(same("151C", "151C"));
        assert!(same("C151", "C151"));
        assert!(same("C151", "151"), "a missing letter still matches");
        assert!(same("151C", "151"), "a missing letter still matches");
        assert!(!same("C151", "151F"));
    }

    #[test]
    fn an_all_zero_number_keeps_its_length() {
        assert_ne!(key("00"), key("0"));
        assert_eq!(key("00"), "00");
        assert_eq!(key("000"), "000");
        assert!(!same("00", "0"));
        assert!(!same("0", "00"));
        // Leading zeros are still dropped when a significant digit follows.
        assert_eq!(key("088"), "88");
        assert!(same("088", "88"));
        assert!(same("C088", "c88"));
    }

    #[test]
    fn keys() {
        assert_eq!(key("C0151"), "C151");
        assert_eq!(key("103F"), "103F");
        assert_eq!(key("0"), "0");
        assert_eq!(key(""), "");
        // A letter inside the digits is kept, so it cannot collide with `151`.
        assert_eq!(key("1A51"), "1A51");
    }
}
