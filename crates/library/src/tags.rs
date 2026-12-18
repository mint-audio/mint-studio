//! The tag catalog: categories and tags, rekordbox My Tag style (docs/library.md, Tracks).

use crate::error::{err, invalid, not_found, ErrorCode, Result};
use crate::tx::Tx;
use crate::types::*;
use crate::util::new_uid;
use rusqlite::{params, OptionalExtension};
use serde::{Deserialize, Serialize};

/// `tags_create_category` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CategoryCreate {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}

/// `tags_create` input.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagCreate {
    pub category: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}

/// `tags_update` input.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TagUpdate {
    pub uid: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub category: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub position: Option<u32>,
}

fn check_name(name: &str) -> Result<()> {
    if name.is_empty() || name.chars().count() > 64 {
        return invalid("tag and category names are 1-64 characters");
    }
    Ok(())
}

/// Names of a table's siblings (other than `except`), to refuse case-insensitive clashes.
fn clash(tx: &Tx, sql: &str, parent: Option<&str>, name: &str, except: Option<&str>) -> Result<()> {
    let mut stmt = tx.conn().prepare(sql)?;
    let rows: Vec<(String, String)> = match parent {
        Some(p) => stmt.query_map([p], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?,
        None => stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?,
    };
    let lower = name.to_lowercase();
    if rows.iter().any(|(uid, n)| Some(uid.as_str()) != except && n.to_lowercase() == lower) {
        return err(ErrorCode::DuplicateName, format!("{name:?} already exists here"));
    }
    Ok(())
}

/// The sibling filter (`?1` is the parent, NULL for a table without one).
fn siblings<'a>(parent_col: Option<(&str, &'a str)>) -> (String, Option<&'a str>) {
    match parent_col {
        Some((col, value)) => (format!("{col} = ?1"), Some(value)),
        None => ("?1 IS NULL".to_owned(), None),
    }
}

/// Moves one row to `position` among its siblings, keeping positions dense.
fn place(tx: &Tx, table: &str, parent_col: Option<(&str, &str)>, uid: &str, position: Option<u32>) -> Result<u32> {
    let (filter, parent) = siblings(parent_col);
    let mut stmt = tx.conn().prepare(&format!("SELECT uid FROM {table} WHERE {filter} AND uid <> ?2 ORDER BY position, uid"))?;
    let mut order: Vec<String> = stmt.query_map(params![parent, uid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let at = position.map(|p| (p as usize).min(order.len())).unwrap_or(order.len());
    order.insert(at, uid.to_owned());
    let mut update = tx.conn().prepare(&format!("UPDATE {table} SET position = ?2 WHERE uid = ?1 AND position IS NOT ?2"))?;
    for (i, u) in order.iter().enumerate() {
        update.execute(params![u, i as i64])?;
    }
    Ok(at as u32)
}

fn densify(tx: &Tx, table: &str, parent_col: Option<(&str, &str)>) -> Result<()> {
    let (filter, parent) = siblings(parent_col);
    let mut stmt = tx.conn().prepare(&format!("SELECT uid FROM {table} WHERE {filter} ORDER BY position, uid"))?;
    let order: Vec<String> = stmt.query_map([parent], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
    let mut update = tx.conn().prepare(&format!("UPDATE {table} SET position = ?2 WHERE uid = ?1 AND position IS NOT ?2"))?;
    for (i, u) in order.iter().enumerate() {
        update.execute(params![u, i as i64])?;
    }
    Ok(())
}

fn tag(tx: &Tx, uid: &str) -> Result<Tag> {
    tx.conn()
        .query_row("SELECT uid, name, position, (SELECT count(*) FROM track_tags WHERE tag = tags.uid) FROM tags WHERE uid = ?1", [uid], |r| {
            Ok(Tag { uid: r.get(0)?, name: r.get(1)?, position: r.get(2)?, count: r.get::<_, i64>(3)? as u64 })
        })
        .optional()?
        .map_or_else(|| not_found(format!("no tag {uid}")), Ok)
}

fn tracks_with_tags(tx: &Tx, sql: &str, uid: &str) -> Result<Vec<String>> {
    Ok(tx.conn().prepare(sql)?.query_map([uid], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
}

impl Tx<'_> {
    pub fn tags_catalog(&self) -> Result<TagCatalog> {
        let mut categories: Vec<TagCategory> = self
            .conn()
            .prepare_cached("SELECT uid, name, position FROM tag_categories ORDER BY position, uid")?
            .query_map([], |r| Ok(TagCategory { uid: r.get(0)?, name: r.get(1)?, position: r.get(2)?, tags: Vec::new() }))?
            .collect::<rusqlite::Result<_>>()?;
        let mut stmt = self.conn().prepare_cached(
            "SELECT t.category, t.uid, t.name, t.position, (SELECT count(*) FROM track_tags tt WHERE tt.tag = t.uid) FROM tags t ORDER BY t.category, t.position, t.uid",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, Tag { uid: r.get(1)?, name: r.get(2)?, position: r.get(3)?, count: r.get::<_, i64>(4)? as u64 })))?;
        for row in rows {
            let (category, t) = row?;
            if let Some(c) = categories.iter_mut().find(|c| c.uid == category) {
                c.tags.push(t);
            }
        }
        Ok(TagCatalog { categories })
    }

    pub fn tags_create_category(&self, input: &CategoryCreate) -> Result<TagCategory> {
        self.require_write()?;
        check_name(&input.name)?;
        let count: i64 = self.conn().query_row("SELECT count(*) FROM tag_categories", [], |r| r.get(0))?;
        if count >= 32 {
            return invalid("at most 32 tag categories");
        }
        clash(self, "SELECT uid, name FROM tag_categories", None, &input.name, None)?;
        let uid = new_uid();
        self.conn().execute("INSERT INTO tag_categories (uid, name, position) VALUES (?1, ?2, ?3)", params![uid, input.name, count])?;
        let position = place(self, "tag_categories", None, &uid, input.position)?;
        self.area(Area::Tags);
        Ok(TagCategory { uid, name: input.name.clone(), position, tags: Vec::new() })
    }

    pub fn tags_create(&self, input: &TagCreate) -> Result<Tag> {
        self.require_write()?;
        check_name(&input.name)?;
        let known: Option<String> = self.conn().query_row("SELECT uid FROM tag_categories WHERE uid = ?1", [&input.category], |r| r.get(0)).optional()?;
        if known.is_none() {
            return not_found(format!("no tag category {}", input.category));
        }
        let count: i64 = self.conn().query_row("SELECT count(*) FROM tags WHERE category = ?1", [&input.category], |r| r.get(0))?;
        if count >= 256 {
            return invalid("at most 256 tags per category");
        }
        clash(self, "SELECT uid, name FROM tags WHERE category = ?1", Some(&input.category), &input.name, None)?;
        let uid = new_uid();
        self.conn().execute("INSERT INTO tags (uid, category, name, position) VALUES (?1, ?2, ?3, ?4)", params![uid, input.category, input.name, count])?;
        place(self, "tags", Some(("category", &input.category)), &uid, input.position)?;
        self.area(Area::Tags);
        tag(self, &uid)
    }

    pub fn tags_update(&self, input: &TagUpdate) -> Result<Tag> {
        self.require_write()?;
        let (old_category, old_name): (String, String) = self
            .conn()
            .query_row("SELECT category, name FROM tags WHERE uid = ?1", [&input.uid], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?
            .map_or_else(|| not_found(format!("no tag {}", input.uid)), Ok)?;
        let category = input.category.clone().unwrap_or_else(|| old_category.clone());
        let name = input.name.clone().unwrap_or_else(|| old_name.clone());
        check_name(&name)?;
        if category != old_category {
            let known: Option<String> = self.conn().query_row("SELECT uid FROM tag_categories WHERE uid = ?1", [&category], |r| r.get(0)).optional()?;
            if known.is_none() {
                return not_found(format!("no tag category {category}"));
            }
        }
        clash(self, "SELECT uid, name FROM tags WHERE category = ?1", Some(&category), &name, Some(&input.uid))?;
        self.conn().execute("UPDATE tags SET category = ?2, name = ?3 WHERE uid = ?1", params![input.uid, category, name])?;
        if category != old_category || input.position.is_some() {
            place(self, "tags", Some(("category", &category)), &input.uid, input.position)?;
            densify(self, "tags", Some(("category", &old_category)))?;
        }
        if name != old_name {
            for track in tracks_with_tags(self, "SELECT track FROM track_tags WHERE tag = ?1", &input.uid)? {
                self.refresh_track(&track)?;
                self.updated(&track);
            }
        }
        self.area(Area::Tags);
        tag(self, &input.uid)
    }

    /// Deletes a tag, or a category with all its tags, and their assignments.
    pub fn tags_delete(&self, input: &UidArg) -> Result<Deleted> {
        self.require_write()?;
        let uid = &input.uid;
        let category: Option<String> = self.conn().query_row("SELECT category FROM tags WHERE uid = ?1", [uid], |r| r.get(0)).optional()?;
        let (tracks, deleted) = if let Some(category) = category {
            let tracks = tracks_with_tags(self, "SELECT track FROM track_tags WHERE tag = ?1", uid)?;
            self.conn().execute("DELETE FROM tags WHERE uid = ?1", [uid])?;
            densify(self, "tags", Some(("category", &category)))?;
            (tracks, 1)
        } else {
            let known: Option<String> = self.conn().query_row("SELECT uid FROM tag_categories WHERE uid = ?1", [uid], |r| r.get(0)).optional()?;
            if known.is_none() {
                return not_found(format!("no tag or category {uid}"));
            }
            let tracks = tracks_with_tags(self, "SELECT DISTINCT tt.track FROM track_tags tt JOIN tags t ON t.uid = tt.tag WHERE t.category = ?1", uid)?;
            let tags: i64 = self.conn().query_row("SELECT count(*) FROM tags WHERE category = ?1", [uid], |r| r.get(0))?;
            self.conn().execute("DELETE FROM tag_categories WHERE uid = ?1", [uid])?;
            densify(self, "tag_categories", None)?;
            (tracks, 1 + tags as u64)
        };
        for track in tracks {
            self.touch_track(&track)?;
        }
        self.area(Area::Tags);
        Ok(Deleted { deleted })
    }
}
