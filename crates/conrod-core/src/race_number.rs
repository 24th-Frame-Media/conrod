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
fn digit_run(raw: &str) -> String {
    let digits = digits(raw);
    let significant = digits.trim_start_matches('0');
    if significant.is_empty() {
        if digits.is_empty() {
            String::new()
        } else {
            "0".into()
        }
    } else {
        significant.into()
    }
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
    // (`GT3`), not a number.
    let first = token.find(|c: char| c.is_ascii_digit())?;
    let last = token.rfind(|c: char| c.is_ascii_digit())?;
    let (before, after) = (&token[..first], &token[last + 1..]);
    if before.len() > 1 || after.len() > 1 || !before.chars().all(|c| c.is_ascii_alphabetic()) {
        return None;
    }
    Some(token)
}

/// Comparison key: the class letters kept, the digit run with its leading zeros
/// dropped, and the letters that follow the digits kept in place.
///
/// `C0151` and `c151` share the key `C151`; `0151` keys as `151`.
pub fn key(raw: &str) -> String {
    let token = compact(raw);
    if token.is_empty() {
        return String::new();
    }
    let digits = digit_run(&token);
    if digits.is_empty() {
        return token;
    }
    let first = token.find(|c: char| c.is_ascii_digit());
    let last = token.rfind(|c: char| c.is_ascii_digit());
    match (first, last) {
        (Some(a), Some(b)) => {
            format!("{}{}{}", &token[..a], digits, &token[b + 1..])
        }
        _ => token,
    }
}

/// Whether two numbers name the same competitor.
///
/// The digit run decides; the class letter must match when both sides carry one,
/// because `C151` and `A151` are different cars.
pub fn same(a: &str, b: &str) -> bool {
    if key(a) == key(b) {
        return true;
    }
    let (da, db) = (digit_run(a), digit_run(b));
    if da.is_empty() || da != db {
        return false;
    }
    let (la, lb) = (letters(a), letters(b));
    la.is_empty() || lb.is_empty() || la == lb
}

/// A number typed by hand, where a stray word may sit in front of it (`no. 12`,
/// `#4 7a`): the digits are kept, a single class letter flush with them is kept,
/// and a longer run of letters before the number is treated as a label and
/// dropped.
pub fn typed(raw: &str) -> Option<String> {
    let token = compact(raw);
    let first = token.find(|c: char| c.is_ascii_digit())?;
    let prefix = &token[..first];
    let rest = if prefix.len() > 1 { &token[first..] } else { &token[..] };
    normalise(rest, 1, 8).or_else(|| {
        let digits = digits(rest);
        (!digits.is_empty()).then_some(digits)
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
        assert_eq!(normalise("A", 1, 6), None, "a class label alone is not a number");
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
    fn typed_numbers_drop_a_leading_label_but_keep_a_class_letter() {
        assert_eq!(typed("#4 7a").as_deref(), Some("47A"));
        assert_eq!(typed("no. 12").as_deref(), Some("12"));
        assert_eq!(typed("c151").as_deref(), Some("C151"));
        assert_eq!(typed(" 007 ").as_deref(), Some("007"));
        assert_eq!(typed("no number"), None);
    }

    #[test]
    fn keys() {
        assert_eq!(key("C0151"), "C151");
        assert_eq!(key("103F"), "103F");
        assert_eq!(key("0"), "0");
        assert_eq!(key(""), "");
    }
}
