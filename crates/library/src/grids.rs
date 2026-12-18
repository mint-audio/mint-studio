//! Beat grid overrides and the analysis override (docs/library.md, Beat grid overrides).

use crate::error::{err, invalid, not_found, ErrorCode, Result};
use crate::grid::Beats;
use crate::tx::Tx;
use crate::types::*;
use crate::util::{ms_to_rfc3339, now_ms};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// `grid_lock` input. `beat_grid` (the effective grid in `deck.load` shape) is required to lock a
/// track that has no override.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridLock {
    pub track: String,
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat_grid: Option<BeatGrid>,
}

/// `grid_save_deck` input: the whole grid of `deck.beatgrid.changed`; null after a reset of a
/// deck loaded without a grid.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridSaveDeck {
    pub track: String,
    pub beat_grid: Option<BeatGrid>,
}

/// `grid_clear` input: `beat_grid` is the track's effective grid once the override is gone (the
/// analysis grid in `deck.load` shape), null when analysis has none. Cue beat positions are
/// recomputed on it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridClear {
    pub track: String,
    pub beat_grid: Option<BeatGrid>,
}

fn check_bpb(bpb: u8) -> Result<()> {
    if (2..=12).contains(&bpb) {
        Ok(())
    } else {
        invalid(format!("beats_per_bar {bpb} is outside 2-12"))
    }
}

fn check_beats_form(beats: &[f64], bpm: f64, downbeat_index: u32, bpb: u8) -> Result<()> {
    check_bpb(bpb)?;
    if beats.len() < 2 || beats.len() > 65536 {
        return invalid("a beats-form grid has 2-65536 beats");
    }
    if beats.iter().any(|b| !b.is_finite() || *b < 0.0) || beats.windows(2).any(|w| w[1] <= w[0]) {
        return invalid("beats must be non-negative and strictly ascending");
    }
    if !(20.0..=400.0).contains(&bpm) {
        return invalid("bpm must be 20-400");
    }
    if downbeat_index >= u32::from(bpb) || downbeat_index as usize >= beats.len() {
        return invalid("downbeat_index must be below beats_per_bar and the beat count");
    }
    Ok(())
}

fn check_markers(markers: &[GridMarker], bpb: u8) -> Result<()> {
    check_bpb(bpb)?;
    if markers.is_empty() || markers.len() > 4096 {
        return invalid("a markers-form grid has 1-4096 markers");
    }
    for m in markers {
        if !m.position_ms.is_finite() || m.position_ms < -60_000.0 || !(20.0..=400.0).contains(&m.bpm) || m.beat_in_bar < 1 || m.beat_in_bar > bpb {
            return invalid("marker out of range (position >= -60000 ms, bpm 20-400, beat_in_bar 1..beats_per_bar)");
        }
    }
    if markers.windows(2).any(|w| w[1].position_ms <= w[0].position_ms) {
        return invalid("marker positions must be strictly increasing");
    }
    Ok(())
}

/// The stored override of a track, if any.
pub(crate) fn load_grid(tx: &Tx, track: &str) -> Result<Option<Grid>> {
    Ok(tx
        .conn()
        .prepare_cached("SELECT beats_per_bar, markers, beats, bpm, downbeat_index, locked, origin, updated_at FROM grid_overrides WHERE track = ?1")?
        .query_row([track], |r| {
            let markers: Option<String> = r.get(1)?;
            let beats: Option<String> = r.get(2)?;
            let origin: String = r.get(6)?;
            Ok(Grid {
                track: track.to_owned(),
                beats_per_bar: r.get(0)?,
                markers: markers.and_then(|m| serde_json::from_str(&m).ok()),
                locked: r.get(5)?,
                origin: GridOrigin::parse(&origin),
                updated_at: ms_to_rfc3339(r.get(7)?),
                beats: beats.and_then(|b| serde_json::from_str(&b).ok()),
                bpm: r.get(3)?,
                downbeat_index: r.get(4)?,
            })
        })
        .optional()?)
}

fn duration_ms(tx: &Tx, track: &str) -> Result<Option<f64>> {
    Ok(tx.conn().query_row("SELECT duration_ms FROM tracks WHERE uid = ?1", [track], |r| r.get::<_, Option<i64>>(0))?.map(|d| d as f64))
}

/// The beats of a stored override.
pub(crate) fn grid_beats(grid: &Grid, duration_ms: Option<f64>) -> Option<Beats> {
    match (&grid.markers, &grid.beats) {
        (Some(markers), _) => Some(Beats::from_markers(markers, grid.beats_per_bar, duration_ms)),
        (None, Some(beats)) => Some(Beats::from_beats(beats, grid.downbeat_index.unwrap_or(0), grid.beats_per_bar)),
        (None, None) => None,
    }
}

/// The beats of the track's override; the library holds no other grid.
pub(crate) fn override_beats(tx: &Tx, track: &str) -> Result<Option<Beats>> {
    match load_grid(tx, track)? {
        Some(g) => Ok(grid_beats(&g, duration_ms(tx, track)?)),
        None => Ok(None),
    }
}

fn store(tx: &Tx, grid: &GridInput) -> Result<()> {
    tx.conn().execute(
        "INSERT OR REPLACE INTO grid_overrides (track, beats_per_bar, markers, beats, bpm, downbeat_index, locked, origin, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            grid.track,
            grid.beats_per_bar,
            grid.markers.as_ref().map(serde_json::to_string).transpose()?,
            grid.beats.as_ref().map(serde_json::to_string).transpose()?,
            grid.bpm,
            grid.downbeat_index,
            grid.locked,
            grid.origin.as_str(),
            now_ms()
        ],
    )?;
    after_change(tx, &grid.track)
}

fn after_change(tx: &Tx, track: &str) -> Result<()> {
    crate::cues::recompute_beats(tx, track)?;
    tx.touch_track(track)?;
    tx.area(Area::Grids);
    Ok(())
}

/// The beats of a grid in `deck.load` shape, checked like a beats-form override.
fn deck_beats(grid: &BeatGrid) -> Result<Beats> {
    let bpb = grid.beats_per_bar.unwrap_or(4);
    check_beats_form(&grid.beats, grid.bpm, grid.downbeat_index, bpb)?;
    Ok(Beats::from_beats(&grid.beats, grid.downbeat_index, bpb))
}

/// Deletes the override; cue beats follow `effective`, the grid the track has without it.
fn remove(tx: &Tx, track: &str, effective: Option<&Beats>) -> Result<()> {
    tx.conn().execute("DELETE FROM grid_overrides WHERE track = ?1", [track])?;
    crate::cues::rebeat(tx, track, effective)?;
    tx.touch_track(track)?;
    tx.area(Area::Grids);
    Ok(())
}

fn from_deck(track: String, beat_grid: &BeatGrid, locked: bool, origin: GridOrigin) -> Result<GridInput> {
    let bpb = beat_grid.beats_per_bar.unwrap_or(4);
    check_beats_form(&beat_grid.beats, beat_grid.bpm, beat_grid.downbeat_index, bpb)?;
    Ok(GridInput {
        track,
        beats_per_bar: bpb,
        markers: None,
        locked,
        origin,
        beats: Some(beat_grid.beats.clone()),
        bpm: Some(beat_grid.bpm),
        downbeat_index: Some(beat_grid.downbeat_index),
    })
}

fn require(tx: &Tx, track: &str) -> Result<Grid> {
    match load_grid(tx, track)? {
        Some(g) => Ok(g),
        None => not_found(format!("no grid override for {track}")),
    }
}

impl Tx<'_> {
    pub fn grid_get(&self, input: &TrackArg) -> Result<Option<Grid>> {
        let track = self.resolve(&input.track)?;
        load_grid(self, &track)
    }

    pub fn grid_put(&self, input: &GridInput) -> Result<Grid> {
        self.require_write()?;
        let track = self.resolve(&input.track)?;
        match (&input.markers, &input.beats, input.bpm, input.downbeat_index) {
            (Some(markers), None, None, None) => check_markers(markers, input.beats_per_bar)?,
            (None, Some(beats), Some(bpm), Some(di)) => check_beats_form(beats, bpm, di, input.beats_per_bar)?,
            _ => return invalid("a grid has exactly one form: markers, or beats with bpm and downbeat_index"),
        }
        if load_grid(self, &track)?.is_some_and(|g| g.locked) {
            return err(ErrorCode::GridLocked, "the grid is locked");
        }
        store(self, &GridInput { track: track.clone(), ..input.clone() })?;
        require(self, &track)
    }

    pub fn grid_lock(&self, input: &GridLock) -> Result<Grid> {
        self.require_write()?;
        let track = self.resolve(&input.track)?;
        match load_grid(self, &track)? {
            Some(_) => {
                self.conn().execute("UPDATE grid_overrides SET locked = ?2, updated_at = ?3 WHERE track = ?1", params![track, input.locked, now_ms()])?;
                after_change(self, &track)?;
            }
            None if !input.locked => return not_found("the track has no grid override to unlock"),
            None => {
                let Some(beat_grid) = &input.beat_grid else {
                    return invalid("locking a track without an override needs its effective beat_grid");
                };
                store(self, &from_deck(track.clone(), beat_grid, true, GridOrigin::Analysis)?)?;
            }
        }
        require(self, &track)
    }

    pub fn grid_clear(&self, input: &GridClear) -> Result<Empty> {
        self.require_write()?;
        let track = self.resolve(&input.track)?;
        let effective = input.beat_grid.as_ref().map(|g| deck_beats(g)).transpose()?;
        match load_grid(self, &track)? {
            Some(g) if g.locked => err(ErrorCode::GridLocked, "the grid is locked"),
            Some(_) => {
                remove(self, &track, effective.as_ref())?;
                Ok(Empty {})
            }
            None => Ok(Empty {}),
        }
    }

    /// Stores a deck's edited grid. A null grid (the deck was reset to the gridless state it was
    /// loaded in) removes the override and answers null.
    pub fn grid_save_deck(&self, input: &GridSaveDeck) -> Result<Option<Grid>> {
        self.require_write()?;
        let track = self.resolve(&input.track)?;
        let stored = load_grid(self, &track)?;
        if stored.as_ref().is_some_and(|g| g.locked) {
            return err(ErrorCode::GridLocked, "the grid is locked");
        }
        let Some(beat_grid) = &input.beat_grid else {
            if stored.is_some() {
                remove(self, &track, None)?;
            }
            return Ok(None);
        };
        store(self, &from_deck(track.clone(), beat_grid, false, GridOrigin::User)?)?;
        require(self, &track).map(Some)
    }

    pub fn tracks_analysis_override(&self, input: &UidArg) -> Result<Option<AnalysisOverride>> {
        let uid = self.resolve(&input.uid)?;
        let (hash, overrides): (Option<String>, String) =
            self.conn().query_row("SELECT content_hash, overrides FROM tracks WHERE uid = ?1", [&uid], |r| Ok((r.get(0)?, r.get(1)?)))?;
        let Some(track_hash) = hash else { return Ok(None) };
        let map: serde_json::Map<String, serde_json::Value> = serde_json::from_str(&overrides).unwrap_or_default();
        let key = map.get("key").and_then(|k| serde_json::from_value::<Key>(k.clone()).ok()).map(Some);
        let grid = match load_grid(self, &uid)? {
            None => None,
            Some(g) => match (&g.markers, &g.beats) {
                (None, Some(beats)) => Some(OverrideGrid::Beats { beats: beats.clone(), downbeat_index: g.downbeat_index.unwrap_or(0), beats_per_bar: g.beats_per_bar }),
                (Some(markers), _) if markers.len() == 1 => {
                    let m = markers[0];
                    let period = 60_000.0 / m.bpm;
                    let bpb = i64::from(g.beats_per_bar);
                    // Beat j of the marker is a downbeat when (beat_in_bar - 1 + j) is a multiple of bpb.
                    let first = (-(i64::from(m.beat_in_bar) - 1)).rem_euclid(bpb);
                    let mut j_min = (-m.position_ms / period).ceil() as i64;
                    while m.position_ms + (j_min as f64) * period < 0.0 {
                        j_min += 1;
                    }
                    let j = j_min + (first - j_min).rem_euclid(bpb);
                    Some(OverrideGrid::Steady { bpm: m.bpm, anchor_seconds: (m.position_ms + j as f64 * period) / 1000.0, beats_per_bar: g.beats_per_bar })
                }
                (Some(markers), _) => {
                    let beats = Beats::from_markers(markers, g.beats_per_bar, duration_ms(self, &uid)?);
                    Some(OverrideGrid::Beats {
                        downbeat_index: beats.first_downbeat().unwrap_or(0) as u32,
                        beats: beats.secs,
                        beats_per_bar: g.beats_per_bar,
                    })
                }
                (None, None) => None,
            },
        };
        if grid.is_none() && key.is_none() {
            return Ok(None);
        }
        Ok(Some(AnalysisOverride { schema_version: 1, track_hash, grid, key }))
    }
}
