//! Translation and locale runtime, English source text as the key.
//!
//! This is the pure half of `frontend/src/lib/i18n.mjs`: the catalogue, the
//! lookup and plural rules, and the locale-aware number and duration words.
//! The browser half (localStorage, `navigator`, `document.lang`, lazy
//! `import()` of the locale JSON files) stays out: the Slint host supplies the
//! system language and stores the choice itself, and the plan keeps English
//! only for now (docs/plans/slint-port.md, Addendum 2026-12-08).
//!
//! Gettext style: the English text is the key, so a missing key, a missing
//! plural category or no catalogue at all returns the English text, never a
//! blank and never the key id.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// One language in the future list, in the picker's order. [`spoken`] decides
/// what the picker offers today: English, plus any language with a catalogue
/// loaded. No catalogue is loaded in production yet, so English only.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locale {
    pub code: &'static str,
    pub name: &'static str,
}

pub const LOCALES: [Locale; 8] = [
    Locale {
        code: "en",
        name: "English",
    },
    Locale {
        code: "es",
        name: "Español",
    },
    Locale {
        code: "de",
        name: "Deutsch",
    },
    Locale {
        code: "fr",
        name: "Français",
    },
    Locale {
        code: "ja",
        name: "日本語",
    },
    Locale {
        code: "pt-BR",
        name: "Português (Brasil)",
    },
    Locale {
        code: "zh-Hans",
        name: "简体中文",
    },
    Locale {
        code: "tr",
        name: "Türkçe",
    },
];

pub const LOCALE_CODES: [&str; 8] = ["en", "es", "de", "fr", "ja", "pt-BR", "zh-Hans", "tr"];
pub const AUTO: &str = "auto";
/// The storage key the Slint host persists the choice under; kept for parity.
pub const STORAGE_KEY: &str = "conrod.locale";

/// One catalogue value: a plain string, or the CLDR plural categories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CatalogValue {
    Single(String),
    Plural(BTreeMap<String, String>),
}

impl CatalogValue {
    fn as_single(&self) -> Option<&str> {
        match self {
            CatalogValue::Single(text) => Some(text),
            CatalogValue::Plural(_) => None,
        }
    }
}

pub type Catalog = HashMap<String, CatalogValue>;

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

struct State {
    cache: HashMap<String, Catalog>,
    choice: String,
    locale: String,
}

impl Default for State {
    fn default() -> Self {
        State {
            cache: HashMap::new(),
            choice: AUTO.to_string(),
            locale: "en".to_string(),
        }
    }
}

/// The languages Conrod has words in: English, and those with a catalogue.
pub fn spoken() -> Vec<Locale> {
    STATE.with(|state| {
        let state = state.borrow();
        LOCALES
            .into_iter()
            .filter(|locale| locale.code == "en" || state.cache.contains_key(locale.code))
            .collect()
    })
}

/// Whether a catalogue is loaded for `code`, or it is English itself. Only
/// spoken languages may be picked or auto-detected; the rest stay English until
/// a catalogue ships.
fn is_spoken(code: &str) -> bool {
    code == "en" || STATE.with(|state| state.borrow().cache.contains_key(code))
}

/// Map a browser language tag to one of our locales. Anything unknown, and any
/// language with no catalogue loaded, is English.
pub fn normalize_locale(tag: &str) -> &'static str {
    let raw = tag.trim().to_lowercase().replace('_', "-");
    if raw.is_empty() {
        return "en";
    }
    let candidate = if raw == "pt-br" || raw.starts_with("pt") {
        "pt-BR"
    } else {
        let mut found = "en";
        for (prefix, code) in [
            ("zh", "zh-Hans"),
            ("es", "es"),
            ("de", "de"),
            ("fr", "fr"),
            ("ja", "ja"),
            ("tr", "tr"),
        ] {
            if raw.starts_with(prefix) {
                found = code;
                break;
            }
        }
        found
    };
    if is_spoken(candidate) {
        candidate
    } else {
        "en"
    }
}

/// The system language, as one of our locales. The host supplies the tag.
pub fn detect_locale(system_tag: Option<&str>) -> &'static str {
    normalize_locale(system_tag.unwrap_or("en"))
}

/// The locale in use, resolved: always one of [`LOCALE_CODES`].
pub fn get_locale() -> String {
    STATE.with(|state| state.borrow().locale.clone())
}

/// What the user chose: a locale code, or `auto` to follow the system language.
pub fn get_locale_choice() -> String {
    STATE.with(|state| state.borrow().choice.clone())
}

/// Switch language. `code` is a locale code or `auto`. A language with no
/// catalogue loaded is refused and English is used, so the picker can never
/// promise words the app does not have. Catalogues are already in memory (or
/// English has none), so the switch is immediate; the host does the storing
/// and the DOM announcement.
pub fn set_locale(code: &str) -> String {
    let next = if code == AUTO {
        AUTO.to_string()
    } else if is_spoken(code) {
        code.to_string()
    } else {
        "en".to_string()
    };
    let resolved = if next == AUTO {
        detect_locale(None).to_string()
    } else {
        next.clone()
    };
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.choice = next;
        state.locale = resolved.clone();
    });
    resolved
}

/// Fill `{name}` placeholders from `vars`. Missing values stay visible, never blank.
pub fn interpolate(text: &str, vars: Option<&[(&str, String)]>) -> String {
    let Some(vars) = vars else {
        return text.to_string();
    };
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        out.push_str(&rest[..open]);
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            out.push_str(&rest[open..]);
            return out;
        };
        let name = &after[..close];
        let valid = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_');
        if let Some((_, value)) = valid
            .then(|| vars.iter().find(|(key, _)| *key == name))
            .flatten()
        {
            out.push_str(value);
        } else {
            out.push('{');
            out.push_str(name);
            out.push('}');
        }
        rest = &after[close + 1..];
    }
    out.push_str(rest);
    out
}

fn catalog() -> Catalog {
    STATE.with(|state| {
        let state = state.borrow();
        state.cache.get(&state.locale).cloned().unwrap_or_default()
    })
}

/// Catalogue key for a `t()` call: optional context, then the English text.
pub fn key_for(text: &str, context: Option<&str>) -> String {
    match context {
        Some(context) => format!("{context}|{text}"),
        None => text.to_string(),
    }
}

/// Catalogue key for a `tn()` call.
pub fn plural_key_for(one: &str, other: &str, context: Option<&str>) -> String {
    match context {
        Some(context) => format!("{context}|{one}|{other}"),
        None => format!("{one}|{other}"),
    }
}

/// Mark English `text` for translation: a no-op at runtime.
pub fn tx(text: &str) -> &str {
    text
}

/// Translate English `text`, filling `{name}` placeholders.
pub fn t(text: &str, vars: Option<&[(&str, String)]>, context: Option<&str>) -> String {
    let key = key_for(text, context);
    let value = catalog()
        .get(&key)
        .and_then(CatalogValue::as_single)
        .map(str::to_string);
    interpolate(value.as_deref().unwrap_or(text), vars)
}

/// Pick a plural form and translate it. English uses one/other; a catalogue
/// carries the CLDR categories it needs.
pub fn tn(
    one: &str,
    other: &str,
    n: f64,
    vars: Option<&[(&str, String)]>,
    context: Option<&str>,
) -> String {
    let key = plural_key_for(one, other, context);
    let value = catalog().get(&key).cloned();
    let text = match value {
        Some(CatalogValue::Plural(forms)) => {
            let category = if n == 1.0 { "one" } else { "other" };
            forms
                .get(category)
                .or_else(|| forms.get("other"))
                .cloned()
                .unwrap_or_else(|| if n == 1.0 { one } else { other }.to_string())
        }
        _ => if n == 1.0 { one } else { other }.to_string(),
    };
    interpolate(&text, vars)
}

/// Locale-aware number for display. English keeps en-GB grouping.
pub fn fmt_number(n: f64) -> String {
    if !n.is_finite() {
        return n.to_string();
    }
    let negative = n < 0.0;
    let value = n.abs();
    let rounded = (value * 1000.0).round() / 1000.0;
    let whole = rounded.trunc() as u64;
    let mut text = group_digits(whole);
    let fraction = rounded - rounded.trunc();
    if fraction > 0.0 {
        let mut tail = format!("{fraction:.3}");
        while tail.ends_with('0') {
            tail.pop();
        }
        if tail.ends_with('.') {
            tail.pop();
        }
        text.push_str(&tail[1..]);
    }
    if negative && rounded != 0.0 {
        text.insert(0, '-');
    }
    text
}

fn group_digits(value: u64) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

pub(crate) const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

/// The month words `Intl.DateTimeFormat` (en-GB) gives `fmt_date`: September
/// is "Sept" there, where the shot formatters' own lists keep "Sep"
/// (`frontend/src/lib/shot.mjs`).
const MONTHS_INTL: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sept", "Oct", "Nov", "Dec",
];

/// A short date in the fixed English words the app has always shown.
pub fn fmt_date(value_ms: f64) -> String {
    match utc_parts(value_ms / 1000.0) {
        Some((year, month, day, _, _, _)) => {
            format!("{day} {} {year}", MONTHS_INTL[(month - 1) as usize])
        }
        None => String::new(),
    }
}

/// A locale-aware list: "cars and bikes".
pub fn list_format(items: &[String]) -> String {
    let list: Vec<&str> = items
        .iter()
        .map(String::as_str)
        .filter(|item| !item.is_empty())
        .collect();
    match list.as_slice() {
        [] => String::new(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// Locale-aware short duration: "45 s", "2 min", "1.5 h".
pub fn fmt_duration(seconds: f64) -> String {
    let s = seconds.max(0.0);
    if s < 90.0 {
        return format!("{} s", fmt_number(s.ceil()));
    }
    if s < 5400.0 {
        return format!("{} min", fmt_number((s / 60.0).ceil()));
    }
    format!("{} h", fmt_number((s / 3600.0 * 10.0).round() / 10.0))
}

/// UTC calendar parts of an epoch-seconds value, or `None` when it is not a
/// usable instant. EXIF time is a wall clock, so every reader stays in UTC.
pub(crate) fn utc_parts(seconds: f64) -> Option<(i64, u32, u32, u32, u32, u32)> {
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    let whole = seconds.floor() as i64;
    let days = whole.div_euclid(86_400);
    let rest = whole.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    Some((
        year,
        month,
        day,
        (rest / 3600) as u32,
        ((rest % 3600) / 60) as u32,
        (rest % 60) as u32,
    ))
}

/// Howard Hinnant's days-to-civil algorithm.
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let year = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    (year + i64::from(month <= 2), month as u32, day as u32)
}

/// The `{name}` placeholders a plain string carries.
pub fn placeholders(text: &str) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = text;
    while let Some(open) = rest.find('{') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('}') else {
            break;
        };
        let name = &after[..close];
        if !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            found.insert(name.to_string());
        }
        rest = &after[close + 1..];
    }
    found
}

/// Every placeholder a catalogue value carries, across plural categories.
pub fn value_placeholders(value: &CatalogValue) -> BTreeSet<String> {
    match value {
        CatalogValue::Single(text) => placeholders(text),
        CatalogValue::Plural(forms) => forms.values().flat_map(|text| placeholders(text)).collect(),
    }
}

/// What `check_catalog` found: placeholder drift, missing and extra keys.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CatalogCheck {
    pub placeholder_mismatch: Vec<String>,
    pub missing: Vec<String>,
    pub extra: Vec<String>,
    pub translated: usize,
    pub empty: bool,
}

/// Compare a translation catalogue with its English source.
pub fn check_catalog(source: &Catalog, target: &Catalog) -> CatalogCheck {
    if target.is_empty() {
        return CatalogCheck {
            empty: true,
            ..CatalogCheck::default()
        };
    }
    let mut mismatch = Vec::new();
    for (key, source_value) in source {
        if let Some(target_value) = target.get(key) {
            if value_placeholders(source_value) != value_placeholders(target_value) {
                mismatch.push(key.clone());
            }
        }
    }
    let mut missing: Vec<String> = source
        .keys()
        .filter(|key| !target.contains_key(*key))
        .cloned()
        .collect();
    let mut extra: Vec<String> = target
        .keys()
        .filter(|key| !source.contains_key(*key))
        .cloned()
        .collect();
    missing.sort();
    extra.sort();
    mismatch.sort();
    CatalogCheck {
        placeholder_mismatch: mismatch,
        missing,
        extra,
        translated: target.len(),
        empty: target.is_empty(),
    }
}

/// Test seam: replace a catalogue without touching the network.
pub fn __set_catalog_for_tests(code: &str, catalog_value: Catalog) {
    STATE.with(|state| {
        state
            .borrow_mut()
            .cache
            .insert(code.to_string(), catalog_value);
    });
}

/// Test seam: English, no catalogue, `auto`.
pub fn __reset_for_tests() {
    STATE.with(|state| {
        let mut state = state.borrow_mut();
        state.cache.clear();
        state.choice = AUTO.to_string();
        state.locale = "en".to_string();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog(entries: &[(&str, CatalogValue)]) -> Catalog {
        entries
            .iter()
            .map(|(key, value)| ((*key).to_string(), value.clone()))
            .collect()
    }

    fn single(text: &str) -> CatalogValue {
        CatalogValue::Single(text.to_string())
    }

    fn plural(one: &str, other: &str) -> CatalogValue {
        CatalogValue::Plural(BTreeMap::from([
            ("one".to_string(), one.to_string()),
            ("other".to_string(), other.to_string()),
        ]))
    }

    #[test]
    fn english_is_the_source_t_returns_the_text_unchanged() {
        __reset_for_tests();
        assert_eq!(t("Settings", None, None), "Settings");
        assert_eq!(t("Reading photos", None, None), "Reading photos");
    }

    #[test]
    fn tx_marks_a_data_table_source_and_returns_it_unchanged() {
        __reset_for_tests();
        assert_eq!(tx("Newest first"), "Newest first");
        assert_eq!(t(tx("Newest first"), None, None), "Newest first");
    }

    #[test]
    fn placeholders_fill_from_vars_and_a_missing_value_stays_visible() {
        __reset_for_tests();
        let vars = [("done", "40".to_string()), ("total", "120".to_string())];
        assert_eq!(
            t("Reading photos {done} of {total}", Some(&vars), None),
            "Reading photos 40 of 120"
        );
        let partial = [("done", "40".to_string())];
        assert_eq!(
            t("Reading photos {done} of {total}", Some(&partial), None),
            "Reading photos 40 of {total}"
        );
    }

    #[test]
    fn a_context_picks_a_different_english_word_without_changing_the_source_text() {
        __reset_for_tests();
        __set_catalog_for_tests(
            "en",
            catalog(&[("button|Stop", single("STOP")), ("Stop", single("STOPPED"))]),
        );
        assert_eq!(t("Stop", None, Some("button")), "STOP");
        assert_eq!(t("Stop", None, None), "STOPPED");
        __reset_for_tests();
    }

    #[test]
    fn tn_uses_one_other_in_english_and_named_categories_elsewhere() {
        __reset_for_tests();
        assert_eq!(
            tn(
                "1 photo",
                "{n} photos",
                1.0,
                Some(&[("n", "1".to_string())]),
                None
            ),
            "1 photo"
        );
        assert_eq!(
            tn(
                "1 photo",
                "{n} photos",
                0.0,
                Some(&[("n", "0".to_string())]),
                None
            ),
            "0 photos"
        );
        __set_catalog_for_tests(
            "en",
            catalog(&[("1 photo|{n} photos", plural("1 foto", "{n} fotos"))]),
        );
        assert_eq!(
            tn(
                "1 photo",
                "{n} photos",
                1.0,
                Some(&[("n", "1".to_string())]),
                None
            ),
            "1 foto"
        );
        assert_eq!(
            tn(
                "1 photo",
                "{n} photos",
                3.0,
                Some(&[("n", "3".to_string())]),
                None
            ),
            "3 fotos"
        );
        __reset_for_tests();
    }

    #[test]
    fn a_missing_plural_category_falls_back_to_other_then_to_english() {
        __reset_for_tests();
        __set_catalog_for_tests(
            "en",
            catalog(&[(
                "1 photo|{n} photos",
                CatalogValue::Plural(BTreeMap::from([("one".to_string(), "1 Bild".to_string())])),
            )]),
        );
        assert_eq!(
            tn(
                "1 photo",
                "{n} photos",
                2.0,
                Some(&[("n", "2".to_string())]),
                None
            ),
            "2 photos"
        );
        __reset_for_tests();
    }

    #[test]
    fn an_unknown_key_or_empty_catalog_never_yields_a_blank_or_the_key_id() {
        __reset_for_tests();
        assert_eq!(t("Not in any catalog", None, None), "Not in any catalog");
        __set_catalog_for_tests("en", Catalog::new());
        assert_eq!(t("All photos read", None, None), "All photos read");
    }

    #[test]
    fn locale_detection_falls_back_to_english_until_a_catalogue_is_loaded() {
        __reset_for_tests();
        assert_eq!(normalize_locale("en-GB"), "en");
        assert_eq!(normalize_locale("pt-PT"), "en");
        assert_eq!(normalize_locale("zh-CN"), "en");
        assert_eq!(normalize_locale("zh-Hant"), "en");
        assert_eq!(normalize_locale("de-AT"), "en");
        assert_eq!(normalize_locale("ja"), "en");
        assert_eq!(normalize_locale("xx-YY"), "en");
        assert_eq!(normalize_locale(""), "en");
        assert_eq!(detect_locale(Some("es-MX")), "en");
        // With a catalogue loaded, detection maps the language family.
        __set_catalog_for_tests("de", Catalog::new());
        __set_catalog_for_tests("pt-BR", Catalog::new());
        __set_catalog_for_tests("zh-Hans", Catalog::new());
        assert_eq!(normalize_locale("de-AT"), "de");
        assert_eq!(normalize_locale("pt-PT"), "pt-BR");
        assert_eq!(normalize_locale("zh-CN"), "zh-Hans");
        assert_eq!(normalize_locale("zh-Hant"), "zh-Hans");
        assert_eq!(detect_locale(Some("de-DE")), "de");
        __reset_for_tests();
    }

    #[test]
    fn locales_list_is_future_plumbing_and_only_english_is_spoken() {
        // The eight names stay listed for when catalogues ship. Until one is
        // loaded, the picker offers English only and other choices are refused.
        assert_eq!(
            LOCALES.map(|locale| locale.name),
            [
                "English",
                "Español",
                "Deutsch",
                "Français",
                "日本語",
                "Português (Brasil)",
                "简体中文",
                "Türkçe",
            ]
        );
        assert_eq!(LOCALE_CODES.len(), 8);
        assert_eq!(AUTO, "auto");
        __reset_for_tests();
        assert_eq!(spoken(), vec![LOCALES[0]]);
        assert_eq!(set_locale("de"), "en");
        assert_eq!(get_locale_choice(), "en");
        assert_eq!(get_locale(), "en");
        set_locale("en");
        assert_eq!(get_locale_choice(), "en");
        assert_eq!(get_locale(), "en");
        __reset_for_tests();
    }

    #[test]
    fn numbers_and_durations_follow_the_locale_and_english_grouping_stays_the_same() {
        assert_eq!(fmt_number(2356.0), "2,356");
        assert_eq!(fmt_duration(45.0), "45 s");
        assert_eq!(fmt_duration(120.0), "2 min");
        assert_eq!(fmt_duration(7200.0), "2 h");
    }

    #[test]
    fn placeholders_read_from_strings_and_from_every_plural_category() {
        assert_eq!(
            placeholders("{done} of {total}")
                .into_iter()
                .collect::<Vec<_>>(),
            ["done", "total"]
        );
        assert_eq!(
            value_placeholders(&plural("{n} photo", "{n} photos"))
                .into_iter()
                .collect::<Vec<_>>(),
            ["n"]
        );
    }

    #[test]
    fn check_catalog_reports_a_missing_placeholder_and_extra_keys() {
        let source = catalog(&[(
            "Reading {done} of {total}",
            single("Reading {done} of {total}"),
        )]);
        let target = catalog(&[
            ("Reading {done} of {total}", single("Lesen {done}")),
            ("Other", single("x")),
        ]);
        let result = check_catalog(&source, &target);
        assert_eq!(result.placeholder_mismatch.len(), 1);
        assert_eq!(result.extra, ["Other"]);
    }

    #[test]
    fn empty_catalogs_are_reported_as_not_translated_not_as_broken() {
        let source = catalog(&[("One", single("One"))]);
        let result = check_catalog(&source, &Catalog::new());
        assert!(result.empty);
        assert!(result.missing.is_empty());
    }
}
