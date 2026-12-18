//! What the planner reads from an analysed track: its grid in bars, how long it is in beats, where somebody sings and how loud it is.
//!
//! Adapted from Mint `services/mix-rs/src/song.rs` (bars, voice coverage) and `grid.rs` (grid sanity), see PORTING.md.
use crate::types::{Section, SectionKind, Track};

/// Share of a stretch that is sung when the analysis has no sections at all.
const UNKNOWN_SUNG: f64 = 0.6;

/// The number of whole beats the track holds, counted from the grid's first beat.
pub fn beat_length(track: &Track) -> f64 {
    let beats = &track.beats;
    let inside = beats.partition_point(|b| *b <= track.duration_seconds);
    if inside == 0 {
        return 0.0;
    }
    let last = inside - 1;
    if inside == beats.len() && beats.len() >= 2 {
        let interval = beats[last] - beats[last - 1];
        let more = if interval > 0.0 { ((track.duration_seconds - beats[last]) / interval).floor() } else { 0.0 };
        return last as f64 + more.max(0.0);
    }
    last as f64
}

/// The first beat that begins a bar.
pub fn first_bar(downbeat_index: u32, beats_per_bar: u8) -> i64 {
    i64::from(downbeat_index).rem_euclid(i64::from(beats_per_bar))
}

/// A track's length in whole beats from its tempo alone, for `suggest`, which has no beat times.
pub fn nominal_length(duration_seconds: f64, bpm: f64) -> f64 {
    libm::floor(duration_seconds * bpm / 60.0)
}

fn overlap(section: &Section, from: f64, to: f64) -> f64 {
    (section.end_beat.min(to) - section.start_beat.max(from)).max(0.0)
}

/// How much of a section is sung: all, none, or, when the analysis did not know, as much as an unknown track.
fn sung_weight(section: &Section) -> f64 {
    section.has_voice.map_or(UNKNOWN_SUNG, |voice| if voice { 1.0 } else { 0.0 })
}

/// The share of `[from, to)` somebody sings.
pub fn voice_share(sections: &[Section], from: f64, to: f64) -> f64 {
    if sections.is_empty() {
        return UNKNOWN_SUNG;
    }
    let sung: f64 = sections.iter().filter(|s| s.has_voice != Some(false)).map(|s| overlap(s, from, to) * sung_weight(s)).sum();
    (sung / (to - from).max(1e-9)).min(1.0)
}

/// The mean energy of `[from, to)`; stretches outside every section count with the energy of the whole track.
pub fn energy_between(sections: &[Section], energy: f64, from: f64, to: f64) -> f64 {
    let width = (to - from).max(1e-9);
    let (mut covered, mut sum) = (0.0, 0.0);
    for section in sections {
        let part = overlap(section, from, to);
        covered += part;
        sum += part * section.energy.unwrap_or(energy);
    }
    (sum + (width - covered).max(0.0) * energy) / width
}

/// The share of `[from, to)` inside sections of these kinds.
pub fn kind_share(sections: &[Section], from: f64, to: f64, kinds: &[SectionKind]) -> f64 {
    let inside: f64 = sections.iter().filter(|s| kinds.contains(&s.kind)).map(|s| overlap(s, from, to)).sum();
    (inside / (to - from).max(1e-9)).min(1.0)
}

/// How much of the whole track is sung.
pub fn sung(sections: &[Section], length: f64) -> f64 {
    voice_share(sections, 0.0, length)
}

/// Whether the beat times look like a steady grid at the stated tempo; a wrong beat is worse than none.
pub fn grid_reliable(track: &Track) -> bool {
    let mut gaps: Vec<f64> = track.beats.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    let median = gaps[gaps.len() / 2];
    median > 0.0 && (60.0 / median - track.bpm).abs() / track.bpm <= 0.05
}
