//! Search normalization. Display text is never modified; folding is used only
//! to build and query the separate search index.

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

pub const NORMALIZER_VERSION: &str = "4eve-fold/1";

fn special(c: char, out: &mut String) -> bool {
    let mapped = match c {
        'ł' => "l",
        'đ' => "d",
        'ø' => "o",
        'æ' => "ae",
        'œ' => "oe",
        'ı' => "i",
        'þ' => "th",
        'ð' => "d",
        'ħ' => "h",
        'ŧ' => "t",
        _ => return false,
    };
    out.push_str(mapped);
    true
}

/// Fold text for matching: compatibility decomposition, combining marks removed,
/// Unicode case folding, a few letter mappings, punctuation to spaces, spaces collapsed.
/// `Târgu Jiu`, `Targu Jiu`, `Țară`/`Ţară` (comma or cedilla) and decomposed
/// sequences all fold to the same key.
pub fn fold(text: &str) -> String {
    let lowered = caseless::default_case_fold_str(text);
    let mut stripped = String::with_capacity(lowered.len());
    for c in lowered.nfkd() {
        if is_combining_mark(c) {
            continue;
        }
        if !special(c, &mut stripped) {
            stripped.push(c);
        }
    }
    let mut out = String::with_capacity(stripped.len());
    let mut pending_space = false;
    for c in stripped.chars() {
        if c.is_alphanumeric() {
            if pending_space && !out.is_empty() {
                out.push(' ');
            }
            pending_space = false;
            out.push(c);
        } else {
            pending_space = true;
        }
    }
    out
}

pub fn tokens(text: &str) -> Vec<String> {
    fold(text).split(' ').filter(|t| !t.is_empty()).map(str::to_owned).collect()
}

/// Normalize an ISBN to 13 digits when it is a valid ISBN-10 or ISBN-13.
pub fn normalize_isbn(value: &str) -> Option<String> {
    let compact: String = value.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_ascii_uppercase();
    let compact = compact.strip_prefix("ISBN").unwrap_or(&compact).to_owned();
    match compact.len() {
        13 if compact.bytes().all(|b| b.is_ascii_digit()) => {
            let sum: u32 = compact.bytes().enumerate().map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 }).sum();
            (sum % 10 == 0).then_some(compact)
        }
        10 => {
            let bytes = compact.as_bytes();
            if !bytes[..9].iter().all(u8::is_ascii_digit) || !(bytes[9].is_ascii_digit() || bytes[9] == b'X') {
                return None;
            }
            let sum: u32 = bytes.iter().enumerate().map(|(i, &b)| (10 - i as u32) * if b == b'X' { 10 } else { u32::from(b - b'0') }).sum();
            if sum % 11 != 0 {
                return None;
            }
            let core = format!("978{}", &compact[..9]);
            let s: u32 = core.bytes().enumerate().map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 }).sum();
            Some(format!("{core}{}", (10 - s % 10) % 10))
        }
        _ => None,
    }
}

/// Normalized key for exact identifier lookup.
pub fn identifier_key(scheme: &str, value: &str) -> String {
    match scheme.to_ascii_lowercase().as_str() {
        "isbn" => normalize_isbn(value).map_or_else(|| format!("isbn:{}", fold(value).replace(' ', "")), |n| format!("isbn:{n}")),
        "doi" => format!("doi:{}", value.trim().trim_start_matches("https://doi.org/").to_lowercase()),
        other => format!("{other}:{}", fold(value).replace(' ', "")),
    }
}

/// Candidate identifier keys for a free-text query term.
pub fn query_identifier_keys(term: &str) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(isbn) = normalize_isbn(term) {
        keys.push(format!("isbn:{isbn}"));
    }
    if term.starts_with("10.") && term.contains('/') {
        keys.push(format!("doi:{}", term.to_lowercase()));
    }
    keys
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn diacritics_and_romanian_variants_fold_together() {
        assert_eq!(fold("Târgu Jiu"), "targu jiu");
        assert_eq!(fold("Targu-Jiu"), "targu jiu");
        assert_eq!(fold("Țară"), fold("Ţară"), "comma below and cedilla");
        assert_eq!(fold("ȘCOALĂ"), fold("şcoală"));
        assert_eq!(fold("a\u{0306}"), fold("ă"), "combining sequence");
        assert_eq!(fold("Straße"), "strasse");
        assert_eq!(fold("ﬁre"), "fire", "ligature");
        assert_eq!(fold("Ἀλφάβητο and Alphabet"), "αλφαβητο and alphabet", "mixed script");
        assert_eq!(fold("  Łódź!!  "), "lodz");
    }

    #[test]
    fn isbn_forms() {
        assert_eq!(normalize_isbn("0-306-40615-2").as_deref(), Some("9780306406157"));
        assert_eq!(normalize_isbn("978-0-306-40615-7").as_deref(), Some("9780306406157"));
        assert_eq!(normalize_isbn("978-0-306-40615-8"), None);
        assert_eq!(identifier_key("ISBN", "0306406152"), "isbn:9780306406157");
    }
}
