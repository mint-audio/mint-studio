//! Small helpers: ids, timestamps, text folding, key notation and FTS query building.

use crate::error::{err, invalid, ErrorCode, Result};
use crate::types::{Key, Mode};
use chrono::{DateTime, Local, NaiveDate, SecondsFormat, TimeZone, Utc};
use unicode_normalization::char::is_combining_mark;
use unicode_normalization::UnicodeNormalization;

pub(crate) fn new_uid() -> String {
    ulid::Ulid::new().to_string()
}

/// A uid in the schemas' ULID shape (Crockford base32, upper case, 26 characters).
pub(crate) fn is_uid(s: &str) -> bool {
    s.len() == 26 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'A'..=b'H' | b'J' | b'K' | b'M' | b'N' | b'P'..=b'T' | b'V'..=b'Z'))
}

pub(crate) fn check_uid(s: &str, what: &str) -> Result<()> {
    if is_uid(s) {
        Ok(())
    } else {
        invalid(format!("{what} {s:?} is not a ULID"))
    }
}

pub(crate) fn is_content_hash(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(crate) fn is_plugin_id(s: &str) -> bool {
    let mut parts = s.split('.');
    let valid = |p: &str| !p.is_empty() && p.bytes().all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'-'));
    let first = parts.next().is_some_and(valid);
    let mut rest = 0;
    for p in parts {
        if !valid(p) {
            return false;
        }
        rest += 1;
    }
    first && rest >= 1
}

pub(crate) fn now_ms() -> i64 {
    Utc::now().timestamp_millis()
}

pub(crate) fn ms_to_rfc3339(ms: i64) -> String {
    Utc.timestamp_millis_opt(ms).single().unwrap_or_default().to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

pub(crate) fn parse_rfc3339(s: &str, what: &str) -> Result<i64> {
    DateTime::parse_from_rfc3339(s).map(|d| d.timestamp_millis()).or_else(|_| invalid(format!("{what} {s:?} is not an RFC 3339 date-time")))
}

/// Local midnight of a `YYYY-MM-DD` date, as epoch milliseconds.
pub(crate) fn local_midnight_ms(date: &str) -> Result<i64> {
    let day = NaiveDate::parse_from_str(date, "%Y-%m-%d").or_else(|_| err(ErrorCode::InvalidRule, format!("{date:?} is not a date")))?;
    let midnight = day.and_hms_opt(0, 0, 0).unwrap_or_default();
    match Local.from_local_datetime(&midnight).earliest() {
        Some(t) => Ok(t.timestamp_millis()),
        None => Ok(midnight.and_utc().timestamp_millis()),
    }
}

/// Lower case with diacritics removed: what text rules and sorting compare.
pub(crate) fn fold(s: &str) -> String {
    s.nfd().filter(|c| !is_combining_mark(*c)).collect::<String>().to_lowercase()
}

pub(crate) fn fold_opt(s: Option<&str>) -> Option<String> {
    s.filter(|s| !s.is_empty()).map(fold)
}

/// Cut a string to at most `max` characters.
pub(crate) fn clip_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// Camelot number (1-12) and letter (`A` minor, `B` major) of a key.
pub fn camelot(key: Key) -> (u8, char) {
    let tonic = u32::from(key.tonic % 12);
    match key.mode {
        Mode::Major => ((((7 * tonic) % 12 + 7) % 12 + 1) as u8, 'B'),
        Mode::Minor => ((((7 * ((tonic + 3) % 12)) % 12 + 7) % 12 + 1) as u8, 'A'),
    }
}

pub fn camelot_string(key: Key) -> String {
    let (n, l) = camelot(key);
    format!("{n}{l}")
}

/// Sort code of a key: Camelot number, then A before B.
pub(crate) fn camelot_code(key: Key) -> i64 {
    let (n, l) = camelot(key);
    i64::from(n - 1) * 2 + if l == 'A' { 0 } else { 1 }
}

pub(crate) fn key_from_code(code: i64) -> Option<Key> {
    (0..12u8).flat_map(|tonic| [Key { tonic, mode: Mode::Major }, Key { tonic, mode: Mode::Minor }]).find(|k| camelot_code(*k) == code)
}

/// Codes compatible with a key: itself, Camelot ±1 in the same letter, same number other letter.
pub(crate) fn compatible_codes(key: Key) -> [i64; 4] {
    let (n, l) = camelot(key);
    let letter = if l == 'A' { 0 } else { 1 };
    let code = |n: u8, letter: i64| i64::from(n - 1) * 2 + letter;
    let up = if n == 12 { 1 } else { n + 1 };
    let down = if n == 1 { 12 } else { n - 1 };
    [code(n, letter), code(up, letter), code(down, letter), code(n, 1 - letter)]
}

pub(crate) fn mode_str(mode: Mode) -> &'static str {
    match mode {
        Mode::Major => "major",
        Mode::Minor => "minor",
    }
}

pub(crate) fn mode_parse(s: &str) -> Mode {
    if s == "minor" {
        Mode::Minor
    } else {
        Mode::Major
    }
}

pub(crate) fn check_key(key: &Key) -> Result<()> {
    if key.tonic > 11 {
        return invalid(format!("key tonic {} is outside 0-11", key.tonic));
    }
    Ok(())
}

/// Builds an FTS5 match expression from the user's search text: terms AND-ed, `"…"` a phrase,
/// the last bare term a prefix. FTS operators in the text are treated as words.
pub(crate) fn fts_query(text: &str) -> Result<String> {
    let mut parts: Vec<(String, bool)> = Vec::new();
    let mut rest = text;
    loop {
        rest = rest.trim_start();
        if rest.is_empty() {
            break;
        }
        if let Some(after) = rest.strip_prefix('"') {
            let end = after.find('"').unwrap_or(after.len());
            let phrase = after[..end].trim();
            if !phrase.is_empty() {
                parts.push((phrase.to_owned(), true));
            }
            rest = if end < after.len() { &after[end + 1..] } else { "" };
        } else {
            let end = rest.find(|c: char| c.is_whitespace() || c == '"').unwrap_or(rest.len());
            parts.push((rest[..end].to_owned(), false));
            rest = &rest[end..];
        }
    }
    // A term made only of separators matches nothing useful in FTS5; drop it.
    parts.retain(|(p, _)| p.chars().any(char::is_alphanumeric));
    if parts.is_empty() {
        return err(ErrorCode::InvalidQuery, "search text has no words");
    }
    let last = parts.len() - 1;
    Ok(parts
        .iter()
        .enumerate()
        .map(|(i, (p, phrase))| {
            let quoted = format!("\"{}\"", p.replace('"', "\"\""));
            if i == last && !phrase {
                format!("{quoted}*")
            } else {
                quoted
            }
        })
        .collect::<Vec<_>>()
        .join(" "))
}

/// 64-bit FNV-1a, stable across builds (cursor query hashes).
pub(crate) fn fnv1a(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

pub(crate) fn file_name_of(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camelot_matches_the_contract_examples() {
        assert_eq!(camelot_string(Key { tonic: 0, mode: Mode::Major }), "8B");
        assert_eq!(camelot_string(Key { tonic: 9, mode: Mode::Minor }), "8A");
        assert_eq!(camelot_string(Key { tonic: 7, mode: Mode::Major }), "9B");
        assert_eq!(camelot_string(Key { tonic: 4, mode: Mode::Minor }), "9A");
        for code in 0..24 {
            assert_eq!(camelot_code(key_from_code(code).unwrap()), code);
        }
    }

    #[test]
    fn compatible_keys_wrap_around_the_wheel() {
        // 12B (E major): 1B, 11B, 12A.
        let e = Key { tonic: 4, mode: Mode::Major };
        let names: Vec<String> = compatible_codes(e).iter().map(|c| camelot_string(key_from_code(*c).unwrap())).collect();
        assert_eq!(names, ["12B", "1B", "11B", "12A"]);
    }

    #[test]
    fn fts_query_quotes_terms_and_prefixes_the_last() {
        assert_eq!(fts_query("glass harb").unwrap(), "\"glass\" \"harb\"*");
        assert_eq!(fts_query("\"glass harbour\" nova").unwrap(), "\"glass harbour\" \"nova\"*");
        assert_eq!(fts_query("a OR b").unwrap(), "\"a\" \"OR\" \"b\"*");
        assert_eq!(fts_query("\"x\"").unwrap(), "\"x\"");
        assert_eq!(fts_query(" - ").unwrap_err().code, ErrorCode::InvalidQuery);
    }

    #[test]
    fn fold_removes_case_and_diacritics() {
        assert_eq!(fold("Café Ñandú ÅSA"), "cafe nandu asa");
    }

    #[test]
    fn uids_and_plugin_ids() {
        assert!(is_uid(&new_uid()));
        assert!(!is_uid("01jf8z3k7q0000000000000001"));
        assert!(is_plugin_id("org.mint.source.local-files"));
        assert!(!is_plugin_id("local"));
        assert!(!is_plugin_id("Org.x"));
    }
}
