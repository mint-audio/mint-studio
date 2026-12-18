//! Folders, crates and smart crates (docs/library.md, Crates and folders).

use crate::error::{err, invalid, not_found, ErrorCode, Result};
use crate::query::{folder_subquery, load_smart, smart_subquery};
use crate::rules::{compile, Strictness};
use crate::tx::Tx;
use crate::types::*;
use crate::util::new_uid;
use rusqlite::{params, params_from_iter, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// `crates_create` input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateCreate {
    pub parent: Option<String>,
    pub kind: NodeKind,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart: Option<Smart>,
}

/// `crates_update` input. `parent: null` moves a node to the top level.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CrateUpdate {
    pub uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "double_option")]
    pub parent: Option<Option<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart: Option<Smart>,
}

/// `crates_add` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CratesAdd {
    #[serde(rename = "crate")]
    pub crate_: String,
    pub tracks: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}

/// `crates_add` output.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CratesAddResult {
    pub added: u64,
    pub already_present: u64,
}

/// `crates_remove` and `crates_reorder` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CratesRemove {
    #[serde(rename = "crate")]
    pub crate_: String,
    pub tracks: Vec<String>,
}

struct NodeRow {
    uid: String,
    parent: Option<String>,
    kind: NodeKind,
    name: String,
    position: u32,
    rules: Option<String>,
    limit: Option<String>,
}

fn node_row(tx: &Tx, uid: &str) -> Result<NodeRow> {
    tx.conn()
        .query_row("SELECT uid, parent, kind, name, position, rules, \"limit\" FROM crate_nodes WHERE uid = ?1", [uid], |r| {
            let kind: String = r.get(2)?;
            Ok(NodeRow { uid: r.get(0)?, parent: r.get(1)?, kind: NodeKind::parse(&kind), name: r.get(3)?, position: r.get(4)?, rules: r.get(5)?, limit: r.get(6)? })
        })
        .optional()?
        .map_or_else(|| not_found(format!("no crate {uid}")), Ok)
}

fn node_count(tx: &Tx, n: &NodeRow) -> Result<u64> {
    let sql = match n.kind {
        NodeKind::Crate => return Ok(tx.conn().query_row("SELECT count(*) FROM crate_entries WHERE crate = ?1", [&n.uid], |r| r.get::<_, i64>(0))? as u64),
        NodeKind::Smart => match load_smart(tx, &n.uid)? {
            Some(smart) => smart_subquery(tx, &smart, Strictness::Lenient)?,
            None => return Ok(0),
        },
        NodeKind::Folder => folder_subquery(tx, &n.uid)?,
    };
    let count: i64 = tx.conn().query_row(&format!("SELECT count(*) FROM ({})", sql.text), params_from_iter(sql.params.iter()), |r| r.get(0))?;
    Ok(count as u64)
}

fn to_node(tx: &Tx, n: NodeRow) -> Result<CrateNode> {
    let count = node_count(tx, &n)?;
    let smart = match (&n.kind, &n.rules) {
        (NodeKind::Smart, Some(rules)) => Some(Smart { rules: serde_json::from_str(rules)?, limit: n.limit.as_deref().map(serde_json::from_str).transpose()? }),
        _ => None,
    };
    Ok(CrateNode { uid: n.uid, parent: n.parent, kind: n.kind, name: n.name, position: n.position, count, smart })
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.chars().count() > 128 {
        return invalid("crate names are 1-128 characters");
    }
    Ok(())
}

fn check_smart(tx: &Tx, kind: NodeKind, smart: Option<&Smart>) -> Result<()> {
    match (kind, smart) {
        (NodeKind::Smart, Some(s)) => {
            if let Some(l) = &s.limit {
                if !(1..=10_000).contains(&l.count) || l.sort.len() > 3 {
                    return invalid("a smart crate limit keeps 1-10000 tracks and sorts by at most 3 fields");
                }
            }
            compile(tx, &s.rules, Strictness::Strict)?;
            smart_subquery(tx, s, Strictness::Strict)?;
            Ok(())
        }
        (NodeKind::Smart, None) => invalid("a smart crate needs rules"),
        (_, Some(_)) => invalid("only smart crates have rules"),
        (_, None) => Ok(()),
    }
}

fn check_parent(tx: &Tx, parent: Option<&str>) -> Result<()> {
    if let Some(p) = parent {
        if node_row(tx, p)?.kind != NodeKind::Folder {
            return err(ErrorCode::NotAFolder, format!("{p} is not a folder"));
        }
    }
    Ok(())
}

fn check_clash(tx: &Tx, parent: Option<&str>, name: &str, except: Option<&str>) -> Result<()> {
    let mut stmt = tx.conn().prepare_cached("SELECT uid, name FROM crate_nodes WHERE parent IS ?1")?;
    let rows: Vec<(String, String)> = stmt.query_map([parent], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let lower = name.to_lowercase();
    if rows.iter().any(|(u, n)| Some(u.as_str()) != except && n.to_lowercase() == lower) {
        return err(ErrorCode::DuplicateName, format!("{name:?} already exists in this folder"));
    }
    Ok(())
}

/// Puts `uid` at `position` among the children of `parent` and renumbers them densely.
fn place(tx: &Tx, parent: Option<&str>, uid: &str, position: Option<u32>) -> Result<()> {
    let mut order: Vec<String> = tx
        .conn()
        .prepare_cached("SELECT uid FROM crate_nodes WHERE parent IS ?1 AND uid <> ?2 ORDER BY position, uid")?
        .query_map(params![parent, uid], |r| r.get(0))?
        .collect::<rusqlite::Result<_>>()?;
    let at = position.map(|p| (p as usize).min(order.len())).unwrap_or(order.len());
    order.insert(at, uid.to_owned());
    renumber(tx, &order)
}

fn renumber(tx: &Tx, order: &[String]) -> Result<()> {
    let mut stmt = tx.conn().prepare_cached("UPDATE crate_nodes SET position = ?2 WHERE uid = ?1 AND position <> ?2")?;
    for (i, u) in order.iter().enumerate() {
        stmt.execute(params![u, i as i64])?;
    }
    Ok(())
}

fn densify_children(tx: &Tx, parent: Option<&str>) -> Result<()> {
    let order: Vec<String> =
        tx.conn().prepare_cached("SELECT uid FROM crate_nodes WHERE parent IS ?1 ORDER BY position, uid")?.query_map([parent], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    renumber(tx, &order)
}

/// Renumbers a crate's entries 0..n-1 in their current order.
pub(crate) fn densify_entries(tx: &Tx, crate_uid: &str) -> Result<()> {
    tx.conn().prepare_cached(
        "WITH r AS (SELECT track, row_number() OVER (ORDER BY position, track) - 1 AS p FROM crate_entries WHERE crate = ?1)
         UPDATE crate_entries SET position = r.p FROM r WHERE crate_entries.crate = ?1 AND crate_entries.track = r.track AND crate_entries.position <> r.p",
    )?
    .execute([crate_uid])?;
    Ok(())
}

fn entries(tx: &Tx, crate_uid: &str) -> Result<Vec<String>> {
    Ok(tx.conn().prepare_cached("SELECT track FROM crate_entries WHERE crate = ?1 ORDER BY position")?.query_map([crate_uid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

fn require_crate(tx: &Tx, uid: &str) -> Result<()> {
    if node_row(tx, uid)?.kind != NodeKind::Crate {
        return invalid(format!("{uid} is not a crate; only crates hold tracks by hand"));
    }
    Ok(())
}

pub(crate) fn set_entries(tx: &Tx, crate_uid: &str, order: &[String]) -> Result<()> {
    tx.conn().execute("DELETE FROM crate_entries WHERE crate = ?1", [crate_uid])?;
    let mut stmt = tx.conn().prepare_cached("INSERT INTO crate_entries (crate, track, position) VALUES (?1, ?2, ?3)")?;
    for (i, t) in order.iter().enumerate() {
        stmt.execute(params![crate_uid, t, i as i64])?;
    }
    Ok(())
}

impl Tx<'_> {
    pub fn crates_tree(&self) -> Result<CrateTree> {
        let rows: Vec<NodeRow> = self
            .conn()
            .prepare_cached("SELECT uid, parent, kind, name, position, rules, \"limit\" FROM crate_nodes ORDER BY position, uid")?
            .query_map([], |r| {
                let kind: String = r.get(2)?;
                Ok(NodeRow { uid: r.get(0)?, parent: r.get(1)?, kind: NodeKind::parse(&kind), name: r.get(3)?, position: r.get(4)?, rules: r.get(5)?, limit: r.get(6)? })
            })?
            .collect::<rusqlite::Result<_>>()?;
        let mut children: HashMap<Option<String>, Vec<NodeRow>> = HashMap::new();
        for r in rows {
            children.entry(r.parent.clone()).or_default().push(r);
        }
        // Depth-first, siblings by position.
        let mut nodes = Vec::new();
        let mut stack: Vec<NodeRow> = children.remove(&None).unwrap_or_default().into_iter().rev().collect();
        while let Some(n) = stack.pop() {
            if let Some(kids) = children.remove(&Some(n.uid.clone())) {
                stack.extend(kids.into_iter().rev());
            }
            nodes.push(to_node(self, n)?);
        }
        Ok(CrateTree { revision: self.revision()?, nodes })
    }

    pub fn crates_create(&self, input: &CrateCreate) -> Result<CrateNode> {
        self.require_write()?;
        check_name(&input.name)?;
        check_parent(self, input.parent.as_deref())?;
        check_smart(self, input.kind, input.smart.as_ref())?;
        check_clash(self, input.parent.as_deref(), &input.name, None)?;
        let uid = new_uid();
        self.conn().execute(
            "INSERT INTO crate_nodes (uid, parent, kind, name, position, rules, \"limit\") VALUES (?1, ?2, ?3, ?4, 2147483647, ?5, ?6)",
            params![
                uid,
                input.parent,
                input.kind.as_str(),
                input.name,
                input.smart.as_ref().map(|s| serde_json::to_string(&s.rules)).transpose()?,
                input.smart.as_ref().and_then(|s| s.limit.as_ref()).map(serde_json::to_string).transpose()?
            ],
        )?;
        place(self, input.parent.as_deref(), &uid, input.position)?;
        self.area(Area::Crates);
        to_node(self, node_row(self, &uid)?)
    }

    pub fn crates_update(&self, input: &CrateUpdate) -> Result<CrateNode> {
        self.require_write()?;
        let node = node_row(self, &input.uid)?;
        let name = input.name.clone().unwrap_or_else(|| node.name.clone());
        check_name(&name)?;
        let parent = match &input.parent {
            Some(p) => p.clone(),
            None => node.parent.clone(),
        };
        if let Some(p) = &parent {
            let below: bool = self.conn().query_row(
                "WITH RECURSIVE up(uid, parent) AS (SELECT uid, parent FROM crate_nodes WHERE uid = ?1
                   UNION ALL SELECT n.uid, n.parent FROM crate_nodes n JOIN up ON n.uid = up.parent)
                 SELECT EXISTS (SELECT 1 FROM up WHERE uid = ?2)",
                params![p, input.uid],
                |r| r.get(0),
            )?;
            if below {
                return err(ErrorCode::Cycle, "a node cannot move under itself");
            }
        }
        check_parent(self, parent.as_deref())?;
        if input.smart.is_some() {
            check_smart(self, node.kind, input.smart.as_ref())?;
        }
        check_clash(self, parent.as_deref(), &name, Some(&input.uid))?;
        self.conn().execute("UPDATE crate_nodes SET name = ?2, parent = ?3 WHERE uid = ?1", params![input.uid, name, parent])?;
        if let Some(smart) = &input.smart {
            self.conn().execute(
                "UPDATE crate_nodes SET rules = ?2, \"limit\" = ?3 WHERE uid = ?1",
                params![input.uid, serde_json::to_string(&smart.rules)?, smart.limit.as_ref().map(serde_json::to_string).transpose()?],
            )?;
        }
        if parent != node.parent || input.position.is_some() {
            let position = input.position.or(if parent == node.parent { Some(node.position) } else { None });
            place(self, parent.as_deref(), &input.uid, position)?;
            if parent != node.parent {
                densify_children(self, node.parent.as_deref())?;
            }
        }
        self.area(Area::Crates);
        to_node(self, node_row(self, &input.uid)?)
    }

    pub fn crates_delete(&self, input: &UidArg) -> Result<Deleted> {
        self.require_write()?;
        let node = node_row(self, &input.uid)?;
        let deleted: i64 = self.conn().query_row(
            "WITH RECURSIVE below(uid) AS (SELECT ?1 UNION ALL SELECT n.uid FROM crate_nodes n JOIN below b ON n.parent = b.uid) SELECT count(*) FROM below",
            [&input.uid],
            |r| r.get(0),
        )?;
        self.conn().execute("DELETE FROM crate_nodes WHERE uid = ?1", [&input.uid])?;
        densify_children(self, node.parent.as_deref())?;
        self.area(Area::Crates);
        Ok(Deleted { deleted: deleted as u64 })
    }

    pub fn crates_add(&self, input: &CratesAdd) -> Result<CratesAddResult> {
        self.require_write()?;
        require_crate(self, &input.crate_)?;
        let mut order = entries(self, &input.crate_)?;
        let mut present: HashSet<String> = order.iter().cloned().collect();
        let mut new = Vec::new();
        let mut already_present = 0;
        for t in &input.tracks {
            let uid = self.resolve(t)?;
            if present.insert(uid.clone()) {
                new.push(uid);
            } else {
                already_present += 1;
            }
        }
        if !new.is_empty() {
            let at = input.position.map(|p| (p as usize).min(order.len())).unwrap_or(order.len());
            let added = new.len();
            order.splice(at..at, new);
            set_entries(self, &input.crate_, &order)?;
            self.area(Area::Crates);
            return Ok(CratesAddResult { added: added as u64, already_present });
        }
        Ok(CratesAddResult { added: 0, already_present })
    }

    pub fn crates_remove(&self, input: &CratesRemove) -> Result<Removed> {
        self.require_write()?;
        require_crate(self, &input.crate_)?;
        let mut removed = 0;
        for t in &input.tracks {
            let uid = self.try_resolve(t)?.unwrap_or_else(|| t.clone());
            removed += self.conn().execute("DELETE FROM crate_entries WHERE crate = ?1 AND track = ?2", params![input.crate_, uid])? as u64;
        }
        if removed > 0 {
            densify_entries(self, &input.crate_)?;
            self.area(Area::Crates);
        }
        Ok(Removed { removed })
    }

    pub fn crates_reorder(&self, input: &CratesRemove) -> Result<Empty> {
        self.require_write()?;
        require_crate(self, &input.crate_)?;
        let current = entries(self, &input.crate_)?;
        let mut order = Vec::with_capacity(input.tracks.len());
        for t in &input.tracks {
            order.push(self.try_resolve(t)?.unwrap_or_else(|| t.clone()));
        }
        let a: HashSet<&String> = current.iter().collect();
        let b: HashSet<&String> = order.iter().collect();
        if a != b || order.len() != current.len() {
            return invalid("the new order must list exactly the crate's tracks");
        }
        if order != current {
            set_entries(self, &input.crate_, &order)?;
            self.area(Area::Crates);
        }
        Ok(Empty {})
    }
}
