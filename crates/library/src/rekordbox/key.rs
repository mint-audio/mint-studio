//! rekordbox `Tonality`: musical, Camelot and Open Key on import, musical on export.

use crate::types::{Key, Mode};
use crate::util::camelot;

const MAJOR: [&str; 12] = ["C", "Db", "D", "Eb", "E", "F", "F#", "G", "Ab", "A", "Bb", "B"];
const MINOR: [&str; 12] = ["Cm", "C#m", "Dm", "Ebm", "Em", "Fm", "F#m", "Gm", "G#m", "Am", "Bbm", "Bm"];

/// The export spelling: fixed sharps and flats, minor with `m`.
pub(crate) fn format(key: Key) -> &'static str {
    let i = usize::from(key.tonic % 12);
    match key.mode {
        Mode::Major => MAJOR[i],
        Mode::Minor => MINOR[i],
    }
}

fn from_camelot(number: u8, minor: bool) -> Option<Key> {
    if !(1..=12).contains(&number) {
        return None;
    }
    let mode = if minor { Mode::Minor } else { Mode::Major };
    (0..12u8).map(|tonic| Key { tonic, mode }).find(|k| camelot(*k).0 == number)
}

/// Reads a `Tonality`. `Ok(None)` for an empty value, `Err(())` when it is not a key.
pub(crate) fn parse(text: &str) -> Result<Option<Key>, ()> {
    let s = text.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let digits = s.chars().take_while(char::is_ascii_digit).count();
    if digits > 0 {
        let number: u8 = s[..digits].parse().map_err(|_| ())?;
        let key = match &s[digits..] {
            "A" | "a" => from_camelot(number, true),
            "B" | "b" => from_camelot(number, false),
            // Open Key: 1d = C = 8B, so d/m n is Camelot ((n + 6) mod 12) + 1.
            "d" | "D" if (1..=12).contains(&number) => from_camelot((number + 6) % 12 + 1, false),
            "m" | "M" if (1..=12).contains(&number) => from_camelot((number + 6) % 12 + 1, true),
            _ => None,
        };
        return key.map(Some).ok_or(());
    }
    let mut chars = s.chars();
    let letter = chars.next().ok_or(())?.to_ascii_uppercase();
    let base: i32 = match letter {
        'C' => 0,
        'D' => 2,
        'E' => 4,
        'F' => 5,
        'G' => 7,
        'A' => 9,
        'B' => 11,
        _ => return Err(()),
    };
    let rest = chars.as_str();
    let (shift, rest) = match rest.chars().next() {
        Some(c @ ('#' | '♯')) => (1, &rest[c.len_utf8()..]),
        Some(c @ ('b' | '♭')) => (-1, &rest[c.len_utf8()..]),
        _ => (0, rest),
    };
    let minor = match rest.trim() {
        "" | "maj" | "major" | "Maj" | "Major" => false,
        "m" | "min" | "minor" | "Min" | "Minor" => true,
        _ => return Err(()),
    };
    Ok(Some(Key { tonic: (base + shift).rem_euclid(12) as u8, mode: if minor { Mode::Minor } else { Mode::Major } }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn k(tonic: u8, minor: bool) -> Key {
        Key { tonic, mode: if minor { Mode::Minor } else { Mode::Major } }
    }

    #[test]
    fn reads_every_notation() {
        assert_eq!(parse("Am"), Ok(Some(k(9, true))));
        assert_eq!(parse("Db"), Ok(Some(k(1, false))));
        assert_eq!(parse("C#m"), Ok(Some(k(1, true))));
        assert_eq!(parse("F♯ minor"), Ok(Some(k(6, true))));
        assert_eq!(parse("B♭"), Ok(Some(k(10, false))));
        assert_eq!(parse("Bbm"), Ok(Some(k(10, true))));
        assert_eq!(parse("Ebmin"), Ok(Some(k(3, true))));
        assert_eq!(parse("8B"), Ok(Some(k(0, false))));
        assert_eq!(parse("8A"), Ok(Some(k(9, true))));
        assert_eq!(parse("12B"), Ok(Some(k(4, false))));
        assert_eq!(parse("1d"), Ok(Some(k(0, false))));
        assert_eq!(parse("1m"), Ok(Some(k(9, true))));
        assert_eq!(parse("6d"), Ok(Some(k(11, false))));
        assert_eq!(parse(""), Ok(None));
        assert_eq!(parse("  "), Ok(None));
        for bad in ["H", "13A", "0B", "Cx", "Amaj7", "8C", "13d", "0d", "0m", "250d", "255m", "256d"] {
            assert_eq!(parse(bad), Err(()), "{bad}");
        }
    }

    #[test]
    fn writes_fixed_spellings_and_reads_them_back() {
        assert_eq!(format(k(1, true)), "C#m");
        assert_eq!(format(k(8, true)), "G#m");
        assert_eq!(format(k(3, true)), "Ebm");
        assert_eq!(format(k(10, true)), "Bbm");
        assert_eq!(format(k(1, false)), "Db");
        assert_eq!(format(k(8, false)), "Ab");
        for tonic in 0..12 {
            for minor in [false, true] {
                assert_eq!(parse(format(k(tonic, minor))), Ok(Some(k(tonic, minor))));
            }
        }
    }
}
