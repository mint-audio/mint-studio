//! Edit lists: named, non-destructive versions of a track (docs/library.md, Edit lists).

use crate::error::{invalid, not_found, Result};
use crate::grid::Beats;
use crate::grids::override_beats;
use crate::tx::Tx;
use crate::types::*;
use crate::util::{check_uid, ms_to_rfc3339, now_ms};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// `edits_list` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditListsOut {
    pub edit_lists: Vec<EditList>,
}

fn load(tx: &Tx, track: &str) -> Result<Vec<EditList>> {
    let mut stmt =
        tx.conn().prepare_cached("SELECT uid, track, name, position, beats_per_bar, regions, created_at, updated_at FROM edit_lists WHERE track = ?1 ORDER BY position, uid")?;
    let rows = stmt.query_map([track], |r| {
        let regions: String = r.get(5)?;
        Ok(EditList {
            uid: r.get(0)?,
            track: r.get(1)?,
            name: r.get(2)?,
            position: r.get(3)?,
            beats_per_bar: r.get(4)?,
            regions: serde_json::from_str(&regions).unwrap_or_default(),
            created_at: ms_to_rfc3339(r.get(6)?),
            updated_at: ms_to_rfc3339(r.get(7)?),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

fn renumber(tx: &Tx, order: &[String]) -> Result<()> {
    let mut stmt = tx.conn().prepare_cached("UPDATE edit_lists SET position = ?2 WHERE uid = ?1 AND position <> ?2")?;
    for (i, u) in order.iter().enumerate() {
        stmt.execute(params![u, i as i64])?;
    }
    Ok(())
}

/// Where the bars of the effective grid start: the override's beats, else the analysis grid's
/// `beats_per_bar` and `downbeat_index` from the summary.
enum Bars {
    Override(Beats),
    Analysis { beats_per_bar: u8, downbeat_index: u32 },
}

impl Bars {
    fn beats_per_bar(&self) -> u8 {
        match self {
            Bars::Override(b) => b.beats_per_bar,
            Bars::Analysis { beats_per_bar, .. } => *beats_per_bar,
        }
    }

    fn is_downbeat(&self, beat: u64) -> bool {
        match self {
            Bars::Override(b) => b.beat_in_bar(beat) == 1,
            Bars::Analysis { beats_per_bar, downbeat_index } => {
                beat >= u64::from(*downbeat_index) && (beat - u64::from(*downbeat_index)) % u64::from(*beats_per_bar) == 0
            }
        }
    }
}

/// Regions must lie on the effective grid's bars: `beats` whole bars and `source_beat` a downbeat.
fn check_regions(tx: &Tx, track: &str, edit: &EditList) -> Result<()> {
    if !(2..=12).contains(&edit.beats_per_bar) {
        return invalid("beats_per_bar must be 2-12");
    }
    if edit.regions.is_empty() || edit.regions.len() > 512 {
        return invalid("an edit list has 1-512 regions");
    }
    let bars = match override_beats(tx, track)? {
        Some(b) => Bars::Override(b),
        None => {
            let analysis: (Option<u8>, Option<u32>) =
                tx.conn().query_row("SELECT beats_per_bar, downbeat_index FROM tracks WHERE uid = ?1", [track], |r| Ok((r.get(0)?, r.get(1)?)))?;
            match analysis {
                (Some(beats_per_bar), Some(downbeat_index)) => Bars::Analysis { beats_per_bar, downbeat_index },
                _ => return invalid("the track has no beat grid to snap regions to"),
            }
        }
    };
    let bpb = bars.beats_per_bar();
    if edit.beats_per_bar != bpb {
        return invalid(format!("the edit list was snapped to {} beats per bar; the track's grid has {bpb}", edit.beats_per_bar));
    }
    for r in &edit.regions {
        if r.beats == 0 || r.beats % u64::from(bpb) != 0 {
            return invalid(format!("region at beat {} is not a whole number of bars", r.source_beat));
        }
        if !bars.is_downbeat(r.source_beat) {
            return invalid(format!("region start {} is not a downbeat", r.source_beat));
        }
    }
    Ok(())
}

impl Tx<'_> {
    pub fn edits_list(&self, input: &TrackArg) -> Result<EditListsOut> {
        let track = self.resolve(&input.track)?;
        Ok(EditListsOut { edit_lists: load(self, &track)? })
    }

    pub fn edits_put(&self, input: &EditList) -> Result<EditList> {
        self.require_write()?;
        check_uid(&input.uid, "edit list uid")?;
        let track = self.resolve(&input.track)?;
        if input.name.is_empty() || input.name.chars().count() > 64 {
            return invalid("edit list names are 1-64 characters");
        }
        check_regions(self, &track, input)?;
        let existing: Option<(String, i64)> =
            self.conn().query_row("SELECT track, created_at FROM edit_lists WHERE uid = ?1", [&input.uid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
        let now = now_ms();
        let created = match existing {
            Some((owner, _)) if owner != track => return invalid("an edit list cannot move to another track"),
            Some((_, created)) => created,
            None => now,
        };
        self.conn().execute(
            "INSERT OR REPLACE INTO edit_lists (uid, track, name, position, beats_per_bar, regions, created_at, updated_at)
             VALUES (?1, ?2, ?3, 2147483647, ?4, ?5, ?6, ?7)",
            params![input.uid, track, input.name, input.beats_per_bar, serde_json::to_string(&input.regions)?, created, now],
        )?;
        let mut order: Vec<String> = load(self, &track)?.into_iter().map(|e| e.uid).filter(|u| *u != input.uid).collect();
        let at = (input.position as usize).min(order.len());
        order.insert(at, input.uid.clone());
        renumber(self, &order)?;
        self.area(Area::Edits);
        self.touch_track(&track)?;
        load(self, &track)?.into_iter().find(|e| e.uid == input.uid).map_or_else(|| not_found("edit list vanished"), Ok)
    }

    pub fn edits_delete(&self, input: &UidArg) -> Result<Deleted> {
        self.require_write()?;
        let track: Option<String> = self.conn().query_row("SELECT track FROM edit_lists WHERE uid = ?1", [&input.uid], |r| r.get(0)).optional()?;
        let Some(track) = track else { return not_found(format!("no edit list {}", input.uid)) };
        self.conn().execute("DELETE FROM edit_lists WHERE uid = ?1", [&input.uid])?;
        let order: Vec<String> = load(self, &track)?.into_iter().map(|e| e.uid).collect();
        renumber(self, &order)?;
        self.area(Area::Edits);
        self.touch_track(&track)?;
        Ok(Deleted { deleted: 1 })
    }
}
