//! Pad grid presets (docs/library.md, Clips and pad grid presets).

use crate::error::{invalid, not_found, Result};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{check_uid, ms_to_rfc3339, now_ms};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

/// `pads_list` output.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PresetsOut {
    pub presets: Vec<PadPreset>,
}

fn quantize_str(q: Quantize) -> Result<String> {
    Ok(serde_json::to_value(q)?.as_str().unwrap_or("off").to_owned())
}

pub(crate) fn load_all(tx: &Tx) -> Result<Vec<PadPreset>> {
    let mut stmt = tx.conn().prepare_cached("SELECT uid, name, quantize, pads, created_at, updated_at FROM pad_presets ORDER BY name, uid")?;
    let rows = stmt.query_map([], |r| {
        let quantize: String = r.get(2)?;
        let pads: String = r.get(3)?;
        Ok(PadPreset {
            uid: r.get(0)?,
            name: r.get(1)?,
            quantize: serde_json::from_value(serde_json::Value::String(quantize)).unwrap_or(Quantize::Off),
            pads: serde_json::from_str(&pads).unwrap_or_default(),
            created_at: ms_to_rfc3339(r.get(4)?),
            updated_at: ms_to_rfc3339(r.get(5)?),
        })
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

/// Stores a preset's pads (also used when a clip is deleted).
pub(crate) fn store_pads(tx: &Tx, uid: &str, pads: &[Pad]) -> Result<()> {
    tx.conn().execute("UPDATE pad_presets SET pads = ?2, updated_at = ?3 WHERE uid = ?1", params![uid, serde_json::to_string(pads)?, now_ms()])?;
    Ok(())
}

impl Tx<'_> {
    pub fn pads_list(&self) -> Result<PresetsOut> {
        Ok(PresetsOut { presets: load_all(self)? })
    }

    pub fn pads_put(&self, input: &PadPreset) -> Result<PadPreset> {
        self.require_write()?;
        check_uid(&input.uid, "preset uid")?;
        if input.name.is_empty() || input.name.chars().count() > 64 {
            return invalid("preset names are 1-64 characters");
        }
        if input.pads.len() > 64 {
            return invalid("a preset has at most 64 pads");
        }
        let mut cells = HashSet::new();
        for p in &input.pads {
            if !(1..=8).contains(&p.row) || !(1..=8).contains(&p.column) {
                return invalid("pad rows and columns are 1-8");
            }
            if !cells.insert((p.row, p.column)) {
                return invalid(format!("two pads at row {} column {}", p.row, p.column));
            }
            if p.gain_db.is_some_and(|g| !(-24.0..=24.0).contains(&g)) {
                return invalid("pad gain_db is -24 to 24");
            }
            let known: Option<String> = self.conn().prepare_cached("SELECT uid FROM clips WHERE uid = ?1")?.query_row([&p.clip], |r| r.get(0)).optional()?;
            if known.is_none() {
                return not_found(format!("no clip {}", p.clip));
            }
        }
        let now = now_ms();
        let created: Option<i64> = self.conn().query_row("SELECT created_at FROM pad_presets WHERE uid = ?1", [&input.uid], |r| r.get(0)).optional()?;
        self.conn().execute(
            "INSERT OR REPLACE INTO pad_presets (uid, name, quantize, pads, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![input.uid, input.name, quantize_str(input.quantize)?, serde_json::to_string(&input.pads)?, created.unwrap_or(now), now],
        )?;
        self.area(Area::PadPresets);
        load_all(self)?.into_iter().find(|p| p.uid == input.uid).map_or_else(|| not_found("preset vanished"), Ok)
    }

    pub fn pads_delete(&self, input: &UidArg) -> Result<Deleted> {
        self.require_write()?;
        let n = self.conn().execute("DELETE FROM pad_presets WHERE uid = ?1", [&input.uid])?;
        if n == 0 {
            return not_found(format!("no preset {}", input.uid));
        }
        self.area(Area::PadPresets);
        Ok(Deleted { deleted: n as u64 })
    }
}
