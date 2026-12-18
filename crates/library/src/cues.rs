//! Saved cues and loops (docs/library.md, Saved cues and loops).

use crate::error::{invalid, Result};
use crate::grid::Beats;
use crate::grids::override_beats;
use crate::tx::Tx;
use crate::types::*;
use crate::util::{check_uid, new_uid};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// `cues_save_deck` input: the engine's `deck.cues.changed` and the deck's grid (`deck.load`
/// shape; absent on a gridless deck).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CuesSaveDeck {
    pub track: String,
    pub cues_changed: DeckCuesChanged,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beat_grid: Option<BeatGrid>,
}

fn kind_order(c: &Cue) -> (u8, f64) {
    match c.kind {
        CueKind::Cue => (0, 0.0),
        CueKind::Hot => (1, f64::from(c.index.unwrap_or(0))),
        CueKind::Loop => (2, f64::from(c.index.unwrap_or(0))),
        CueKind::Memory => (3, c.position_ms),
    }
}

fn sort_cues(cues: &mut [Cue]) {
    cues.sort_by(|a, b| kind_order(a).partial_cmp(&kind_order(b)).unwrap_or(std::cmp::Ordering::Equal).then_with(|| a.uid.cmp(&b.uid)));
}

pub(crate) fn load_cues(tx: &Tx, track: &str) -> Result<Vec<Cue>> {
    let mut stmt = tx.conn().prepare_cached(
        "SELECT uid, kind, \"index\", name, colour, position_ms, position_beats, loop_length_ms, loop_length_beats, active_loop FROM cues WHERE track = ?1",
    )?;
    let mut cues = stmt
        .query_map([track], |r| {
            let kind: String = r.get(1)?;
            let length_ms: Option<f64> = r.get(7)?;
            Ok(Cue {
                uid: r.get(0)?,
                kind: CueKind::parse(&kind),
                index: r.get(2)?,
                name: r.get(3)?,
                colour: r.get(4)?,
                position_ms: r.get(5)?,
                position_beats: r.get(6)?,
                loop_: match length_ms {
                    Some(length_ms) => Some(CueLoop { length_ms, length_beats: r.get(8)? }),
                    None => None,
                },
                active_loop: r.get(9)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    sort_cues(&mut cues);
    Ok(cues)
}

fn is_rgb(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn validate(cues: &[Cue], duration_ms: Option<f64>) -> Result<()> {
    if cues.len() > 256 {
        return invalid("a track has at most 256 cues");
    }
    let mut slots = HashSet::new();
    let mut uids = HashSet::new();
    let mut cue_points = 0;
    let mut active = 0;
    for c in cues {
        check_uid(&c.uid, "cue uid")?;
        if !uids.insert(c.uid.as_str()) {
            return invalid(format!("cue uid {} appears twice", c.uid));
        }
        match c.kind {
            CueKind::Cue => {
                cue_points += 1;
                if c.index.is_some() || c.loop_.is_some() || c.active_loop {
                    return invalid("the cue point has no index, no loop and no active_loop");
                }
            }
            CueKind::Hot => {
                if !c.index.is_some_and(|i| (1..=16).contains(&i)) || c.loop_.is_some() {
                    return invalid("a hot cue has index 1-16 and no loop");
                }
            }
            CueKind::Loop => {
                let ok_index = c.index.is_some_and(|i| (1..=8).contains(&i));
                let ok_loop = c.loop_.is_some_and(|l| l.length_beats.is_some_and(|b| b <= 64.0));
                if !ok_index || !ok_loop {
                    return invalid("a saved loop has index 1-8 and a loop of at most 64 beats");
                }
            }
            CueKind::Memory => {
                if c.index.is_some() {
                    return invalid("a memory cue has no index");
                }
            }
        }
        if let Some(l) = c.loop_ {
            if !(l.length_ms.is_finite() && l.length_ms > 0.0) || l.length_beats.is_some_and(|b| !(0.0625..=512.0).contains(&b)) {
                return invalid("loop length_ms must be > 0 and length_beats 0.0625-512");
            }
        }
        if c.active_loop {
            active += 1;
            if c.loop_.is_none() {
                return invalid("active_loop needs a loop");
            }
        }
        if c.name.chars().count() > 64 {
            return invalid("cue name is longer than 64 characters");
        }
        if c.colour.as_deref().is_some_and(|s| !is_rgb(s)) {
            return invalid("cue colour must be #rrggbb (lower case)");
        }
        if !(c.position_ms.is_finite() && c.position_ms >= 0.0) || duration_ms.is_some_and(|d| c.position_ms > d) {
            return invalid(format!("cue position {} ms is outside the track", c.position_ms));
        }
        if c.index.is_some() && !slots.insert((c.kind, c.index)) {
            return invalid(format!("two {} cues use index {}", c.kind.as_str(), c.index.unwrap_or(0)));
        }
    }
    if cue_points > 1 {
        return invalid("a track has at most one cue point");
    }
    if active > 1 {
        return invalid("at most one cue has active_loop");
    }
    Ok(())
}

fn apply_beats(cues: &mut [Cue], beats: &Beats) {
    for c in cues {
        c.position_beats = Some(beats.beat_at_ms(c.position_ms));
        if let Some(l) = c.loop_.as_mut() {
            l.length_beats = Some(beats.beat_at_ms(c.position_ms + l.length_ms) - beats.beat_at_ms(c.position_ms));
        }
    }
}

fn replace(tx: &Tx, track: &str, cues: &[Cue]) -> Result<()> {
    tx.conn().execute("DELETE FROM cues WHERE track = ?1", [track])?;
    let mut stmt = tx.conn().prepare_cached(
        "INSERT INTO cues (uid, track, kind, \"index\", name, colour, position_ms, position_beats, loop_length_ms, loop_length_beats, active_loop)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
    )?;
    for c in cues {
        stmt.execute(params![
            c.uid,
            track,
            c.kind.as_str(),
            c.index,
            c.name,
            c.colour,
            c.position_ms,
            c.position_beats,
            c.loop_.map(|l| l.length_ms),
            c.loop_.and_then(|l| l.length_beats),
            c.active_loop
        ])?;
    }
    tx.area(Area::Cues);
    tx.touch_track(track)
}

/// Recomputes `position_beats` and loop `length_beats` from the track's grid override. Without
/// one the library holds no grid and the stored beats stay as last saved.
pub(crate) fn recompute_beats(tx: &Tx, track: &str) -> Result<()> {
    match override_beats(tx, track)? {
        Some(beats) => rebeat(tx, track, Some(&beats)),
        None => Ok(()),
    }
}

/// Recomputes `position_beats` and loop `length_beats` on `beats`, the track's effective grid
/// (`grid_clear` and a gridless `grid_save_deck` hand it in). Without a grid `position_beats` and
/// memory loops' `length_beats` are null; a saved loop keeps its `length_beats`, the length the
/// engine plays it at once the track has a grid again.
pub(crate) fn rebeat(tx: &Tx, track: &str, beats: Option<&Beats>) -> Result<()> {
    let mut cues = load_cues(tx, track)?;
    if cues.is_empty() {
        return Ok(());
    }
    match beats {
        Some(beats) => apply_beats(&mut cues, beats),
        None => {
            for c in &mut cues {
                c.position_beats = None;
                if let (Some(l), false) = (c.loop_.as_mut(), c.kind == CueKind::Loop) {
                    l.length_beats = None;
                }
            }
        }
    }
    let mut stmt = tx.conn().prepare_cached("UPDATE cues SET position_beats = ?2, loop_length_beats = ?3 WHERE uid = ?1")?;
    for c in &cues {
        stmt.execute(params![c.uid, c.position_beats, c.loop_.and_then(|l| l.length_beats)])?;
    }
    tx.area(Area::Cues);
    Ok(())
}

fn duration(tx: &Tx, track: &str) -> Result<Option<f64>> {
    Ok(tx.conn().query_row("SELECT duration_ms FROM tracks WHERE uid = ?1", [track], |r| r.get::<_, Option<i64>>(0))?.map(|d| d as f64))
}

impl Tx<'_> {
    pub fn cues_get(&self, input: &TrackArg) -> Result<Cues> {
        let track = self.resolve(&input.track)?;
        Ok(Cues { cues: load_cues(self, &track)?, track })
    }

    pub fn cues_put(&self, input: &Cues) -> Result<Cues> {
        self.require_write()?;
        let track = self.resolve(&input.track)?;
        validate(&input.cues, duration(self, &track)?)?;
        let mut cues = input.cues.clone();
        if let Some(beats) = override_beats(self, &track)? {
            apply_beats(&mut cues, &beats);
        }
        replace(self, &track, &cues)?;
        self.cues_get(&TrackArg { track })
    }

    pub fn cues_save_deck(&self, input: &CuesSaveDeck) -> Result<Cues> {
        self.require_write()?;
        let track = self.resolve(&input.track)?;
        let event = &input.cues_changed;
        let stored = load_cues(self, &track)?;
        let find = |kind: CueKind, index: Option<u8>| stored.iter().find(|c| c.kind == kind && c.index == index).cloned();
        let fresh = |kind: CueKind, index: Option<u8>, ms: f64, beat: Option<f64>| Cue {
            uid: new_uid(),
            kind,
            index,
            name: String::new(),
            colour: None,
            position_ms: ms,
            position_beats: beat,
            loop_: None,
            active_loop: false,
        };
        let mut out: Vec<Cue> = Vec::new();

        let cp = event.cue_point;
        match find(CueKind::Cue, None) {
            Some(mut c) => {
                c.position_ms = cp.ms;
                c.position_beats = cp.beat;
                out.push(c);
            }
            None if cp.ms != 0.0 => out.push(fresh(CueKind::Cue, None, cp.ms, cp.beat)),
            None => {}
        }
        for h in &event.hot_cues {
            if !(1..=16).contains(&h.index) {
                return invalid("hot cue index must be 1-16");
            }
            let mut c = find(CueKind::Hot, Some(h.index)).unwrap_or_else(|| fresh(CueKind::Hot, Some(h.index), h.ms, h.beat));
            c.position_ms = h.ms;
            c.position_beats = h.beat;
            out.push(c);
        }
        if !event.saved_loops.is_empty() {
            let Some(grid) = &input.beat_grid else {
                return invalid("saved loops need the deck's beat_grid to compute their length");
            };
            let beats = Beats::from_beats(&grid.beats, grid.downbeat_index, grid.beats_per_bar.unwrap_or(4));
            for l in &event.saved_loops {
                if !(1..=8).contains(&l.index) || !(0.0625..=64.0).contains(&l.beats) {
                    return invalid("saved loop index must be 1-8 and beats 0.0625-64");
                }
                let mut c = find(CueKind::Loop, Some(l.index)).unwrap_or_else(|| fresh(CueKind::Loop, Some(l.index), l.start_ms, Some(l.start_beat)));
                c.position_ms = l.start_ms;
                c.position_beats = Some(l.start_beat);
                c.loop_ = Some(CueLoop { length_ms: beats.ms_at_beat(l.start_beat + l.beats) - beats.ms_at_beat(l.start_beat), length_beats: Some(l.beats) });
                out.push(c);
            }
        }
        out.extend(stored.iter().filter(|c| c.kind == CueKind::Memory).cloned());
        validate(&out, duration(self, &track)?)?;
        sort_cues(&mut out);
        replace(self, &track, &out)?;
        self.cues_get(&TrackArg { track })
    }

    pub fn cues_for_deck(&self, input: &TrackArg) -> Result<DeckCues> {
        let track = self.resolve(&input.track)?;
        let cues = load_cues(self, &track)?;
        Ok(DeckCues {
            cue_point: cues.iter().find(|c| c.kind == CueKind::Cue).map(|c| MsPosition { ms: c.position_ms }),
            hot_cues: cues
                .iter()
                .filter(|c| c.kind == CueKind::Hot)
                .filter_map(|c| c.index.map(|index| DeckLoadHotCue { index, position: MsPosition { ms: c.position_ms } }))
                .collect(),
            saved_loops: cues
                .iter()
                .filter(|c| c.kind == CueKind::Loop)
                .filter_map(|c| {
                    let beats = c.loop_.and_then(|l| l.length_beats)?;
                    Some(DeckLoadSavedLoop { index: c.index?, start: MsPosition { ms: c.position_ms }, beats })
                })
                .collect(),
        })
    }
}
