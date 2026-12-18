//! `library` scope commands that are not jobs: each maps its params onto the owner function its registry entry
//! `calls` and passes the owner's answer (or error) through.

use std::path::{Path, PathBuf};

use mint_studio_library::{ClipsImport, EnsureTrack, FileFacts, Library, SourceTrack, FILE_PLUGIN};
use serde_json::{json, Map, Value};

use super::ops::Ops;
use super::{absolute, facts, input, library_error, output, stems, HeadlessBackend};
use crate::backend::{BackendError, BackendResult, Call};
use crate::protocol::Domain;

/// Page size of library listings (the query schema's maximum).
pub(super) const PAGE: u64 = 500;

pub(super) fn run(backend: &HeadlessBackend, ops: &dyn Ops, call: &Call) -> BackendResult<Value> {
    let p = call.params;
    let get = |key: &str| p.get(key).cloned().unwrap_or(Value::Null);
    match call.spec.id.as_str() {
        "clip.list" => ops.call("clips_list", Value::Null),
        "clip.import" => {
            let library = outside(ops, call)?;
            let mut arg: ClipsImport = input(Domain::Library, p.clone())?;
            arg.path = absolute(&arg.path)?.to_string_lossy().into_owned();
            output(library.clips_import(&arg).map_err(|e| library_error(&e))?)
        }
        "clip.update" => ops.call("clips_update", p.clone()),
        "clip.delete" => output(outside(ops, call)?.clips_delete(&input(Domain::Library, p.clone())?).map_err(|e| library_error(&e))?),
        "library.search" => ops.call("tracks_query", get("query")),
        "library.suggest" => facts::suggest_params(backend, ops, p),
        "library.tags" => ops.call("tags_catalog", Value::Null),
        "library.tag.category.create" => ops.call("tags_create_category", p.clone()),
        "library.tag.create" => ops.call("tags_create", p.clone()),
        "library.tag.update" => ops.call("tags_update", p.clone()),
        "library.tag.delete" => ops.call("tags_delete", p.clone()),
        "library.history" => ops.call("history_sessions", p.clone()),
        "library.history.show" => ops.call("history_get", p.clone()),
        "library.history.end" => ops.call("history_end_session", Value::Null),
        "library.history.rename" => ops.call("history_rename", p.clone()),
        "library.history.delete" => ops.call("history_delete", p.clone()),
        "crate.list" => ops.call("crates_tree", Value::Null),
        "crate.show" => {
            let mut query = json!({"scope": {"crate": get("crate")}, "limit": get("limit")});
            if let Some(cursor) = p.get("cursor") {
                query["cursor"] = cursor.clone();
            }
            ops.call("tracks_query", query)
        }
        "crate.create" => ops.call("crates_create", json!({"parent": get("parent"), "kind": get("kind"), "name": get("name"), "position": p.get("position")}).without_null("position")),
        "crate.create_smart" => ops.call("crates_create", json!({"parent": get("parent"), "kind": "smart", "name": get("name"), "smart": get("smart")})),
        "crate.build" => build_crate(backend, ops, p),
        "crate.rename" => ops.call("crates_update", json!({"uid": get("uid"), "name": get("name")})),
        "crate.move" => ops.call("crates_update", json!({"uid": get("uid"), "parent": get("parent"), "position": get("position")}).without_null("position")),
        "crate.rules" => ops.call("crates_update", json!({"uid": get("uid"), "smart": get("smart")})),
        "crate.delete" => ops.call("crates_delete", p.clone()),
        "crate.add" => ops.call("crates_add", p.clone()),
        "crate.remove" => ops.call("crates_remove", p.clone()),
        "crate.reorder" => ops.call("crates_reorder", p.clone()),
        "track.show" => ops.call("tracks_get", p.clone()),
        "track.lookup" => lookup(ops, &absolute(p["path"].as_str().unwrap_or_default())?),
        "track.add" => add(ops, &absolute(p["path"].as_str().unwrap_or_default())?),
        "track.rate" => update_each(ops, p, json!({"rating": get("rating")})),
        "track.colour" => update_each(ops, p, json!({"colour": get("colour")})),
        "track.comment" => ops.call("tracks_update", json!({"uid": get("uid"), "comment": get("comment")})),
        "track.tag" => ops.call("tracks_tag", json!({"uids": get("uids"), "add": p.get("add").cloned().unwrap_or(json!([])), "remove": p.get("remove").cloned().unwrap_or(json!([]))})),
        "track.override" => ops.call("tracks_update", json!({"uid": get("uid"), "overrides": get("overrides")})),
        "track.relocate" => {
            let path = absolute(p["path"].as_str().unwrap_or_default())?;
            let size_bytes = std::fs::metadata(&path).map(|m| m.len()).map_err(|e| BackendError::owner(Domain::Library, "not_found", format!("{}: {e}", path.display())))?;
            let text = path.to_string_lossy().into_owned();
            ops.call("tracks_relocate", json!({"uid": get("uid"), "plugin_id": FILE_PLUGIN, "track_id": text, "file": FileFacts { path: text.clone(), size_bytes }}))
        }
        "track.remove" => ops.call("tracks_remove", p.clone()),
        "track.cues" => ops.call("cues_get", p.clone()),
        "track.cues.put" => ops.call("cues_put", get("cues")),
        "track.grid" => ops.call("grid_get", p.clone()),
        "track.grid.put" => ops.call("grid_put", strip_updated_at(get("grid"))),
        "track.grid.lock" => {
            let track = get("track");
            let mut arg = json!({"track": track, "locked": get("locked")});
            let has_override = !ops.call("grid_get", json!({"track": track}))?.is_null();
            if p["locked"] == json!(true) && !has_override {
                if let Some(grid) = facts::analysis_grid(backend, ops, p["track"].as_str().unwrap_or_default())? {
                    arg["beat_grid"] = grid;
                }
            }
            ops.call("grid_lock", arg)
        }
        "track.grid.clear" => {
            let grid = facts::analysis_grid(backend, ops, p["track"].as_str().unwrap_or_default())?;
            ops.call("grid_clear", json!({"track": get("track"), "beat_grid": grid}))
        }
        "track.edits" => ops.call("edits_list", p.clone()),
        "track.edit.put" => ops.call("edits_put", get("edit")),
        "track.edit.delete" => ops.call("edits_delete", p.clone()),
        "analysis.show" => {
            let uid = p["track"].as_str().unwrap_or_default();
            let track = facts::track(ops, uid)?;
            let hash = track.content_hash.ok_or_else(|| BackendError::owner(Domain::Analysis, "invalid_input", format!("track {uid} has not been decoded yet; analyse it first")))?;
            let cached = backend.analyzer().cache().result(&hash, &backend.analyzer().installed());
            let Some(cached) = cached else { return Ok(Value::Null) };
            let result = if p["effective"] == json!(false) { cached.result } else { facts::effective(ops, uid, cached.result)? };
            output(result)
        }
        "stems.status" => stems::status(backend),
        "stems.setup.plan" => stems::plan(backend, p),
        "stems.setup.consent" => stems::consent(backend, p),
        "set.list" => ops.call("sets_list", Value::Null),
        "set.show" => ops.call("sets_get", p.clone()),
        "set.plan" => facts::plan_set(backend, ops, p),
        "set.put" => facts::put_set(backend, ops, p),
        "set.delete" => ops.call("sets_delete", p.clone()),
        other => Err(BackendError::Internal(format!("{other} has no headless binding"))),
    }
}

/// A file's path as its file location names it: absolute with links resolved; `not_found` when it is no file.
fn file_location(path: &Path) -> BackendResult<PathBuf> {
    let real = path.canonicalize().map_err(|e| BackendError::owner(Domain::Library, "not_found", format!("{}: {e}", path.display())))?;
    if real.is_file() {
        Ok(real)
    } else {
        Err(BackendError::owner(Domain::Library, "not_found", format!("{} is not a file", path.display())))
    }
}

fn by_location(ops: &dyn Ops, real: &Path) -> BackendResult<Option<Value>> {
    match ops.call("tracks_lookup", json!({"plugin_id": FILE_PLUGIN, "track_id": real.to_string_lossy()})) {
        Ok(track) => Ok(Some(track)),
        Err(BackendError::Owner { code, .. }) if code == "not_found" => Ok(None),
        Err(e) => Err(e),
    }
}

/// `track.lookup`: the track with this file location, else the track whose content hash the decoded file has.
fn lookup(ops: &dyn Ops, path: &Path) -> BackendResult<Value> {
    let real = file_location(path)?;
    if let Some(track) = by_location(ops, &real)? {
        return Ok(track);
    }
    let decoded = mint_studio_stems::audio::decode_track(&real).map_err(|e| BackendError::owner(Domain::Stems, e.code.to_string(), e.message))?;
    ops.call("tracks_lookup", json!({"content_hash": decoded.track_hash}))
        .map_err(|_| BackendError::owner(Domain::Library, "not_found", format!("{} is not in the library", path.display())))
}

/// `track.add`: the track with this file location, else a new one with it.
fn add(ops: &dyn Ops, path: &Path) -> BackendResult<Value> {
    let real = file_location(path)?;
    if let Some(track) = by_location(ops, &real)? {
        return Ok(track);
    }
    let text = real.to_string_lossy().into_owned();
    let size_bytes = std::fs::metadata(&real).map(|m| m.len()).map_err(|e| BackendError::owner(Domain::Library, "not_found", format!("{text}: {e}")))?;
    let title = real.file_stem().map_or_else(|| text.clone(), |s| s.to_string_lossy().into_owned());
    let ensure = EnsureTrack { plugin_id: FILE_PLUGIN.into(), track: SourceTrack { id: text.clone(), title, ..SourceTrack::default() }, file: Some(FileFacts { path: text, size_bytes }) };
    ops.call("tracks_ensure", output(ensure)?)
}

fn outside<'a>(ops: &'a dyn Ops, call: &Call) -> BackendResult<&'a Library> {
    ops.outside().ok_or_else(|| BackendError::Internal(format!("{} moves clip files and cannot run in a script", call.spec.id)))
}

trait WithoutNull {
    /// The object without `key` when that member is null (an optional param the owner takes as absent).
    fn without_null(self, key: &str) -> Value;
}

impl WithoutNull for Value {
    fn without_null(mut self, key: &str) -> Value {
        if let Some(object) = self.as_object_mut() {
            if object.get(key).is_some_and(Value::is_null) {
                object.remove(key);
            }
        }
        self
    }
}

/// A `library-grid` as `grid_put` takes it: without `updated_at`.
fn strip_updated_at(mut grid: Value) -> Value {
    if let Some(object) = grid.as_object_mut() {
        object.remove("updated_at");
    }
    grid
}

/// `tracks_update` with the same fields for every uid; answers `{tracks}`.
fn update_each(ops: &dyn Ops, p: &Value, fields: Value) -> BackendResult<Value> {
    let mut tracks = Vec::new();
    for uid in p["uids"].as_array().map(Vec::as_slice).unwrap_or_default() {
        let mut arg = fields.clone();
        arg["uid"] = uid.clone();
        tracks.push(ops.call("tracks_update", arg)?);
    }
    Ok(json!({"tracks": tracks}))
}

/// Every track uid a query matches, page by page.
pub(super) fn query_uids(ops: &dyn Ops, mut query: Value) -> BackendResult<Vec<String>> {
    query["limit"] = json!(PAGE);
    let mut uids = Vec::new();
    loop {
        let page = ops.call("tracks_query", query.clone())?;
        uids.extend(page["tracks"].as_array().into_iter().flatten().filter_map(|t| t["uid"].as_str().map(str::to_owned)));
        match page["next"].as_str() {
            Some(next) => query["cursor"] = json!(next),
            None => return Ok(uids),
        }
    }
}

/// `crate.build`: a new crate filled from tracks, a query or a suggestion chain.
fn build_crate(backend: &HeadlessBackend, ops: &dyn Ops, p: &Value) -> BackendResult<Value> {
    let tracks: Vec<String> = if let Some(tracks) = p["tracks"].as_array() {
        tracks.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect()
    } else if let Some(query) = p.get("query") {
        let mut query = query.clone();
        if let Some(object) = query.as_object_mut() {
            object.remove("cursor");
            object.remove("facets");
        }
        query_uids(ops, query)?
    } else {
        facts::chain(backend, ops, &p["chain"])?
    };
    let node = ops.call("crates_create", json!({"parent": p.get("parent").cloned().unwrap_or(Value::Null), "kind": "crate", "name": p["name"]}))?;
    let mut added = json!({"added": 0, "already_present": 0});
    for chunk in tracks.chunks(PAGE as usize) {
        let result = ops.call("crates_add", json!({"crate": node["uid"], "tracks": chunk}))?;
        added["added"] = json!(added["added"].as_u64().unwrap_or(0) + result["added"].as_u64().unwrap_or(0));
        added["already_present"] = json!(added["already_present"].as_u64().unwrap_or(0) + result["already_present"].as_u64().unwrap_or(0));
    }
    Ok(json!({"crate": node, "added": added["added"], "already_present": added["already_present"], "tracks": tracks}))
}

/// The `library` part of `control-inspect`: revision and counts.
pub(super) fn summary(ops: &dyn Ops) -> BackendResult<Value> {
    let count = |filter: Option<Value>| -> BackendResult<(u64, u64)> {
        let mut query = json!({"limit": 1});
        if let Some(filter) = filter {
            query["filter"] = filter;
        }
        let page = ops.call("tracks_query", query)?;
        Ok((page["revision"].as_u64().unwrap_or(0), page["total"].as_u64().unwrap_or(0)))
    };
    let flag = |field: &str| json!({"match": "all", "rules": [{"field": field, "op": "is", "value": true}]});
    let (revision, tracks) = count(None)?;
    let (_, analyzed) = count(Some(flag("analyzed")))?;
    let (_, with_stems) = count(Some(flag("has_stems")))?;
    let (_, missing) = count(Some(flag("missing")))?;
    let tree = ops.call("crates_tree", Value::Null)?;
    let nodes = tree["nodes"].as_array().map(Vec::as_slice).unwrap_or_default();
    let kind = |k: &str| nodes.iter().filter(|n| n["kind"] == json!(k)).count();
    let sets = ops.call("sets_list", Value::Null)?["sets"].as_array().map_or(0, Vec::len);
    let clips = ops.call("clips_list", Value::Null)?["clips"].as_array().map_or(0, Vec::len);
    let mut out = Map::new();
    for (key, value) in [
        ("revision", revision),
        ("tracks", tracks),
        ("analyzed", analyzed),
        ("with_stems", with_stems),
        ("missing", missing),
        ("crates", kind("crate") as u64),
        ("smart_crates", kind("smart") as u64),
        ("sets", sets as u64),
        ("clips", clips as u64),
    ] {
        out.insert(key.into(), json!(value));
    }
    Ok(Value::Object(out))
}
