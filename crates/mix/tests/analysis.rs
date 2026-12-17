//! The analysis on made-up songs whose tempo, bars, key and parts are known.
use mint_studio_mix::analysis::{analyse, AnalysisError, Mode, SectionKind, SURE};
use mint_studio_mix::audio::{Stereo, RATE};

/// Pitch classes of a major key's I, V, vi and IV chords from `tonic`.
fn progression(tonic: usize) -> [[usize; 3]; 4] {
    let chord = |root: usize, minor: bool| [(tonic + root) % 12, (tonic + root + if minor { 3 } else { 4 }) % 12, (tonic + root + 7) % 12];
    [chord(0, false), chord(7, false), chord(9, true), chord(5, false)]
}

fn hz(pitch_class: usize, octave: i32) -> f32 {
    440.0 * 2f32.powf((pitch_class as f32 - 9.0) / 12.0 + (octave - 4) as f32)
}

struct Song {
    mix: Stereo,
    voice: Stereo,
    /// Seconds of every bar's first beat.
    bars: Vec<f64>,
    /// `(first bar, last bar, sung)` of each part.
    parts: Vec<(usize, usize, bool)>,
}

/// An intro of drums, then verse, chorus, verse, chorus; the choruses are louder, busier and sung.
fn song(bpm: f64, tonic: usize, offset: f64) -> Song {
    let beat = 60.0 / bpm;
    let layout = [(8, 0u8), (16, 1), (16, 2), (16, 1), (16, 2)];
    let total_bars: usize = layout.iter().map(|p| p.0).sum();
    let frames = ((offset + total_bars as f64 * 4.0 * beat + 1.0) * RATE as f64) as usize;
    let (mut mix, mut voice) = (vec![0.0f32; frames], vec![0.0f32; frames]);
    let mut noise = 0x2545_f491_u32;
    let mut random = move || {
        noise ^= noise << 13;
        noise ^= noise >> 17;
        noise ^= noise << 5;
        noise as f32 / u32::MAX as f32 * 2.0 - 1.0
    };
    let add = |into: &mut Vec<f32>, at: f64, seconds: f64, sound: &mut dyn FnMut(f32) -> f32| {
        let start = (at * RATE as f64) as usize;
        for i in 0..(seconds * RATE as f64) as usize {
            if let Some(sample) = into.get_mut(start + i) {
                *sample += sound(i as f32 / RATE as f32);
            }
        }
    };
    let (mut bars, mut parts, mut bar) = (Vec::new(), Vec::new(), 0);
    for (length, kind) in layout {
        parts.push((bar, bar + length - 1, kind == 2));
        for _ in 0..length {
            let start = offset + bar as f64 * 4.0 * beat;
            bars.push(start);
            let chord = progression(tonic)[bar % 4];
            let loud = if kind == 2 { 1.0 } else { 0.45 };
            for b in 0..4 {
                let at = start + b as f64 * beat;
                add(&mut mix, at, 0.25, &mut |t| (std::f32::consts::TAU * (50.0 + 60.0 * (-t * 30.0).exp()) * t).sin() * (-t * 14.0).exp() * 0.7);
                if b % 2 == 1 {
                    add(&mut mix, at, 0.15, &mut |t| random() * (-t * 30.0).exp() * 0.25);
                }
                for half in 0..2 {
                    add(&mut mix, at + half as f64 * beat / 2.0, 0.04, &mut |t| random() * (-t * 120.0).exp() * 0.06 * loud);
                }
                if kind > 0 {
                    let root = hz(chord[0], 2);
                    add(&mut mix, at, beat * 0.9, &mut |t| (std::f32::consts::TAU * root * t).sin() * 0.25 * loud * (1.0 - (-t * 60.0).exp()));
                }
            }
            if kind > 0 {
                let notes: Vec<f32> = chord.iter().map(|pc| hz(*pc, 4)).collect();
                add(&mut mix, start, 4.0 * beat, &mut |t| notes.iter().map(|f| (std::f32::consts::TAU * f * t).sin() + 0.3 * (std::f32::consts::TAU * 2.0 * f * t).sin()).sum::<f32>() * 0.06 * loud);
            }
            if kind == 2 {
                for (b, pc) in [chord[0], chord[1], chord[2], chord[1]].into_iter().enumerate() {
                    let f = hz(pc, 5);
                    add(&mut voice, start + b as f64 * beat, beat * 0.95, &mut |t| ((std::f32::consts::TAU * f * t).sin() + 0.5 * (std::f32::consts::TAU * 2.0 * f * t).sin()) * 0.12 * (1.0 - (-t * 40.0).exp()));
                }
            }
            bar += 1;
        }
    }
    for (m, v) in mix.iter_mut().zip(&voice) {
        *m += v;
    }
    Song { mix: [mix.clone(), mix], voice: [voice.clone(), voice], bars, parts }
}

#[test]
fn a_steady_song_gets_its_tempo_grid_bars_key_and_parts() {
    for (bpm, tonic, offset) in [(124.0, 2, 0.37), (96.0, 7, 1.1)] {
        let song = song(bpm, tonic, offset);
        let found = analyse(&song.mix, Some(&song.voice)).expect("a song with a beat");
        let label = format!("{bpm} bpm in {tonic}");
        assert!((found.bpm - bpm).abs() < 0.1, "{label}: bpm {}", found.bpm);
        assert!(found.trust >= SURE, "{label}: trust {}", found.trust);
        assert_eq!(found.beats_per_bar, 4, "{label}");
        // Every bar starts on a downbeat of the grid, within a few of `fit`'s 2.9 ms steps.
        let beat = 60.0 / bpm;
        let downbeats: Vec<f64> = found.beats.iter().skip(found.downbeat_index as usize).step_by(4).copied().collect();
        for start in &song.bars {
            let nearest = downbeats.iter().map(|d| (d - start).abs()).fold(f64::MAX, f64::min);
            assert!(nearest < 0.010, "{label}: bar at {start} is {nearest} s from a downbeat");
        }
        assert!(found.beats.first().is_some_and(|first| *first >= 0.0 && *first < beat) && found.beats.windows(2).all(|w| w[1] > w[0]), "{label}");
        let key = found.key.expect("a key");
        // I–V–vi–IV is also the relative minor's; the profiles may name either, which mix alike (same Camelot number).
        let major_tonic = match key.mode {
            Mode::Major => key.tonic as usize,
            Mode::Minor => (key.tonic as usize + 3) % 12,
        };
        assert_eq!(major_tonic, tonic, "{label}: {key:?}");
        // The parts are found where they change, on a bar; the choruses are the sung, loud ones.
        let bar_beats = |bar: usize| ((song.bars[bar] - found.beats[0]) / beat).round();
        assert!(found.sections.len() >= 4, "{label}: {:?}", found.sections);
        for &(first, last, sung) in &song.parts[1..] {
            let section = found.sections.iter().find(|s| (s.start_beat - bar_beats(first)).abs() < 0.1).unwrap_or_else(|| panic!("{label}: no section at bar {first}: {:?}", found.sections));
            let end = if last + 1 < song.bars.len() { bar_beats(last + 1) } else { found.sections.last().unwrap().end_beat };
            assert!(section.end_beat <= end + 0.1, "{label}: {section:?}");
            assert_eq!(section.has_voice, Some(sung), "{label}: {section:?}");
            assert_eq!(section.kind == SectionKind::Chorus, sung, "{label}: {section:?}");
        }
        assert_eq!(found.sections[0].kind, SectionKind::Intro, "{label}");
        let chorus = found.sections.iter().find(|s| s.kind == SectionKind::Chorus).expect("a chorus");
        assert!(found.sections.iter().filter(|s| s.kind != SectionKind::Chorus).all(|s| s.energy < chorus.energy), "{label}");
        assert!((0.0..=1.0).contains(&found.energy), "{label}");
    }
}

#[test]
fn silence_and_short_sounds_have_no_grid() {
    let silence: Stereo = [vec![0.0; RATE * 20], vec![0.0; RATE * 20]];
    assert_eq!(analyse(&silence, None), Err(AnalysisError::NoBeat));
    assert_eq!(analyse(&[vec![0.0; 100], vec![0.0; 100]], None), Err(AnalysisError::TooShort));
}
