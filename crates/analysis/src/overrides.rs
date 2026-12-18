//! The user's grid and key over an analysis (`analysis-override`), and the engine's `beat_grid` of a result.
use serde::{Deserialize, Deserializer, Serialize};

use crate::error::AnalysisError;
use crate::grid::median_interval;
use crate::types::{is_track_hash, AnalysisResult, Grid, Key, Mode, Section, Source};

/// The user's grid and key for one track, stored by the library. An absent member leaves that part to analysis.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Override {
    pub schema_version: u32,
    pub track_hash: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub grid: Option<GridOverride>,
    /// `Some(None)`: the user says the track has no key.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "present")]
    pub key: Option<Option<KeyOverride>>,
}

/// A member that is present, even as `null`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(deserializer: D) -> Result<Option<Option<T>>, D::Error> {
    Option::<T>::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum GridOverride {
    /// A constant tempo through `anchor_seconds` (a downbeat), extended both ways over the track.
    Steady { bpm: f64, anchor_seconds: f64, beats_per_bar: u8 },
    /// Explicit beat times, for tracks that drift.
    Beats { beats: Vec<f64>, downbeat_index: u32, beats_per_bar: u8 },
    /// The track has no grid.
    None {},
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeyOverride {
    pub tonic: u8,
    pub mode: Mode,
}

/// The engine's `deck.load` `beat_grid` (`engine-command` `$defs/beatGrid`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BeatGrid {
    pub beats: Vec<f64>,
    pub bpm: f64,
    pub downbeat_index: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats_per_bar: Option<u8>,
}

/// The grid of a result for `deck.load`; `None` for a gridless track.
pub fn beat_grid(result: &AnalysisResult) -> Option<BeatGrid> {
    let grid = result.grid.as_ref()?;
    Some(BeatGrid { beats: grid.beats.clone(), bpm: result.bpm?, downbeat_index: grid.downbeat_index, beats_per_bar: Some(grid.beats_per_bar) })
}

fn check_bar(beats_per_bar: u8) -> Result<(), AnalysisError> {
    if (2..=12).contains(&beats_per_bar) {
        Ok(())
    } else {
        Err(AnalysisError::invalid(format!("beats_per_bar {beats_per_bar} is outside 2..12")))
    }
}

fn check_bpm(bpm: f64) -> Result<(), AnalysisError> {
    if (20.0..=400.0).contains(&bpm) {
        Ok(())
    } else {
        Err(AnalysisError::invalid(format!("bpm {bpm} is outside 20..400")))
    }
}

/// The user's grid over a track of `duration` seconds, with its tempo.
fn user_grid(over: &GridOverride, duration: f64) -> Result<Option<(Grid, f64)>, AnalysisError> {
    match over {
        GridOverride::None {} => Ok(None),
        GridOverride::Steady { bpm, anchor_seconds, beats_per_bar } => {
            check_bpm(*bpm)?;
            check_bar(*beats_per_bar)?;
            if !anchor_seconds.is_finite() || *anchor_seconds < 0.0 {
                return Err(AnalysisError::invalid(format!("anchor_seconds {anchor_seconds} is not a time in the track")));
            }
            let period = 60.0 / bpm;
            // Beat k is at anchor + k·period; the first one at or after 0 has index 0, so the anchor has index −first.
            let first = (-anchor_seconds / period).ceil() as i64;
            let beats: Vec<f64> = (first..).map(|k| anchor_seconds + k as f64 * period).take_while(|at| *at < duration).collect();
            if beats.len() < 2 {
                return Err(AnalysisError::invalid("the steady grid has fewer than two beats in the track"));
            }
            let downbeat_index = (-first).rem_euclid(i64::from(*beats_per_bar)) as u32;
            Ok(Some((Grid { beats, downbeat_index, beats_per_bar: *beats_per_bar, trust: 1.0, source: Source::User }, *bpm)))
        }
        GridOverride::Beats { beats, downbeat_index, beats_per_bar } => {
            check_bar(*beats_per_bar)?;
            if beats.len() < 2 || beats.iter().any(|b| !b.is_finite() || *b < 0.0) || !beats.windows(2).all(|w| w[1] > w[0]) {
                return Err(AnalysisError::invalid("the beats are not at least two strictly ascending times"));
            }
            if *downbeat_index as usize >= beats.len() {
                return Err(AnalysisError::invalid(format!("downbeat_index {downbeat_index} is past the {} beats", beats.len())));
            }
            let bpm = 60.0 / median_interval(beats);
            check_bpm(bpm)?;
            Ok(Some((Grid { beats: beats.clone(), downbeat_index: *downbeat_index, beats_per_bar: *beats_per_bar, trust: 1.0, source: Source::User }, bpm)))
        }
    }
}

/// The analysed sections moved onto the user's grid: each start's time to the nearest downbeat where a whole bar fits
/// (the first section to the first downbeat); sections that collapse merge into the one before.
fn resnap(sections: &[Section], analysed: &Grid, user: &Grid) -> Vec<Section> {
    let count = user.beats.len() as u32;
    let (first, bar) = (user.downbeat_index, u32::from(user.beats_per_bar));
    let starts: Vec<u32> = (first..count).step_by(bar as usize).filter(|&i| i == first || i + bar <= count).collect();
    let mut moved: Vec<Section> = Vec::new();
    for (i, section) in sections.iter().enumerate() {
        let start = if i == 0 {
            first
        } else {
            let at = analysed.beats.get(section.start_beat as usize).copied().unwrap_or(f64::INFINITY);
            *starts.iter().min_by(|a, b| (user.beats[**a as usize] - at).abs().total_cmp(&(user.beats[**b as usize] - at).abs())).unwrap_or(&first)
        };
        if moved.last().is_none_or(|last| start > last.start_beat) {
            moved.push(Section { start_beat: start, ..section.clone() });
        }
    }
    for i in 0..moved.len() {
        let end = moved.get(i + 1).map_or(count, |next| next.start_beat);
        moved[i].beats = end - moved[i].start_beat;
    }
    moved
}

/// `result` with the user's grid and key applied. Energy and loudness are untouched; the output is never cached.
pub fn effective(result: &AnalysisResult, over: &Override) -> Result<AnalysisResult, AnalysisError> {
    if over.schema_version != 1 {
        return Err(AnalysisError::invalid(format!("override schema_version {} is not 1", over.schema_version)));
    }
    if !is_track_hash(&over.track_hash) || over.track_hash != result.track_hash {
        return Err(AnalysisError::invalid(format!("the override is for {}, the result for {}", over.track_hash, result.track_hash)));
    }
    let mut out = result.clone();
    if let Some(grid) = &over.grid {
        match user_grid(grid, result.duration_seconds)? {
            None => {
                out.grid = None;
                out.bpm = None;
                out.sections = Vec::new();
            }
            Some((user, bpm)) => {
                out.sections = match &result.grid {
                    Some(analysed) => resnap(&result.sections, analysed, &user),
                    None => Vec::new(),
                };
                out.grid = Some(user);
                out.bpm = Some(bpm);
            }
        }
    }
    if let Some(key) = &over.key {
        out.key = match key {
            None => None,
            Some(key) if key.tonic > 11 => return Err(AnalysisError::invalid(format!("tonic {} is outside 0..11", key.tonic))),
            Some(key) => Some(Key { tonic: key.tonic, mode: key.mode, confidence: 1.0, source: Source::User }),
        };
    }
    Ok(out)
}
