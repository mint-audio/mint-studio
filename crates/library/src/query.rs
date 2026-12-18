//! `tracks_query`: full-text search, rule filter, scope, sort, keyset paging and facets
//! (docs/library.md, Queries and rules).

use crate::error::{err, invalid, not_found, ErrorCode, Result};
use crate::rules::{compile, Sql, Strictness};
use crate::tracks::load_tracks;
use crate::tx::Tx;
use crate::types::*;
use crate::util::{camelot_string, fnv1a, fts_query, key_from_code};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rusqlite::types::Value;
use rusqlite::{params_from_iter, OptionalExtension};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const BM25: &str = "bm25(tracks_fts, 4.0, 3.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0)";

fn sort_column(field: SortField) -> &'static str {
    match field {
        SortField::Title => "t.f_title",
        SortField::Artist => "t.f_artist",
        SortField::Album => "t.f_album",
        SortField::Genre => "t.f_genre",
        SortField::Label => "t.f_label",
        SortField::Year => "t.eff_year",
        SortField::Bpm => "t.eff_bpm",
        SortField::Key => "t.eff_key",
        SortField::Energy => "t.energy",
        SortField::LoudnessLufs => "t.loudness_lufs",
        SortField::Rating => "t.rating",
        SortField::Colour => "t.colour",
        SortField::DurationS => "t.duration_ms",
        SortField::DateAdded => "t.added_at",
        SortField::LastPlayed => "t.last_played_at",
        SortField::PlayCount => "t.total_plays",
        // Relevance and position depend on the query; see `Plan`.
        SortField::Relevance => "0",
        SortField::Position => "0",
    }
}

/// `ORDER BY` terms for sort keys named `k0..` with nulls last, then `uid`.
fn order_by(sort: &[SortSpec], prefix: &str) -> String {
    let mut terms: Vec<String> = sort
        .iter()
        .enumerate()
        .flat_map(|(i, s)| {
            let dir = if s.dir == Dir::Asc { "ASC" } else { "DESC" };
            [format!("({prefix}k{i} IS NULL)"), format!("{prefix}k{i} {dir}")]
        })
        .collect();
    terms.push(format!("{prefix}uid ASC"));
    terms.join(", ")
}

/// The tracks a smart crate selects, as a subquery of uids.
pub(crate) fn smart_subquery(tx: &Tx, smart: &Smart, strictness: Strictness) -> Result<Sql> {
    let rules = compile(tx, &smart.rules, strictness)?;
    let Some(limit) = &smart.limit else {
        let mut sql = Sql::new("SELECT t.uid FROM tracks t WHERE ");
        sql.append(rules);
        return Ok(sql);
    };
    let mut keys = String::new();
    for (i, s) in limit.sort.iter().enumerate() {
        if matches!(s.field, SortField::Relevance | SortField::Position) {
            return err(ErrorCode::InvalidRule, "a smart crate limit cannot sort by relevance or position");
        }
        keys.push_str(&format!(", {} AS k{i}", sort_column(s.field)));
    }
    let mut sql = Sql::new(format!("SELECT uid FROM (SELECT t.uid AS uid{keys} FROM tracks t WHERE "));
    sql.append(rules);
    sql.push(&format!(") ORDER BY {} LIMIT {}", order_by(&limit.sort, ""), limit.count));
    Ok(sql)
}

pub(crate) fn load_smart(tx: &Tx, uid: &str) -> Result<Option<Smart>> {
    let row: Option<(Option<String>, Option<String>)> =
        tx.conn().prepare_cached("SELECT rules, \"limit\" FROM crate_nodes WHERE uid = ?1 AND kind = 'smart'")?.query_row([uid], |r| Ok((r.get(0)?, r.get(1)?))).optional()?;
    Ok(match row {
        Some((Some(rules), limit)) => Some(Smart { rules: serde_json::from_str(&rules)?, limit: limit.map(|l| serde_json::from_str(&l)).transpose()? }),
        _ => None,
    })
}

/// Distinct tracks of every crate and smart crate below a folder, as a subquery of uids.
pub(crate) fn folder_subquery(tx: &Tx, folder: &str) -> Result<Sql> {
    let mut stmt = tx.conn().prepare_cached(
        "WITH RECURSIVE below(uid, kind) AS (SELECT uid, kind FROM crate_nodes WHERE parent = ?1
           UNION ALL SELECT n.uid, n.kind FROM crate_nodes n JOIN below b ON n.parent = b.uid)
         SELECT uid, kind FROM below WHERE kind <> 'folder' ORDER BY uid",
    )?;
    let nodes: Vec<(String, String)> = stmt.query_map([folder], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
    let crates: Vec<Value> = nodes.iter().filter(|(_, k)| k == "crate").map(|(u, _)| Value::Text(u.clone())).collect();
    let mut sql = Sql::with(format!("SELECT DISTINCT track FROM crate_entries WHERE crate IN ({})", vec!["?"; crates.len()].join(", ")), crates);
    for (uid, kind) in &nodes {
        if kind == "smart" {
            if let Some(smart) = load_smart(tx, uid)? {
                sql.push(" UNION SELECT uid FROM (");
                sql.append(smart_subquery(tx, &smart, Strictness::Lenient)?);
                sql.push(")");
            }
        }
    }
    Ok(sql)
}

/// The FROM/WHERE part of a query and its sort keys.
struct Plan {
    from: Sql,
    conditions: Vec<Sql>,
    sort: Vec<SortSpec>,
    keys: Vec<String>,
}

impl Plan {
    /// `SELECT t.id AS rid, t.uid AS uid, k0.. FROM … WHERE …`.
    fn select(&self) -> Sql {
        let keys: String = self.keys.iter().enumerate().map(|(i, k)| format!(", {k} AS k{i}")).collect();
        let mut sql = Sql::new(format!("SELECT t.id AS rid, t.uid AS uid{keys} FROM "));
        sql.append(self.from.clone());
        if !self.conditions.is_empty() {
            sql.push(" WHERE ");
            for (i, c) in self.conditions.iter().enumerate() {
                if i > 0 {
                    sql.push(" AND ");
                }
                sql.append(c.clone());
            }
        }
        sql
    }
}

#[derive(Debug, Serialize, Deserialize)]
struct Cursor {
    h: String,
    k: Vec<CursorKey>,
    u: String,
}

/// One sort key in a cursor, kept exactly: a REAL travels as its IEEE-754 bits,
/// so the keyset compares against the very value the row holds.
#[derive(Debug, Serialize, Deserialize)]
enum CursorKey {
    #[serde(rename = "n")]
    Null,
    #[serde(rename = "i")]
    Integer(i64),
    #[serde(rename = "r")]
    Real(String),
    #[serde(rename = "t")]
    Text(String),
}

impl CursorKey {
    fn from_sql(v: Value) -> CursorKey {
        match v {
            Value::Null | Value::Blob(_) => CursorKey::Null,
            Value::Integer(i) => CursorKey::Integer(i),
            Value::Real(f) => CursorKey::Real(format!("{:016x}", f.to_bits())),
            Value::Text(s) => CursorKey::Text(s),
        }
    }

    fn to_sql(&self) -> Result<Value> {
        Ok(match self {
            CursorKey::Null => Value::Null,
            CursorKey::Integer(i) => Value::Integer(*i),
            CursorKey::Real(bits) => match u64::from_str_radix(bits, 16) {
                Ok(b) if bits.len() == 16 => Value::Real(f64::from_bits(b)),
                _ => return err(ErrorCode::InvalidCursor, "the cursor is not valid"),
            },
            CursorKey::Text(s) => Value::Text(s.clone()),
        })
    }
}

fn query_hash(q: &Query) -> Result<String> {
    let canonical = Query { cursor: None, facets: None, limit: 1, ..q.clone() };
    Ok(format!("{:016x}", fnv1a(serde_json::to_string(&canonical)?.as_bytes())))
}

fn sql_to_json(v: Value) -> serde_json::Value {
    match v {
        Value::Null => serde_json::Value::Null,
        Value::Integer(i) => i.into(),
        Value::Real(f) => serde_json::Number::from_f64(f).map(serde_json::Value::Number).unwrap_or(serde_json::Value::Null),
        Value::Text(s) => s.into(),
        Value::Blob(_) => serde_json::Value::Null,
    }
}

/// Rows strictly after the cursor in the sort order (nulls last in both directions).
fn keyset(sort: &[SortSpec], cursor: &Cursor) -> Result<Sql> {
    let mut alternatives = Vec::new();
    let mut equal_prefix: Vec<Sql> = Vec::new();
    for (i, (s, v)) in sort.iter().zip(&cursor.k).enumerate() {
        let k = format!("q.k{i}");
        let v = v.to_sql()?;
        let (after, equal) = if v == Value::Null {
            (None, Sql::new(format!("{k} IS NULL")))
        } else {
            let op = if s.dir == Dir::Asc { ">" } else { "<" };
            (Some(Sql::with(format!("({k} IS NULL OR {k} {op} ?)"), vec![v.clone()])), Sql::with(format!("{k} = ?"), vec![v]))
        };
        if let Some(after) = after {
            let mut alt = equal_prefix.clone();
            alt.push(after);
            alternatives.push(alt);
        }
        equal_prefix.push(equal);
    }
    let mut last = equal_prefix;
    last.push(Sql::with("q.uid > ?", vec![Value::Text(cursor.u.clone())]));
    alternatives.push(last);
    let mut out = Sql::new("(");
    for (i, alt) in alternatives.into_iter().enumerate() {
        if i > 0 {
            out.push(" OR ");
        }
        out.push("(");
        for (j, part) in alt.into_iter().enumerate() {
            if j > 0 {
                out.push(" AND ");
            }
            out.append(part);
        }
        out.push(")");
    }
    out.push(")");
    Ok(out)
}

fn facet_value(field: FacetField, v: Value) -> serde_json::Value {
    match (field, v) {
        (_, Value::Null) => serde_json::Value::Null,
        (FacetField::Key, Value::Integer(code)) => key_from_code(code).map(|k| camelot_string(k).into()).unwrap_or(serde_json::Value::Null),
        (FacetField::Colour, Value::Integer(i)) => Colour::from_index(i).map(|c| c.name().into()).unwrap_or(serde_json::Value::Null),
        (_, v) => sql_to_json(v),
    }
}

fn facet_sql(field: FacetField) -> &'static str {
    match field {
        FacetField::Artist => "SELECT nullif(t.eff_artist, '') AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Genre => "SELECT t.eff_genre AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Label => "SELECT t.eff_label AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Year => "SELECT t.eff_year AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Bpm => "SELECT CAST(t.eff_bpm AS INTEGER) AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Key => "SELECT t.eff_key AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Rating => "SELECT t.rating AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Colour => "SELECT t.colour AS v, count(*) AS c FROM m JOIN tracks t ON t.id = m.rid GROUP BY v",
        FacetField::Tag => "SELECT tt.tag AS v, count(*) AS c FROM m JOIN track_tags tt ON tt.track = m.uid GROUP BY v",
        FacetField::Source => "SELECT l.plugin_id AS v, count(DISTINCT l.track) AS c FROM m JOIN track_locations l ON l.track = m.uid GROUP BY v",
    }
}

impl Tx<'_> {
    fn plan(&self, q: &Query) -> Result<Plan> {
        let mut from = Sql::new("tracks t");
        let mut conditions = Vec::new();
        let mut position: Option<&'static str> = None;

        if let Some(text) = &q.text {
            let n = text.chars().count();
            if n == 0 || n > 256 {
                return invalid("search text is 1-256 characters");
            }
            from.push(" JOIN tracks_fts ON tracks_fts.rowid = t.id");
            conditions.push(Sql::with("tracks_fts MATCH ?", vec![Value::Text(fts_query(text)?)]));
        }
        match &q.scope {
            None => {}
            Some(Scope::Crate { crate_ }) => {
                let kind: Option<String> = self.conn().query_row("SELECT kind FROM crate_nodes WHERE uid = ?1", [crate_], |r| r.get(0)).optional()?;
                match kind.as_deref() {
                    None => return not_found(format!("no crate {crate_}")),
                    Some("crate") => {
                        from.push(" JOIN crate_entries ce ON ce.track = t.uid AND ce.crate = ?");
                        from.params.push(Value::Text(crate_.clone()));
                        position = Some("ce.position");
                    }
                    Some("smart") => {
                        let Some(smart) = load_smart(self, crate_)? else { return not_found(format!("no crate {crate_}")) };
                        if smart.limit.is_none() {
                            conditions.push(compile(self, &smart.rules, Strictness::Lenient)?);
                        } else {
                            let mut c = Sql::new("t.uid IN (");
                            c.append(smart_subquery(self, &smart, Strictness::Lenient)?);
                            c.push(")");
                            conditions.push(c);
                        }
                    }
                    Some(_) => {
                        let mut c = Sql::new("t.uid IN (");
                        c.append(folder_subquery(self, crate_)?);
                        c.push(")");
                        conditions.push(c);
                    }
                }
            }
            Some(Scope::HistorySession { history_session }) => {
                let known: Option<String> = self.conn().query_row("SELECT uid FROM history_sessions WHERE uid = ?1", [history_session], |r| r.get(0)).optional()?;
                if known.is_none() {
                    return not_found(format!("no history session {history_session}"));
                }
                from.push(" JOIN (SELECT track, min(started_at) AS first FROM history_plays WHERE session = ? AND counted = 1 GROUP BY track) hp ON hp.track = t.uid");
                from.params.push(Value::Text(history_session.clone()));
                position = Some("hp.first");
            }
            Some(Scope::Source { source }) => {
                conditions.push(Sql::with("EXISTS (SELECT 1 FROM track_locations l WHERE l.track = t.uid AND l.plugin_id = ?)", vec![Value::Text(source.clone())]));
            }
            Some(Scope::Tracks { tracks }) => {
                if tracks.is_empty() || tracks.len() > 10_000 {
                    return invalid("a tracks scope names 1-10000 tracks");
                }
                let mut resolved = Vec::with_capacity(tracks.len());
                for u in tracks {
                    if let Some(u) = self.try_resolve(u)? {
                        resolved.push(u);
                    }
                }
                conditions.push(Sql::with("t.uid IN (SELECT value FROM json_each(?))", vec![Value::Text(serde_json::to_string(&resolved)?)]));
            }
        }
        if let Some(filter) = &q.filter {
            conditions.push(compile(self, filter, Strictness::Strict)?);
        }

        let sort = match &q.sort {
            Some(s) if !s.is_empty() => s.clone(),
            _ if q.text.is_some() => vec![SortSpec { field: SortField::Relevance, dir: Dir::Desc }],
            _ if position.is_some() => vec![SortSpec { field: SortField::Position, dir: Dir::Asc }],
            _ => vec![SortSpec { field: SortField::DateAdded, dir: Dir::Desc }],
        };
        if sort.len() > 3 {
            return invalid("at most 3 sort fields");
        }
        let mut keys = Vec::new();
        for s in &sort {
            keys.push(match s.field {
                SortField::Relevance if q.text.is_none() => return err(ErrorCode::InvalidQuery, "relevance sort needs search text"),
                SortField::Relevance => format!("(-{BM25})"),
                SortField::Position => match position {
                    Some(p) => p.to_owned(),
                    None => return err(ErrorCode::InvalidQuery, "position sort needs a crate or history scope"),
                },
                f => sort_column(f).to_owned(),
            });
        }
        Ok(Plan { from, conditions, sort, keys })
    }

    pub fn tracks_query(&self, q: &Query) -> Result<Page> {
        if !(1..=500).contains(&q.limit) {
            return invalid("limit is 1-500");
        }
        let plan = self.plan(q)?;
        let hash = query_hash(q)?;
        let cursor = match &q.cursor {
            None => None,
            Some(c) => {
                let bytes = URL_SAFE_NO_PAD.decode(c).or_else(|_| err(ErrorCode::InvalidCursor, "the cursor is not valid"))?;
                let cursor: Cursor = serde_json::from_slice(&bytes).or_else(|_| err(ErrorCode::InvalidCursor, "the cursor is not valid"))?;
                if cursor.h != hash || cursor.k.len() != plan.sort.len() {
                    return err(ErrorCode::InvalidCursor, "the cursor belongs to a different query");
                }
                Some(cursor)
            }
        };
        let base = plan.select();

        // The page.
        let mut page_sql = Sql::new("SELECT q.uid");
        for i in 0..plan.keys.len() {
            page_sql.push(&format!(", q.k{i}"));
        }
        page_sql.push(" FROM (");
        page_sql.append(base.clone());
        page_sql.push(") q");
        if let Some(c) = &cursor {
            page_sql.push(" WHERE ");
            page_sql.append(keyset(&plan.sort, c)?);
        }
        page_sql.push(&format!(" ORDER BY {} LIMIT {}", order_by(&plan.sort, "q."), q.limit + 1));
        let mut stmt = self.conn().prepare(&page_sql.text)?;
        let nkeys = plan.keys.len();
        let mut rows: Vec<(String, Vec<Value>)> = stmt
            .query_map(params_from_iter(page_sql.params.iter()), |r| {
                let uid: String = r.get(0)?;
                let keys = (0..nkeys).map(|i| r.get::<_, Value>(i + 1)).collect::<rusqlite::Result<Vec<_>>>()?;
                Ok((uid, keys))
            })?
            .collect::<rusqlite::Result<_>>()?;
        let more = rows.len() > q.limit as usize;
        rows.truncate(q.limit as usize);
        let next = match (more, rows.last()) {
            (true, Some((uid, keys))) => {
                let c = Cursor { h: hash, k: keys.iter().cloned().map(CursorKey::from_sql).collect(), u: uid.clone() };
                Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&c)?))
            }
            _ => None,
        };

        // Total, and facets on the first page.
        let wanted: Vec<FacetField> = match (&cursor, &q.facets) {
            (None, Some(f)) => {
                let mut f = f.clone();
                f.sort();
                f.dedup();
                f
            }
            _ => Vec::new(),
        };
        let mut agg = Sql::new("WITH m AS MATERIALIZED (");
        agg.append(base);
        agg.push(") SELECT '', NULL, count(*) FROM m");
        for (i, f) in wanted.iter().enumerate() {
            agg.push(&format!(" UNION ALL SELECT * FROM (SELECT '{i}', v, c FROM ({}) ORDER BY c DESC, v ASC LIMIT 200)", facet_sql(*f)));
        }
        let mut stmt = self.conn().prepare(&agg.text)?;
        let mut total = 0u64;
        let mut facets: BTreeMap<FacetField, Vec<FacetValue>> = wanted.iter().map(|f| (*f, Vec::new())).collect();
        let agg_rows = stmt.query_map(params_from_iter(agg.params.iter()), |r| Ok((r.get::<_, String>(0)?, r.get::<_, Value>(1)?, r.get::<_, i64>(2)?)))?;
        for row in agg_rows {
            let (which, value, count) = row?;
            if which.is_empty() {
                total = count.max(0) as u64;
            } else if let Some(field) = which.parse::<usize>().ok().and_then(|i| wanted.get(i)) {
                if count > 0 {
                    facets.entry(*field).or_default().push(FacetValue { value: facet_value(*field, value), count: count as u64 });
                }
            }
        }

        let uids: Vec<String> = rows.into_iter().map(|(u, _)| u).collect();
        Ok(Page {
            revision: self.revision()?,
            total,
            tracks: load_tracks(self, &uids)?,
            next,
            facets: if cursor.is_none() && q.facets.is_some() { Some(facets) } else { None },
        })
    }
}
