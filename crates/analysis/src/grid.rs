//! Beat grid, track energy and bar-snapped sections from `mix::analysis` (DSP).
use mint_studio_mix::analysis::{self as mix, SectionKind as MixKind, SURE};
use mint_studio_mix::audio::{Stereo, RATE};
use mint_studio_mix::grid::{fit, Onsets, HOP};
use mint_studio_mix::track::BeatMap;

use crate::types::{Grid, Section, SectionKind, Source};

/// Tracks shorter than this get no grid (and no key).
pub const MIN_SECONDS: f64 = 8.0;
/// Below this share of the mix's power the voice stem does not count as sung.
const VOICE_SHARE: f64 = 0.02;
/// The fastest tempo a doubled grid may have.
const MAX_DOUBLED_BPM: f64 = 200.0;
/// How strong the onsets halfway between beats must be, against those on the beats, for the beat to be twice as fast.
const DOUBLE_RATIO: f64 = 0.7;
/// A build is at most this many bars long.
const BUILD_BARS: u32 = 16;
/// How long after each beat its accent is measured, in seconds.
const ACCENT_SECONDS: f64 = 0.05;
/// How much louder than the average beat, as a share of its level, one beat of the bar must be for the metre to count.
const CLEAR_ACCENT: f64 = 0.15;

/// A `mix::analysis` section before it is snapped: its start in fractional track beats and its kind.
#[derive(Debug, Clone, Copy)]
pub struct Part {
    pub start_beat: f64,
    pub kind: MixKind,
}

#[derive(Debug, Clone)]
pub struct Rhythm {
    pub grid: Grid,
    pub bpm: f64,
    /// `mix::analysis`'s track energy.
    pub energy: f64,
    pub parts: Vec<Part>,
}

/// The grid of a track at `mix::audio::RATE`; `None` when no beat is found or the grid is unusable.
pub fn analyse(sound: &Stereo) -> Option<Rhythm> {
    let found = mix::analyse(sound, None).ok()?;
    if found.beats.len() < 2 || !found.beats.windows(2).all(|w| w[1] > w[0]) || found.downbeat_index as usize >= found.beats.len() {
        return None;
    }
    let parts: Vec<Part> = found.sections.iter().map(|s| Part { start_beat: s.start_beat, kind: s.kind }).collect();
    let mut rhythm = Rhythm {
        bpm: if found.trust >= SURE { found.bpm } else { 60.0 / median_interval(&found.beats) },
        grid: Grid { beats: found.beats, downbeat_index: found.downbeat_index, beats_per_bar: found.beats_per_bar, trust: found.trust.clamp(0.0, 1.0), source: Source::Dsp },
        energy: found.energy,
        parts,
    };
    if rhythm.grid.trust >= SURE {
        if let Some(doubled) = double_time(&rhythm, sound) {
            rhythm = doubled;
        }
        (rhythm.grid.beats_per_bar, rhythm.grid.downbeat_index) = metre(&rhythm.grid, sound);
    }
    (20.0..=400.0).contains(&rhythm.bpm).then_some(rhythm)
}

/// The strongest onset within 20 ms of each time, averaged.
fn strength(onsets: &Onsets, times: &[f64]) -> f64 {
    let reach = (0.02 * RATE as f64 / HOP as f64).round() as i64;
    let sum: f64 = times
        .iter()
        .map(|t| {
            let i = ((t * RATE as f64 - onsets.start as f64) / HOP as f64).round() as i64;
            (-reach..=reach).filter_map(|d| onsets.values.get(usize::try_from(i + d).ok()?)).copied().fold(0.0f32, f32::max) as f64
        })
        .sum();
    sum / times.len().max(1) as f64
}

/// The beat tracker favours tempi near 120 and settles on half of a fast tempo (a 174 bpm track found at 87). When the
/// halfway points of a steady grid hit onsets nearly as strong as its lines, the beat is twice as fast: the grid is fitted
/// again at double time and kept if it is as sure.
fn double_time(rhythm: &Rhythm, sound: &Stereo) -> Option<Rhythm> {
    let grid = &rhythm.grid;
    if rhythm.bpm * 2.0 > MAX_DOUBLED_BPM {
        return None;
    }
    let duration = sound[0].len() as f64 / RATE as f64;
    let onsets = Onsets::of(sound, 0, sound[0].len());
    let halfway: Vec<f64> = grid.beats.windows(2).map(|w| (w[0] + w[1]) / 2.0).collect();
    let ratio = strength(&onsets, &halfway) / strength(&onsets, &grid.beats).max(1e-9);
    if ratio < DOUBLE_RATIO {
        return None;
    }
    let doubled: Vec<f64> = grid.beats.iter().zip(halfway.iter().map(Some).chain([None])).flat_map(|(&b, h)| std::iter::once(b).chain(h.copied())).collect();
    let down = grid.beats[grid.downbeat_index as usize];
    let fitted = fit(&onsets, &doubled, down, 0.0, duration).filter(|g| g.trust >= SURE)?;
    let first = (-fitted.origin / fitted.period).ceil() as i64;
    let beats: Vec<f64> = (first..).map(|k| (fitted.origin + k as f64 * fitted.period) / RATE as f64).take_while(|at| *at < duration).collect();
    let bar = i64::from(grid.beats_per_bar);
    // `fit` puts the origin on the downbeat it was given: beat k = 0.
    let downbeat_index = (-first).rem_euclid(bar) as u32;
    let (old, new) = (BeatMap::new(grid.beats.clone())?, BeatMap::new(beats.clone())?);
    let parts = rhythm.parts.iter().map(|p| Part { start_beat: new.beat(old.at(p.start_beat)).max(0.0), kind: p.kind }).collect();
    let bpm = fitted.bpm();
    Some(Rhythm {
        grid: Grid { beats, downbeat_index, beats_per_bar: grid.beats_per_bar, trust: fitted.trust.clamp(0.0, 1.0), source: Source::Dsp },
        bpm,
        energy: (rhythm.energy + 0.3 * (tempo_term(bpm) - tempo_term(rhythm.bpm))).clamp(0.0, 1.0),
        parts,
    })
}

/// The metre of a steady DSP grid, checked against the beats' own accents (the level of the first 50 ms after each beat).
/// `mix::analysis` calls some 4/4 tracks 3/4 (generated drums at 90 bpm with every fourth kick louder) and some waltzes
/// 4/4 (the same at 90 bpm with every third kick louder). The bar is 3 beats when one beat in three stands out clearly,
/// and more than one in four does (`mix::analysis`'s own rule for a waltz); else 4. A 4 that `mix::analysis` also found
/// keeps its downbeat (it weighs the bass and chord changes too); otherwise the bar starts on the beat that stands out, or,
/// when none does, on `mix::analysis`'s downbeat. Returns beats per bar and the first downbeat's index.
fn metre(grid: &Grid, sound: &Stereo) -> (u8, u32) {
    let length = (ACCENT_SECONDS * RATE as f64) as usize;
    let accents: Vec<f64> = grid
        .beats
        .iter()
        .map(|at| {
            let from = ((at * RATE as f64) as usize).min(sound[0].len());
            let to = (from + length).min(sound[0].len());
            let power = sound[0][from..to].iter().zip(&sound[1][from..to]).map(|(l, r)| f64::from((l + r) * 0.5).powi(2)).sum::<f64>() / (to - from).max(1) as f64;
            power.sqrt()
        })
        .collect();
    // Levels, not decibels: the silent lines before the first and after the last hit would outweigh every accent in dB.
    let level = (accents.iter().sum::<f64>() / accents.len() as f64).max(1e-9);
    // How far the most accented beat of a bar stands out, as a share of the average beat's level, and which beat it is.
    let standout = |bar: usize| {
        let means: Vec<f64> = (0..bar)
            .map(|r| {
                let of: Vec<f64> = accents.iter().skip(r).step_by(bar).copied().collect();
                of.iter().sum::<f64>() / of.len().max(1) as f64 / level
            })
            .collect();
        let average = means.iter().sum::<f64>() / bar as f64;
        means.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map_or((0.0, 0), |(r, m)| (m - average, r as u32))
    };
    let (three, four) = (standout(3), standout(4));
    if three.0 >= CLEAR_ACCENT && three.0 > four.0 * 1.5 {
        (3, if grid.beats_per_bar == 3 { grid.downbeat_index } else { three.1 })
    } else if grid.beats_per_bar == 4 {
        (4, grid.downbeat_index)
    } else if four.0 >= CLEAR_ACCENT {
        (4, four.1)
    } else {
        (4, grid.downbeat_index % 4)
    }
}

/// The tempo term of `mix::analysis`'s energy.
fn tempo_term(bpm: f64) -> f64 {
    ((bpm - 60.0) / 120.0).clamp(0.0, 1.0)
}

/// Beats per bar from the model's downbeats: the most common count of beats from one downbeat to the next, 3 or 4
/// (4 when there are too few downbeats to tell).
fn beats_per_bar(beats: &[f64], downbeats: &[f64]) -> u8 {
    let index = |at: f64| beats.iter().position(|b| *b == at);
    let counts: Vec<usize> = downbeats.windows(2).filter_map(|w| Some(index(w[1])? - index(w[0])?)).collect();
    let (three, four) = (counts.iter().filter(|c| **c == 3).count(), counts.iter().filter(|c| **c == 4).count());
    if three > four {
        3
    } else {
        4
    }
}

/// The grid of a track from a beat model's beats and downbeats (seconds; every downbeat is one of the beats), fitted
/// to a steady grid through the first downbeat with `mix::grid::fit` as the DSP grid is: at `SURE` or above the steady
/// grid, below it the model's beats. `sound` is the track at `mix::audio::RATE`; `dsp` the DSP analysis, whose sections
/// move onto the new grid by time and whose energy takes the new tempo; `mean_power` the track's, for the energy when
/// DSP found no grid. `None` when the model found fewer than two beats.
pub fn neural(beats: &[f64], downbeats: &[f64], sound: &Stereo, dsp: Option<&Rhythm>, mean_power: f64) -> Option<Rhythm> {
    if beats.len() < 2 || !beats.windows(2).all(|w| w[1] > w[0]) {
        return None;
    }
    let duration = sound[0].len() as f64 / RATE as f64;
    let bar = beats_per_bar(beats, downbeats);
    let first_down = downbeats.first().copied().unwrap_or(beats[0]);
    let onsets = Onsets::of(sound, 0, sound[0].len());
    let fitted = fit(&onsets, beats, first_down, 0.0, duration);
    let trust = fitted.map_or(0.0, |g| g.trust.clamp(0.0, 1.0));
    let (grid_beats, downbeat_index, bpm) = match fitted.filter(|g| g.trust >= SURE) {
        Some(g) => {
            let first = (-g.origin / g.period).ceil() as i64;
            let steady: Vec<f64> = (first..).map(|k| (g.origin + k as f64 * g.period) / RATE as f64).take_while(|at| *at < duration).collect();
            // `fit` puts the origin on the downbeat it was given: beat k = 0.
            (steady, (-first).rem_euclid(i64::from(bar)) as u32, g.bpm())
        }
        None => {
            let index = beats.iter().position(|b| *b == first_down).unwrap_or(0);
            (beats.to_vec(), index as u32, 60.0 / median_interval(beats))
        }
    };
    if grid_beats.len() < 2 || !(20.0..=400.0).contains(&bpm) {
        return None;
    }
    let new = BeatMap::new(grid_beats.clone())?;
    let (parts, energy) = match dsp {
        Some(dsp) => {
            let old = BeatMap::new(dsp.grid.beats.clone())?;
            let parts = dsp.parts.iter().map(|p| Part { start_beat: new.beat(old.at(p.start_beat)).max(0.0), kind: p.kind }).collect();
            (parts, (dsp.energy + 0.3 * (tempo_term(bpm) - tempo_term(dsp.bpm))).clamp(0.0, 1.0))
        }
        None => (Vec::new(), energy(mean_power, Some(bpm))),
    };
    Some(Rhythm { grid: Grid { beats: grid_beats, downbeat_index, beats_per_bar: bar, trust, source: Source::Neural }, bpm, energy, parts })
}

pub fn median_interval(beats: &[f64]) -> f64 {
    let mut gaps: Vec<f64> = beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let mid = gaps.len() / 2;
    if gaps.len() % 2 == 0 {
        (gaps[mid - 1] + gaps[mid]) / 2.0
    } else {
        gaps[mid]
    }
}

/// `0.7 × loudness + 0.3 × tempo` as `mix::analysis` computes it, from the mean power of the mono sum; the tempo term is 0
/// without a grid.
pub fn energy(mean_power: f64, bpm: Option<f64>) -> f64 {
    let tempo = bpm.map_or(0.0, tempo_term);
    (0.7 * level(mean_power) + 0.3 * tempo).clamp(0.0, 1.0)
}

/// `(dB + 45) / 40` of a mean power, 0 to 1.
pub fn level(mean_power: f64) -> f64 {
    let db = if mean_power > 1e-10 { (10.0 * mean_power.log10()).clamp(-96.0, 6.0) } else { -96.0 };
    ((db + 45.0) / 40.0).clamp(0.0, 1.0)
}

pub fn round3(value: f64) -> f64 {
    (value * 1000.0).round() / 1000.0
}

/// Mean power of a mono signal between two times, in seconds.
pub trait Power {
    fn between(&self, from: f64, to: f64) -> f64;
}

/// Snaps the parts to bars of `grid` and names them. `mix` is the track's power; `voice`, when stems exist, the voice
/// stem's, which sets `has_voice` and tells a chorus from a drop.
pub fn sections(grid: &Grid, parts: &[Part], duration: f64, mix: &dyn Power, voice: Option<&dyn Power>) -> Vec<Section> {
    let count = grid.beats.len() as u32;
    let (first, bar) = (grid.downbeat_index, u32::from(grid.beats_per_bar));
    // Downbeats where a whole bar still fits, and always the first downbeat.
    let starts: Vec<u32> = (first..count).step_by(bar as usize).filter(|&i| i == first || i + bar <= count).collect();
    let mut snapped: Vec<(u32, MixKind)> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let start = if i == 0 {
            first
        } else {
            *starts.iter().min_by(|a, b| (f64::from(**a) - part.start_beat).abs().total_cmp(&(f64::from(**b) - part.start_beat).abs())).unwrap_or(&first)
        };
        // A part that collapses to zero bars merges into the one before.
        if snapped.last().is_none_or(|last| start > last.0) {
            snapped.push((start, part.kind));
        }
    }
    if snapped.is_empty() {
        snapped.push((first, MixKind::Other));
    }
    let time = |beat: u32| if beat < count { grid.beats[beat as usize] } else { duration };
    let mut sections: Vec<Section> = snapped
        .iter()
        .enumerate()
        .map(|(i, &(start, kind))| {
            let end = snapped.get(i + 1).map_or(count, |next| next.0);
            let (from, to) = (time(start), time(end));
            let power = mix.between(from, to);
            let has_voice = voice.map(|voice| {
                let sung = voice.between(from, to);
                sung > 1e-7 && sung >= VOICE_SHARE * power
            });
            let kind = match kind {
                MixKind::Intro => SectionKind::Intro,
                MixKind::Verse => SectionKind::Verse,
                MixKind::Break => SectionKind::Break,
                MixKind::Outro => SectionKind::Outro,
                MixKind::Other => SectionKind::Other,
                MixKind::Chorus if has_voice == Some(true) => SectionKind::Chorus,
                MixKind::Chorus => SectionKind::Drop,
            };
            Section { start_beat: start, beats: end - start, kind, energy: round3(level(power)), has_voice }
        })
        .collect();
    for i in 0..sections.len().saturating_sub(1) {
        let next = &sections[i + 1];
        let section = &sections[i];
        let leads_in = matches!(section.kind, SectionKind::Other | SectionKind::Verse) && matches!(next.kind, SectionKind::Chorus | SectionKind::Drop);
        if leads_in && section.beats <= BUILD_BARS * bar && section.energy < next.energy {
            sections[i].kind = SectionKind::Build;
        }
    }
    sections
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Flat(f64);

    impl Power for Flat {
        fn between(&self, _: f64, _: f64) -> f64 {
            self.0
        }
    }

    /// Power that rises at 20 s.
    struct Step;

    impl Power for Step {
        fn between(&self, from: f64, _: f64) -> f64 {
            if from >= 19.9 {
                0.1
            } else {
                0.001
            }
        }
    }

    fn grid(beats: u32, downbeat_index: u32) -> Grid {
        Grid { beats: (0..beats).map(|k| 0.3 + f64::from(k) * 0.5).collect(), downbeat_index, beats_per_bar: 4, trust: 0.9, source: Source::Dsp }
    }

    #[test]
    fn parts_snap_to_the_nearest_downbeat_and_collapsed_ones_merge() {
        let grid = grid(100, 2);
        let parts = [
            Part { start_beat: 0.4, kind: MixKind::Intro },
            Part { start_beat: 17.2, kind: MixKind::Verse },
            Part { start_beat: 18.9, kind: MixKind::Other },
            Part { start_beat: 40.1, kind: MixKind::Chorus },
            Part { start_beat: 97.5, kind: MixKind::Outro },
        ];
        let found = sections(&grid, &parts, 50.5, &Flat(0.01), None);
        let starts: Vec<(u32, u32)> = found.iter().map(|s| (s.start_beat, s.beats)).collect();
        // 17.2 and 18.9 both snap to 18; 97.5 would leave less than a bar and snaps to 94.
        assert_eq!(starts, vec![(2, 16), (18, 24), (42, 52), (94, 6)]);
        assert!(found.iter().all(|s| (s.start_beat - 2) % 4 == 0 && s.has_voice.is_none()));
        assert_eq!(found[2].kind, SectionKind::Drop, "a hook without a voice stem is a drop");
    }

    #[test]
    fn a_quieter_short_lead_in_to_the_hook_is_a_build_and_a_sung_hook_a_chorus() {
        let grid = grid(100, 0);
        let parts = [Part { start_beat: 0.0, kind: MixKind::Intro }, Part { start_beat: 8.0, kind: MixKind::Other }, Part { start_beat: 40.0, kind: MixKind::Chorus }];
        let found = sections(&grid, &parts, 50.3, &Step, Some(&Flat(0.01)));
        let kinds: Vec<SectionKind> = found.iter().map(|s| s.kind).collect();
        assert_eq!(kinds, vec![SectionKind::Intro, SectionKind::Build, SectionKind::Chorus]);
        assert_eq!(found[1].has_voice, Some(true));
        let quiet_voice = sections(&grid, &parts, 50.3, &Step, Some(&Flat(1e-5)));
        assert_eq!(quiet_voice[2].kind, SectionKind::Drop);
        assert_eq!(quiet_voice[2].has_voice, Some(false));
    }
}
