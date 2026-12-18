//! Speed and key arithmetic: how far two songs are apart, which mix tempo and key shift each song plays at.
//!
//! Ported from Mint `services/mix-rs/src/arrange.rs` (`speed`, `counts`, `common`) and `order.rs` (`gap`), see PORTING.md.
//! Mint measured notes in the audio; Studio has only the analysed key, so the note agreement is a distance on the circle of fifths.
use crate::types::{Counting, Key, Mode};
use libm::log;

/// How much faster a song has to play. A song may also count two beats for one.
pub fn speed(bpm: f64, own: f64) -> f64 {
    bpm / own / counts(bpm, own)
}

/// How many beats the mix counts for one of the song's.
pub fn counts(bpm: f64, own: f64) -> f64 {
    let far = |times: f64| log(bpm / own / times).abs();
    let mut best = 1.0;
    for times in [2.0, 0.5] {
        if far(times) < far(best) {
            best = times;
        }
    }
    best
}

pub fn counting(bpm: f64, own: f64) -> Counting {
    let counts = counts(bpm, own);
    if counts == 2.0 {
        Counting::Half
    } else if counts == 0.5 {
        Counting::Two
    } else {
        Counting::One
    }
}

/// The key's place on the circle of fifths, with a minor key counted as its relative major.
fn fifths(key: Key, shift: i64) -> i64 {
    let major = match key.mode {
        Mode::Major => i64::from(key.tonic),
        Mode::Minor => i64::from(key.tonic) + 3,
    };
    (major + shift).rem_euclid(12) * 7 % 12
}

/// 1 for the same key (or relative), 0 three or more steps apart on the circle of fifths.
pub fn agree(a: Key, shift_a: i64, b: Key, shift_b: i64) -> f64 {
    let d = (fifths(a, shift_a) - fifths(b, shift_b)).abs();
    let steps = d.min(12 - d);
    1.0 - steps.min(3) as f64 / 3.0
}

/// As far as two songs may be moved towards each other, in semitones.
pub const NEAR: i64 = 2;

/// The best agreement of two keys when the second may move by up to `NEAR` semitones, and the move it took.
pub fn best_agree(a: Key, b: Key) -> f64 {
    (-NEAR..=NEAR).map(|by| agree(a, 0, b, by) - 0.06 * by.abs() as f64).fold(f64::MIN, f64::max)
}

/// The shift of `b` within `-max..=max` that agrees best with `a` played at `shift_a`, less 0.06 a semitone, and that value.
/// Ties go to the smaller shift, then the downward one.
pub fn best_shift(a: Key, shift_a: i64, b: Key, max: i64) -> (i64, f64) {
    let mut best = (0, agree(a, shift_a, b, 0));
    for by in (1..=max).flat_map(|n| [-n, n]) {
        let value = agree(a, shift_a, b, by) - 0.06 * by.abs() as f64;
        if value > best.1 {
            best = (by, value);
        }
    }
    best
}

/// How far apart two keys feel, 0 to 1. Unknown keys sit in the middle.
pub fn key_gap(a: Option<Key>, b: Option<Key>) -> f64 {
    match (a, b) {
        (Some(a), Some(b)) => ((1.0 - best_agree(a, b) - 0.15) / 0.6).clamp(0.0, 1.0),
        _ => 0.5,
    }
}

/// The mix tempo of every song: each near its own speed, and each near the speed of the one before. `fixed` pins a song.
///
/// Slowing a song down takes its life away sooner than speeding it up.
pub fn common_tempo(own: &[f64], fixed: &[Option<f64>]) -> Vec<f64> {
    let cost = |bpm: f64, own: f64| {
        let by = log(speed(bpm, own));
        let by = if by < 0.0 { by * 2.5 } else { by };
        let low = if bpm < 100.0 { log(100.0 / bpm) } else { 0.0 };
        by * by + low * low
    };
    let allowed: Vec<Vec<f64>> = fixed.iter().map(|pin| pin.map_or_else(|| (80..=160).map(f64::from).collect(), |bpm| vec![bpm])).collect();
    let mut sums: Vec<Vec<(f64, usize)>> = vec![allowed[0].iter().map(|bpm| (cost(*bpm, own[0]), 0)).collect()];
    for k in 1..own.len() {
        let row = allowed[k]
            .iter()
            .map(|bpm| {
                let (from, sum) = pick_min(allowed[k - 1].iter().enumerate().map(|(i, before)| {
                    let jump = log(bpm / before);
                    (i, sums[k - 1][i].0 + 5.0 * jump * jump)
                }));
                (sum + cost(*bpm, own[k]), from)
            })
            .collect();
        sums.push(row);
    }
    let last = own.len() - 1;
    let mut i = pick_min(sums[last].iter().enumerate().map(|(i, s)| (i, s.0))).0;
    let mut bpm = vec![0.0; own.len()];
    for k in (0..own.len()).rev() {
        bpm[k] = allowed[k][i];
        i = sums[k][i].1;
    }
    bpm
}

/// The first of the cheapest.
fn pick_min(items: impl Iterator<Item = (usize, f64)>) -> (usize, f64) {
    let mut best = (0, f64::INFINITY);
    for (i, value) in items {
        if value < best.1 {
            best = (i, value);
        }
    }
    best
}

/// How many semitones each song is moved so that it goes with its neighbours. `fixed` pins a song, unknown keys do not move.
pub fn common_key(keys: &[Option<Key>], fixed: &[Option<i64>]) -> Vec<i64> {
    // Further than this, people no longer sound like themselves.
    let allowed: Vec<Vec<i64>> = keys.iter().zip(fixed).map(|(key, pin)| match (key, pin) {
        (_, Some(shift)) => vec![*shift],
        (None, None) => vec![0],
        (Some(_), None) => (-NEAR..=NEAR).collect(),
    }).collect();
    let alone = |by: i64| 0.03 * (by * by) as f64;
    let apart = |a: usize, x: i64, b: usize, y: i64| match (keys[a], keys[b]) {
        (Some(ka), Some(kb)) => 1.0 - agree(ka, x, kb, y),
        _ => 0.0,
    };
    // Every song is heard with the one before it.
    let mut best: Vec<Vec<(f64, usize)>> = vec![allowed[0].iter().map(|by| (alone(*by), 0)).collect()];
    for k in 1..keys.len() {
        let row = allowed[k]
            .iter()
            .map(|y| {
                let (from, sum) = pick_min(allowed[k - 1].iter().enumerate().map(|(i, x)| (i, best[k - 1][i].0 + apart(k - 1, *x, k, *y) + alone(*y))));
                (sum, from)
            })
            .collect();
        best.push(row);
    }
    let last = keys.len() - 1;
    let mut i = pick_min(best[last].iter().enumerate().map(|(i, b)| (i, b.0))).0;
    let mut shift = vec![0; keys.len()];
    for k in (0..keys.len()).rev() {
        shift[k] = allowed[k][i];
        i = best[k][i].1;
    }
    shift
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn half_and_double_time_are_counted() {
        assert_eq!(counts(120.0, 60.0), 2.0);
        assert_eq!(counts(120.0, 240.0), 0.5);
        assert_eq!(counts(120.0, 124.0), 1.0);
        assert_eq!(counting(120.0, 60.0), Counting::Half);
        assert_eq!(counting(120.0, 240.0), Counting::Two);
    }

    #[test]
    fn relative_keys_agree_and_far_keys_do_not() {
        let c = Key { tonic: 0, mode: Mode::Major };
        let a_minor = Key { tonic: 9, mode: Mode::Minor };
        let f_sharp = Key { tonic: 6, mode: Mode::Major };
        assert_eq!(agree(c, 0, a_minor, 0), 1.0);
        assert_eq!(agree(c, 0, f_sharp, 0), 0.0);
        assert_eq!(key_gap(Some(c), Some(a_minor)), 0.0);
        assert_eq!(key_gap(None, Some(c)), 0.5);
    }

    #[test]
    fn songs_follow_each_other_and_pins_hold() {
        let bpm = common_tempo(&[100.0, 120.0, 128.0], &[None, None, None]);
        assert!(bpm.windows(2).all(|w| (w[0] - w[1]).abs() <= 40.0), "{bpm:?}");
        let pinned = common_tempo(&[100.0, 120.0, 128.0], &[Some(90.0), None, None]);
        assert_eq!(pinned[0], 90.0);
        let keys = [Some(Key { tonic: 0, mode: Mode::Major }), Some(Key { tonic: 2, mode: Mode::Major })];
        let shift = common_key(&keys, &[None, Some(0)]);
        assert_eq!(shift[1], 0);
    }
}
