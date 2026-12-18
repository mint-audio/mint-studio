//! Sets: named automix arrangements stored verbatim (docs/library.md, Sets).

use crate::error::{invalid, not_found, Result};
use crate::tx::Tx;
use crate::types::*;
use crate::util::{check_uid, ms_to_rfc3339, now_ms};
use jsonschema::{Resource, Validator};
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::sync::OnceLock;

/// One entry of `sets_list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetSummary {
    pub uid: String,
    pub name: String,
    pub updated_at: String,
}

/// `sets_list` output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetsOut {
    pub sets: Vec<SetSummary>,
}

/// The `automix-arrangement` schema with the schema it refers to.
fn arrangement_schema() -> Option<&'static Validator> {
    static VALIDATOR: OnceLock<Option<Validator>> = OnceLock::new();
    VALIDATOR
        .get_or_init(|| {
            let arrangement: serde_json::Value = serde_json::from_str(include_str!("../../../schemas/automix-arrangement.schema.json")).ok()?;
            let cache_ref: serde_json::Value = serde_json::from_str(include_str!("../../../schemas/engine-cache-ref.schema.json")).ok()?;
            let uri = cache_ref["$id"].as_str()?.to_owned();
            jsonschema::options().with_resource(&uri, Resource::from_contents(cache_ref).ok()?).build(&arrangement).ok()
        })
        .as_ref()
}

fn check_arrangement(arrangement: &serde_json::Value) -> Result<()> {
    let Some(validator) = arrangement_schema() else { return invalid("the automix-arrangement schema did not compile") };
    if let Some(e) = validator.iter_errors(arrangement).next() {
        return invalid(format!("arrangement: {e} at {}", e.instance_path));
    }
    if arrangement.get("preview").is_some() {
        return invalid("a transition preview is never saved as a set");
    }
    Ok(())
}

impl Tx<'_> {
    pub fn sets_list(&self) -> Result<SetsOut> {
        let mut stmt = self.conn().prepare_cached("SELECT uid, name, updated_at FROM sets ORDER BY updated_at DESC, uid")?;
        let sets = stmt.query_map([], |r| Ok(SetSummary { uid: r.get(0)?, name: r.get(1)?, updated_at: ms_to_rfc3339(r.get(2)?) }))?.collect::<rusqlite::Result<_>>()?;
        Ok(SetsOut { sets })
    }

    pub fn sets_get(&self, input: &UidArg) -> Result<LibrarySet> {
        self.conn()
            .query_row("SELECT uid, name, arrangement, created_at, updated_at FROM sets WHERE uid = ?1", [&input.uid], |r| {
                let arrangement: String = r.get(2)?;
                Ok(LibrarySet {
                    uid: r.get(0)?,
                    name: r.get(1)?,
                    arrangement: serde_json::from_str(&arrangement).unwrap_or(serde_json::Value::Null),
                    created_at: ms_to_rfc3339(r.get(3)?),
                    updated_at: ms_to_rfc3339(r.get(4)?),
                })
            })
            .optional()?
            .map_or_else(|| not_found(format!("no set {}", input.uid)), Ok)
    }

    pub fn sets_put(&self, input: &LibrarySet) -> Result<LibrarySet> {
        self.require_write()?;
        check_uid(&input.uid, "set uid")?;
        if input.name.is_empty() || input.name.chars().count() > 128 {
            return invalid("set names are 1-128 characters");
        }
        check_arrangement(&input.arrangement)?;
        let now = now_ms();
        let created: Option<i64> = self.conn().query_row("SELECT created_at FROM sets WHERE uid = ?1", [&input.uid], |r| r.get(0)).optional()?;
        self.conn().execute(
            "INSERT OR REPLACE INTO sets (uid, name, arrangement, created_at, updated_at) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![input.uid, input.name, input.arrangement.to_string(), created.unwrap_or(now), now],
        )?;
        self.area(Area::Sets);
        self.sets_get(&UidArg { uid: input.uid.clone() })
    }

    pub fn sets_delete(&self, input: &UidArg) -> Result<Deleted> {
        self.require_write()?;
        let n = self.conn().execute("DELETE FROM sets WHERE uid = ?1", [&input.uid])?;
        if n == 0 {
            return not_found(format!("no set {}", input.uid));
        }
        self.area(Area::Sets);
        Ok(Deleted { deleted: n as u64 })
    }
}
