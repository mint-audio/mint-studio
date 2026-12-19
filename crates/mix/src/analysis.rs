// Origin: ~/mint/services/mix-rs/src/song.rs (see PORTING.md): `analyse` is `Song::of` (the 16 kHz front end, the beat
// tracker, the steady grid `fit` slides onto the drum hits and the choice of the first beat of the bar), and `first_of_bar`
// and `lower` are Mint's (`first_of_bar` changed: it sums the bass onset over each hit instead of taking its peak, hears
// only the chroma blocks inside each beat, only the tracked beats, and weighs each beat of the bar against its own
// spread). New in Studio: `settle` (a second look at grids half a beat off, 3/2 or 3/4 apart, or at twice the tempo);
// the result is shaped for the engine's `beat_grid` and automix's track (beats counted from the first beat); the key
// comes from the summed chroma as in Mint's v3 analyzer; the track energy, section kinds and `has_voice` are Studio's own rules (see the field docs).
//! What a song is like before it is mixed: tempo, beat grid, key, energy and sections.
mod frontend;
mod key;
mod rhythm;
mod sections;

pub use key::{Key, Mode};

use crate::audio::{Stereo, RATE};
use crate::grid::{fit, slide, Grid, Onsets, HOP};
use crate::track::BeatMap;
use frontend::{chroma_span, frame_time, Frontend, FrontendOutput, BLOCK_SEC, FRAME_RATE};

/// Grids less sure than this are not used. A wrong beat is worse than none.
pub const SURE: f64 = 0.55;
/// Below this, a section of a song with a voice stem counts as instrumental: the voice's share of the mix's power.
const VOICE_SHARE: f64 = 0.02;
/// How much stronger the onsets on a neighbouring grid must be to replace the one found.
const METRE_MARGIN: f64 = 1.15;
/// The tempi of music made to be mixed: a grid found faster is also tried at half its tempo, and no neighbouring grid
/// outside them replaces the one found.
const DJ_BPM: std::ops::RangeInclusive<f64> = 70.0..=180.0;
/// How far the grid half a beat later slides to meet the kicks: a hi-hat need not fall exactly halfway.
const SLIDE_SECONDS: f64 = 0.03;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SectionKind {
    Intro,
    Verse,
    Chorus,
    Break,
    Outro,
    Other,
}

impl SectionKind {
    /// The name in automix's request and the engine's documents.
    pub fn as_str(self) -> &'static str {
        match self {
            SectionKind::Intro => "intro",
            SectionKind::Verse => "verse",
            SectionKind::Chorus => "chorus",
            SectionKind::Break => "break",
            SectionKind::Outro => "outro",
            SectionKind::Other => "other",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    /// In track beats: 0 is `beats[0]`; never negative.
    pub start_beat: f64,
    pub end_beat: f64,
    /// Sections that sound alike share a letter (`A`, `B`, …).
    pub label: char,
    /// The section with the hook's label is `Chorus`; else the first is `Intro`, the last `Outro`, one 0.15 quieter than
    /// the median section `Break`, a repeated label `Verse`, the rest `Other`.
    pub kind: SectionKind,
    /// 0 to 1: the section's loudness, `(dB + 45) / 40` of its mean power.
    pub energy: f64,
    /// Whether the voice stem carries at least 2 % of the mix's power here; `None` without a voice stem.
    pub has_voice: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    pub duration_seconds: f64,
    /// Of the grid: the steady grid's when `trust >= SURE`, else the beat tracker's average.
    pub bpm: f64,
    /// Seconds from the start, strictly ascending, never negative: the engine's `beat_grid.beats`.
    pub beats: Vec<f64>,
    /// Index into `beats` of the first downbeat.
    pub downbeat_index: u32,
    /// 3 or 4.
    pub beats_per_bar: u8,
    /// 0 to 1: how well a steady grid fits the drum hits (0 when it could not be fitted). At `SURE` or above `beats` is
    /// that steady grid; below, it is the beat tracker's beats, which follow tempo drift but may be wrong.
    pub trust: f64,
    pub key: Option<Key>,
    /// 0 to 1: `0.7 * loudness + 0.3 * tempo`, with loudness `(dB + 45) / 40` of the mean power and tempo
    /// `(bpm - 60) / 120`, both clamped.
    pub energy: f64,
    pub sections: Vec<Section>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum AnalysisError {
    TooShort,
    NoBeat,
}

impl std::fmt::Display for AnalysisError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            AnalysisError::TooShort => "the track is too short to analyse",
            AnalysisError::NoBeat => "no beat was found",
        })
    }
}

impl std::error::Error for AnalysisError {}

/// Analyses a song at `RATE` (44.1 kHz). With its voice stem (same rate and length), sections tell whether they are sung.
pub fn analyse(sound: &Stereo, voice: Option<&Stereo>) -> Result<Analysis, AnalysisError> {
    let duration = sound[0].len() as f64 / RATE as f64;
    // The analysis listens at 16 kHz.
    let heard = Frontend::listen(&lower(sound)).ok_or(AnalysisError::TooShort)?;
    let found = rhythm::track(&heard.onset, &heard.low_onset, &heard.blocks);
    let onsets = Onsets::of(sound, 0, sound[0].len());
    let mut bar = usize::from(found.beats_per_bar);
    let mut whole = found.downbeats.first().and_then(|down| fit(&onsets, &found.beats, *down, 0.0, duration)).map(|grid| settle(grid, &onsets, &heard, duration));
    if let Some(grid) = whole.as_mut().filter(|whole| whole.trust >= SURE) {
        let (four, three) = (first_of_bar(*grid, 4, &heard, &found.beats, &found.downbeats), first_of_bar(*grid, 3, &heard, &found.beats, &found.downbeats));
        // Few songs are waltzes, so it takes a clear one.
        let one;
        (bar, one) = if three.1 > four.1 * 1.5 { (3, three.0) } else { (4, four.0) };
        grid.origin += one as f64 * grid.period;
    }
    let trust = whole.map_or(0.0, |grid| grid.trust);
    let (beats, downbeats, bpm) = match whole.filter(|whole| whole.trust >= SURE) {
        Some(grid) => {
            let beats: Vec<(i64, f64)> = grid.beats(duration).collect();
            (beats.iter().map(|b| b.1).collect(), beats.iter().filter(|(k, _)| k.rem_euclid(bar as i64) == 0).map(|b| b.1).collect(), Some(grid.bpm()))
        }
        None => (found.beats, found.downbeats, found.bpm),
    };
    let (Some(bpm), Some(downbeat_index)) = (bpm, downbeats.first().and_then(|down| beats.iter().position(|beat| beat == down))) else {
        return Err(AnalysisError::NoBeat);
    };
    let map = BeatMap::new(beats.clone()).ok_or(AnalysisError::NoBeat)?;
    let parts = sections::segment(&heard.blocks, &beats, &downbeats, heard.duration_sec);
    let hook = sections::hook(&parts, heard.duration_sec).and_then(|hook| parts.iter().find(|part| part.start_sec == hook.start_sec)).map(|part| part.label);
    let mut energies: Vec<f64> = parts.iter().map(|part| part.energy).collect();
    energies.sort_by(f64::total_cmp);
    let median = energies.get(energies.len() / 2).copied().unwrap_or(0.0);
    let last = parts.len().saturating_sub(1);
    let sections = parts
        .iter()
        .enumerate()
        .map(|(i, part)| {
            let repeated = parts.iter().filter(|other| other.label == part.label).count() > 1;
            let kind = match () {
                _ if Some(part.label) == hook => SectionKind::Chorus,
                _ if parts.len() > 1 && i == 0 => SectionKind::Intro,
                _ if parts.len() > 1 && i == last => SectionKind::Outro,
                _ if part.energy < median - 0.15 => SectionKind::Break,
                _ if repeated => SectionKind::Verse,
                _ => SectionKind::Other,
            };
            let start_beat = map.beat(part.start_sec).max(0.0);
            Section {
                start_beat,
                end_beat: map.beat(part.end_sec).max(start_beat),
                label: part.label,
                kind,
                energy: part.energy,
                has_voice: voice.map(|voice| sung(sound, voice, part.start_sec, part.end_sec)),
            }
        })
        .collect();
    Ok(Analysis {
        duration_seconds: duration,
        bpm,
        beats,
        downbeat_index: downbeat_index as u32,
        beats_per_bar: bar as u8,
        trust,
        key: key_of(&heard),
        energy: energy_of(&heard, bpm),
        sections,
    })
}

/// The beat tracker hears every onset alike, so where hits come every eighth note (a hi-hat between kicks, a riff) it can
/// settle on beats 3/2 or 3/4 apart, on twice the tempo, or on the off-beats. The kick marks the beat in music made to
/// dance to, so of the grid and its neighbours the one whose lines meet the strongest onsets and bass onsets together
/// (each against its mean over the track) is kept; a neighbour must be clearly stronger (`METRE_MARGIN`). The neighbours
/// are the grid half a beat later and, above `DJ_BPM`, the two grids on every other line, each slid onto the hits within
/// `SLIDE_SECONDS`, and the grids at 2/3 and 4/3 of its period fitted with `fit`; one outside `DJ_BPM` is not taken (at
/// half the tempo a kick on every beat still meets every line).
fn settle(grid: Grid, onsets: &Onsets, heard: &FrontendOutput, duration: f64) -> Grid {
    let mean_low = heard.low_onset.iter().map(|v| f64::from(*v)).sum::<f64>() / heard.low_onset.len().max(1) as f64;
    let (mean, reach) = (onsets.mean(), (0.02 * RATE as f64 / HOP as f64).round() as i64);
    let strength = |grid: &Grid| {
        let lines: Vec<f64> = grid.beats(duration).map(|(_, at)| at).collect();
        let (mut all, mut low) = (0.0, 0.0);
        for at in &lines {
            let i = ((at * RATE as f64 - onsets.start as f64) / HOP as f64).round() as i64;
            all += (-reach..=reach).filter_map(|d| onsets.values.get(usize::try_from(i + d).ok()?)).copied().fold(0.0f32, f32::max) as f64;
            // The bass onset summed over the hit, as in `first_of_bar`.
            let i = ((at - frame_time(0)) * FRAME_RATE).round() as i64;
            low += (-2..=2).filter_map(|d| heard.low_onset.get(usize::try_from(i + d).ok()?)).map(|v| f64::from(*v)).sum::<f64>();
        }
        let count = lines.len().max(1) as f64;
        all / count / mean.max(1e-12) + if mean_low > 1e-12 { low / count / mean_low } else { 0.0 }
    };
    // Moved along its own lines, slid onto the hits nearby: `fit` would slide it back onto louder hats.
    let moved = |by: f64, period: f64| Some(slide(onsets, Grid { origin: grid.origin + by * grid.period, period, ..grid }, SLIDE_SECONDS * RATE as f64, duration));
    let mut candidates = vec![moved(0.5, grid.period)];
    if grid.bpm() > *DJ_BPM.end() {
        candidates.extend([moved(0.0, 2.0 * grid.period), moved(1.0, 2.0 * grid.period)]);
    }
    for factor in [2.0 / 3.0, 4.0 / 3.0] {
        let period = grid.period * factor;
        let first = grid.origin.rem_euclid(period);
        let beats: Vec<f64> = (0..).map(|k| (first + k as f64 * period) / RATE as f64).take_while(|at| *at < duration).collect();
        candidates.push(fit(onsets, &beats, grid.origin / RATE as f64, 0.0, duration));
    }
    let mut best = (strength(&grid) * METRE_MARGIN, grid);
    for other in candidates.into_iter().flatten().filter(|other| DJ_BPM.contains(&other.bpm())) {
        let score = strength(&other);
        if score > best.0 {
            best = (score, other);
        }
    }
    best.1
}

/// As Mint's v3 analyzer: the chroma of every block louder than 1 % of the loudest, summed.
fn key_of(heard: &FrontendOutput) -> Option<Key> {
    let mut chroma = [0.0_f64; 12];
    let loudest = heard.blocks.iter().map(|b| b.power).fold(0.0_f32, f32::max);
    for block in heard.blocks.iter().filter(|b| b.power > loudest * 0.01) {
        for (sum, value) in chroma.iter_mut().zip(block.chroma) {
            *sum += f64::from(value);
        }
    }
    key::estimate_key(&chroma)
}

fn energy_of(heard: &FrontendOutput, bpm: f64) -> f64 {
    let power = heard.blocks.iter().map(|b| f64::from(b.power)).sum::<f64>() / heard.blocks.len().max(1) as f64;
    let db = if power > 1e-10 { (10.0 * power.log10()).clamp(-96.0, 6.0) } else { -96.0 };
    let loud = ((db + 45.0) / 40.0).clamp(0.0, 1.0);
    let tempo = ((bpm - 60.0) / 120.0).clamp(0.0, 1.0);
    (0.7 * loud + 0.3 * tempo).clamp(0.0, 1.0)
}

fn sung(sound: &Stereo, voice: &Stereo, from: f64, to: f64) -> bool {
    let power = |of: &Stereo| {
        let (a, b) = ((from * RATE as f64) as usize, ((to * RATE as f64) as usize).min(of[0].len()));
        let range = a.min(b)..b;
        let sum: f64 = of[0][range.clone()].iter().zip(&of[1][range.clone()]).map(|(l, r)| f64::from(l + r).powi(2) / 4.0).sum();
        sum / range.len().max(1) as f64
    };
    let (mix, sung) = (power(sound), power(voice));
    sung > 1e-7 && sung >= VOICE_SHARE * mix
}

/// The beat that begins a bar: where the bass hits, the chords change and most of the
/// analysed bars begin. Gives how many beats to move and how clear it is. Only the grid's lines from the tracker's
/// first beat to its last (`beats`) are heard: a silent intro or tail would vote too.
fn first_of_bar(grid: Grid, bar: usize, heard: &FrontendOutput, beats: &[f64], downbeats: &[f64]) -> (usize, f64) {
    let mut votes = vec![0.0f64; bar];
    let line = |seconds: f64| (seconds * RATE as f64 - grid.origin) / grid.period;
    let (heard_from, heard_to) = (beats.first().copied().unwrap_or(0.0), beats.last().copied().unwrap_or(heard.duration_sec));
    let count = (line(heard.duration_sec) as i64).min(line(heard_to).round() as i64 + 1);
    let first = ((-grid.origin / grid.period).ceil() as i64).max(line(heard_from).round() as i64);
    let time = |k: i64| (grid.origin + k as f64 * grid.period) / RATE as f64;
    let deep = |k: i64| {
        let i = ((time(k) - frame_time(0)) * FRAME_RATE).round() as i64;
        // The bass onset summed over the hit: its peak depends on where the hit falls between two frames, which at
        // 90 bpm repeats every 3 beats and made 4/4 read as 3/4.
        (-2..=2).filter_map(|d| heard.low_onset.get(usize::try_from(i + d).ok()?)).map(|v| f64::from(*v)).sum::<f64>()
    };
    let notes = |k: i64| {
        // The blocks centred in the beat whose chroma window ends before the next beat: a window reaching into the
        // next beat hears its hit, which moved each bar's change of notes onto the beat before it. A beat too short
        // for that takes its first block.
        let (start, end, (first_from, first_to)) = (time(k), time(k + 1), chroma_span(0));
        let block = |seconds: f64| seconds / BLOCK_SEC;
        let from = block(start - (first_from + first_to) / 2.0).ceil().max(0.0) as usize;
        let to = ((block(end - first_to).floor() + 1.0).max(0.0) as usize).max(from + 1);
        let mut sum = [0.0f64; 12];
        for block in heard.blocks.get(from..to.min(heard.blocks.len())).unwrap_or_default() {
            sum.iter_mut().zip(block.chroma).for_each(|(sum, note)| *sum += f64::from(note));
        }
        let size = sum.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-9);
        sum.map(|v| v / size)
    };
    let kinds: Vec<Vec<f64>> = vec![
        (first..count).map(deep).collect(),
        (first..count).map(|k| 1.0 - notes(k).iter().zip(notes(k - 1)).map(|(a, b)| a * b).sum::<f64>()).collect(),
    ];
    // Each kind votes by how far each beat of the bar stands from the mean, in units of how much that beat varies from
    // bar to bar: a kind that changes the same way every bar (the bass of a louder kick) outvotes one that changes at
    // random (the notes of drums alone).
    for values in kinds {
        let mean = values.iter().sum::<f64>() / values.len().max(1) as f64;
        let (mut sums, mut counts) = (vec![0.0f64; bar], vec![0usize; bar]);
        for (k, value) in (first..).zip(&values) {
            let beat = k.rem_euclid(bar as i64) as usize;
            sums[beat] += value;
            counts[beat] += 1;
        }
        let means: Vec<f64> = sums.iter().zip(&counts).map(|(sum, count)| sum / (*count).max(1) as f64).collect();
        let within = ((first..).zip(&values).map(|(k, value)| (value - means[k.rem_euclid(bar as i64) as usize]).powi(2)).sum::<f64>() / values.len().max(1) as f64).sqrt().max(1e-9);
        for (vote, beat_mean) in votes.iter_mut().zip(&means) {
            *vote += (beat_mean - mean) / within;
        }
    }
    for at in downbeats {
        let k = ((at * RATE as f64 - grid.origin) / grid.period).round() as i64;
        votes[k.rem_euclid(bar as i64) as usize] += 1.0 / downbeats.len() as f64;
    }
    let mean = votes.iter().sum::<f64>() / bar as f64;
    votes.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or((0, 0.0), |(beat, votes)| (beat, votes - mean))
}

/// Mono at 16 kHz. Each sample is the average around its place, after a gentle filter against folding.
fn lower(sound: &Stereo) -> Vec<f32> {
    const HALF: i64 = 24;
    let ratio = RATE as f64 / 16_000.0;
    let mono: Vec<f32> = sound[0].iter().zip(&sound[1]).map(|(l, r)| (l + r) * 0.5).collect();
    // 441 input samples are 160 output samples, so there are 160 sets of weights.
    let weights: Vec<Vec<f32>> = (0..160)
        .map(|n| {
            let part = (n as f64 * ratio).fract();
            let raw: Vec<f64> = (-HALF + 1..=HALF)
                .map(|k| {
                    let x = k as f64 - part;
                    let cut = 0.92 / ratio;
                    let sinc = if x.abs() < 1e-9 { 1.0 } else { (std::f64::consts::PI * x * cut).sin() / (std::f64::consts::PI * x * cut) };
                    sinc * (0.5 + 0.5 * (std::f64::consts::PI * x / (HALF as f64 + 1.0)).cos())
                })
                .collect();
            let sum: f64 = raw.iter().sum();
            raw.iter().map(|w| (w / sum) as f32).collect()
        })
        .collect();
    (0..(mono.len() as f64 / ratio) as usize)
        .map(|n| {
            let whole = (n as f64 * ratio + 1e-9).floor() as i64;
            weights[n % 160].iter().zip(whole - HALF + 1..).map(|(w, i)| w * usize::try_from(i).ok().and_then(|i| mono.get(i)).copied().unwrap_or(0.0)).sum()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grid_of_beats_3_2_apart_moves_to_the_beat() {
        // Kicks every beat at 140 bpm, quieter hats between them.
        let (first, beat) = (0.2, 60.0 / 140.0);
        let mut one = vec![0.0f32; 40 * RATE];
        for k in 0..186 {
            let at = ((first + k as f64 * beat / 2.0) * RATE as f64) as usize;
            let loud = if k % 2 == 0 { 0.8 } else { 0.1 };
            for i in 0..3000.min(one.len().saturating_sub(at)) {
                one[at + i] += ((i as f32) * if k % 2 == 0 { 0.01 } else { 0.6 }).sin() * (-(i as f32) / 700.0).exp() * loud;
            }
        }
        let sound = [one.clone(), one];
        let (onsets, heard) = (Onsets::of(&sound, 0, 40 * RATE), Frontend::listen(&lower(&sound)).unwrap());
        let wrong = Grid { origin: first * RATE as f64, period: 1.5 * beat * RATE as f64, trust: 1.0 };
        let found = settle(wrong, &onsets, &heard, 40.0);
        assert!((found.bpm() - 140.0).abs() < 0.2, "{}", found.bpm());
        let right = Grid { period: beat * RATE as f64, ..wrong };
        assert!((settle(right, &onsets, &heard, 40.0).bpm() - 140.0).abs() < 0.2);
    }

    #[test]
    fn a_grid_on_the_off_beat_hats_or_at_twice_the_tempo_moves_onto_the_kicks() {
        // A kick on every beat at 100 bpm from 0.3 s; between them a hi-hat (bright noise) louder to the onset finder.
        let (first, beat) = (0.3, 60.0 / 100.0);
        let mut one = vec![0.0f32; 40 * RATE];
        let (mut seed, mut previous) = (3u32, 0.0f32);
        for k in 0..130 {
            let at = ((first + k as f64 * beat / 2.0) * RATE as f64) as usize;
            for i in 0..6000.min(one.len().saturating_sub(at)) {
                let t = i as f32 / RATE as f32;
                one[at + i] += if k % 2 == 0 {
                    (std::f32::consts::TAU * (50.0 + 100.0 * (-t * 40.0).exp()) * t).sin() * (-t * 25.0).exp() * 0.7
                } else {
                    seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                    let white = (seed >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0;
                    let bright = white - previous;
                    previous = white;
                    bright * (-t * 150.0).exp() * 1.5
                };
            }
        }
        let sound = [one.clone(), one];
        let (onsets, heard) = (Onsets::of(&sound, 0, 40 * RATE), Frontend::listen(&lower(&sound)).unwrap());
        let on_kicks = |grid: Grid| {
            let x = (grid.origin / RATE as f64 - first) / beat;
            (grid.bpm() - 100.0).abs() < 0.2 && (x - x.round()).abs() < 0.02
        };
        let off_beat = Grid { origin: (first + beat / 2.0) * RATE as f64, period: beat * RATE as f64, trust: 1.0 };
        let found = settle(off_beat, &onsets, &heard, 40.0);
        assert!(on_kicks(found), "{} bpm from {} s", found.bpm(), found.origin / RATE as f64);
        let twice = Grid { period: beat / 2.0 * RATE as f64, ..off_beat };
        let found = settle(twice, &onsets, &heard, 40.0);
        assert!(on_kicks(found), "{} bpm from {} s", found.bpm(), found.origin / RATE as f64);
        let right = Grid { origin: first * RATE as f64, ..off_beat };
        assert!(on_kicks(settle(right, &onsets, &heard, 40.0)));
    }
}
