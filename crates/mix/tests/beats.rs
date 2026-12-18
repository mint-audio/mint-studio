//! Tempo and bars of generated clicks and drum patterns whose tempo and metre are known.
use mint_studio_mix::analysis::analyse;
use mint_studio_mix::audio::{Stereo, RATE};

/// A 32-bit xorshift: the same noise on every run.
struct Noise(u32);

impl Noise {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        self.0 as f32 / u32::MAX as f32 * 2.0 - 1.0
    }
}

fn add(into: &mut [f32], at: f64, seconds: f64, mut sound: impl FnMut(f32) -> f32) {
    let start = (at * RATE as f64) as usize;
    for i in 0..(seconds * RATE as f64) as usize {
        if let Some(sample) = into.get_mut(start + i) {
            *sample += sound(i as f32 / RATE as f32);
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Pattern {
    /// A metronome: a high, loud click on the first beat of the bar, a quieter one on the others.
    Clicks,
    /// Kick on every beat, the first of the bar louder; snare on the backbeat; hi-hats on the eighths.
    FourOnTheFloor,
    /// Drum and bass: kick on 1 (louder) and the "and" of 3, snare on 2 and 4, hi-hats on the eighths.
    Breakbeat,
    /// A waltz: kick and bass on 1, snare chords on 2 and 3.
    Waltz,
}

/// `seconds` of `pattern` at `bpm` from `offset`; returns the sound and the seconds of every bar's first beat.
fn play(pattern: Pattern, bpm: f64, offset: f64, seconds: f64) -> (Stereo, Vec<f64>) {
    let beat = 60.0 / bpm;
    let per_bar = if matches!(pattern, Pattern::Waltz) { 3 } else { 4 };
    let mut out = vec![0.0f32; (seconds * RATE as f64) as usize];
    let mut noise = Noise(0x2545_f491);
    let kick = |loud: f32| move |t: f32| (std::f32::consts::TAU * (50.0 + 80.0 * (-t * 30.0).exp()) * t).sin() * (-t * 12.0).exp() * loud;
    let mut bars = Vec::new();
    let mut k = 0usize;
    loop {
        let at = offset + k as f64 * beat;
        if at + 0.5 >= seconds {
            break;
        }
        let (step, first) = (k % per_bar, k % per_bar == 0);
        if first {
            bars.push(at);
        }
        match pattern {
            Pattern::Clicks => {
                let (f, loud) = if first { (1_600.0, 1.0) } else { (1_000.0, 0.45) };
                add(&mut out, at, 0.03, |t| (std::f32::consts::TAU * f * t).sin() * (-t * 150.0).exp() * loud);
            }
            Pattern::FourOnTheFloor | Pattern::Breakbeat => {
                let kicks: &[f64] = if matches!(pattern, Pattern::FourOnTheFloor) { &[0.0] } else { match step { 0 => &[0.0], 2 => &[0.5], _ => &[] } };
                for &half in kicks {
                    add(&mut out, at + half * beat, 0.3, kick(if first { 1.0 } else { 0.5 }));
                }
                if step % 2 == 1 {
                    add(&mut out, at, 0.15, |t| noise.next() * (-t * 25.0).exp() * 0.35 + (std::f32::consts::TAU * 190.0 * t).sin() * (-t * 30.0).exp() * 0.2);
                }
                for half in [0.0, 0.5] {
                    add(&mut out, at + half * beat, 0.04, |t| noise.next() * (-t * 120.0).exp() * 0.08);
                }
            }
            Pattern::Waltz => {
                if first {
                    add(&mut out, at, 0.3, kick(0.9));
                    add(&mut out, at, beat * 0.9, |t| (std::f32::consts::TAU * 55.0 * t).sin() * 0.3 * (1.0 - (-t * 60.0).exp()));
                } else {
                    add(&mut out, at, 0.12, |t| noise.next() * (-t * 30.0).exp() * 0.2);
                    add(&mut out, at, beat * 0.6, |t| [261.6f32, 329.6, 392.0].iter().map(|f| (std::f32::consts::TAU * f * t).sin()).sum::<f32>() * 0.05 * (-t * 4.0).exp());
                }
            }
        }
        k += 1;
    }
    ([out.clone(), out], bars)
}

const TEMPI: [f64; 5] = [90.0, 124.0, 128.0, 150.0, 174.0];
/// Where the first beat falls and how long the sound is, in seconds: short and long, with silence before the first beat.
const TAKES: [(f64, f64); 4] = [(0.05, 30.0), (0.37, 40.0), (1.13, 75.0), (0.71, 120.0)];

/// The tempo within 0.1 bpm, the metre, and every bar of the pattern starting within 10 ms of one of the grid's downbeats.
fn check(pattern: Pattern, bpm: f64, per_bar: u8) {
    for (offset, seconds) in TAKES {
        let (sound, bars) = play(pattern, bpm, offset, seconds);
        let label = format!("{pattern:?} at {bpm} bpm from {offset} s for {seconds} s");
        let found = analyse(&sound, None).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!((found.bpm - bpm).abs() < 0.1, "{label}: bpm {}", found.bpm);
        assert_eq!(found.beats_per_bar, per_bar, "{label}");
        let downbeats: Vec<f64> = found.beats.iter().skip(found.downbeat_index as usize).step_by(per_bar.into()).copied().collect();
        for start in &bars {
            let nearest = downbeats.iter().map(|d| (d - start).abs()).fold(f64::MAX, f64::min);
            assert!(nearest < 0.010, "{label}: the bar at {start} s is {nearest} s from a downbeat");
        }
    }
}

#[test]
fn clicks_in_four_read_four_at_their_tempo() {
    for bpm in TEMPI {
        check(Pattern::Clicks, bpm, 4);
    }
}

#[test]
fn drums_in_four_read_four_at_their_tempo() {
    for pattern in [Pattern::FourOnTheFloor, Pattern::Breakbeat] {
        for bpm in TEMPI {
            check(pattern, bpm, 4);
        }
    }
}

#[test]
fn a_waltz_reads_three() {
    for bpm in TEMPI {
        check(Pattern::Waltz, bpm, 3);
    }
}
