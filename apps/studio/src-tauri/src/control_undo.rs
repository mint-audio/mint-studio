//! The commands the shell applies itself and how each is undone (`docs/control.md`, Undo): library puts and updates
//! restore the previous value with the same function, creates are undone by deleting what they made, engine grid edits
//! by the opposite edit, cue and saved-loop edits by the previous slot. Also `track.relocate`, `grid.preset.save` and
//! the `app.inspect` parts the shell knows.
use std::collections::BTreeSet;
use std::path::Path;

use mint_studio_control::{BackendError, BackendResult, Call, Domain};
use mint_studio_library::{
    CategoryCreate, Clip, ClipUpdate, CrateCreate, CrateNode, CrateUpdate, CratesAdd, CratesRemove, Cues, Dir, EditList, GridClear, GridInput, GridLock, GridSaveDeck, HistoryRename, LibrarySet, LookupTrack,
    Library, NodeKind, OverridesUpdate, PadPreset, Query, Relocate, RuleGroup, Scope, SortField, SortSpec, TagCreate, TagTracks, TagUpdate, Track, TrackArg, TrackUpdate, Tx, UidArg, Uids, FILE_PLUGIN,
};
use serde_json::{json, Map, Value};

use super::{input, invalid, json_of, ShellBackend};
use crate::picks::Pick;

/// Tracks read per page.
const PAGE: u32 = 500;

fn engine_failure(code: &str, message: impl Into<String>) -> BackendError {
    BackendError::owner(Domain::Engine, code, message)
}

fn not_found(message: impl Into<String>) -> BackendError {
    BackendError::owner(Domain::Library, "not_found", message)
}

fn new_uid() -> String {
    ulid::Ulid::new().to_string()
}

/// A crate's members in order.
fn members(tx: &Tx, crate_uid: &str) -> Result<Vec<String>, mint_studio_library::LibraryError> {
    let mut query = Query::new(PAGE);
    query.scope = Some(Scope::Crate { crate_: crate_uid.to_owned() });
    query.sort = Some(vec![SortSpec { field: SortField::Position, dir: Dir::Asc }]);
    let mut out = Vec::new();
    loop {
        let page = tx.tracks_query(&query)?;
        out.extend(page.tracks.into_iter().map(|t| t.uid));
        match page.next {
            Some(next) => query.cursor = Some(next),
            None => return Ok(out),
        }
    }
}

fn node(tx: &Tx, uid: &str) -> Result<Option<CrateNode>, mint_studio_library::LibraryError> {
    Ok(tx.crates_tree()?.nodes.into_iter().find(|n| n.uid == uid))
}

fn track(tx: &Tx, uid: &str) -> Result<Track, mint_studio_library::LibraryError> {
    tx.tracks_get(&Uids { uids: vec![uid.to_owned()] })?
        .tracks
        .pop()
        .ok_or_else(|| mint_studio_library::LibraryError::new(mint_studio_library::ErrorCode::NotFound, format!("no track {uid}")))
}

/// A stored grid as `grid_put` input.
fn grid_input(grid: &mint_studio_library::Grid) -> BackendResult<GridInput> {
    let mut value = json_of(grid)?;
    if let Some(fields) = value.as_object_mut() {
        fields.remove("updated_at");
    }
    input(&value)
}

/// The edit list `uid`, wherever it is.
fn find_edit(tx: &Tx, uid: &str) -> Result<Option<EditList>, mint_studio_library::LibraryError> {
    let mut query = Query::new(PAGE);
    query.filter = Some(serde_json::from_value::<RuleGroup>(json!({"match": "all", "rules": [{"field": "has_edits", "op": "is", "value": true}]})).expect("a has_edits rule reads"));
    loop {
        let page = tx.tracks_query(&query)?;
        for track in &page.tracks {
            if let Some(edit) = tx.edits_list(&TrackArg { track: track.uid.clone() })?.edit_lists.into_iter().find(|e| e.uid == uid) {
                return Ok(Some(edit));
            }
        }
        match page.next {
            Some(next) => query.cursor = Some(next),
            None => return Ok(None),
        }
    }
}

fn clip(tx: &Tx, uid: &str) -> Result<Option<Clip>, mint_studio_library::LibraryError> {
    Ok(tx.clips_list()?.clips.into_iter().find(|c| c.uid == uid))
}

fn uids(params: &Value, key: &str) -> Vec<String> {
    params[key].as_array().into_iter().flatten().filter_map(|v| v.as_str().map(str::to_owned)).collect()
}

fn text(params: &Value, key: &str) -> String {
    params[key].as_str().unwrap_or_default().to_owned()
}

impl ShellBackend {
    /// The track a deck holds now, by its hash.
    fn deck_track(&self, deck: u8) -> BackendResult<(String, Track)> {
        let hash = self.live.state().deck(deck).track_hash().map(str::to_owned).ok_or_else(|| engine_failure("deck_empty", format!("deck {deck} has no track")))?;
        let track = self.lib(|tx| tx.tracks_lookup(&LookupTrack::Hash { content_hash: hash.clone() }))?;
        Ok((hash, track))
    }

    /// The analysis grid of a track's audio in `deck.load` shape, on which `grid_clear` recomputes cue beats.
    fn analysis_grid(&self, uid: &str) -> BackendResult<Option<mint_studio_library::BeatGrid>> {
        let stored = self.lib(|tx| track(tx, uid))?;
        Ok(stored.content_hash.as_deref().and_then(|hash| crate::library_service::analysis_grid(&self.analysis, hash)))
    }

    // Engine

    pub(super) fn engine_undoable(&self, call: &Call) -> BackendResult<Value> {
        let p = call.params;
        let deck = p["deck"].as_u64().unwrap_or(0) as u8;
        let command = match call.spec.id.as_str() {
            "deck.cue.set" if p["position"].is_object() => json!({"cmd": "deck.cue.set", "deck": deck, "position": p["position"]}),
            "deck.cue.set" => json!({"cmd": "deck.cue", "deck": deck, "action": "set"}),
            "deck.loop.save" => {
                let live = self.live.state().deck(deck);
                let looped = &live.state["loop"];
                let (Some(start), Some(end)) = (looped["start_beat"].as_f64(), looped["end_beat"].as_f64()) else {
                    return Err(engine_failure("invalid_value", format!("deck {deck} has no loop to save")));
                };
                json!({"cmd": "deck.loop.saved.set", "deck": deck, "index": p["index"], "loop": {"start": {"beat": start}, "beats": end - start}})
            }
            "deck.beatgrid.save" => {
                let (_, track) = self.deck_track(deck)?;
                let grid = self.live.state().deck(deck).grid;
                let beat_grid = grid.map(|g| input(&g)).transpose()?;
                let saved = json_of(self.lib(|tx| tx.grid_save_deck(&GridSaveDeck { track: track.uid.clone(), beat_grid: beat_grid.clone() }))?);
                self.library.commit_deck_grid(&track.uid);
                return saved;
            }
            id => {
                let mut command = p.clone();
                command["cmd"] = json!(id);
                command
            }
        };
        self.engine_send(command)
    }

    /// What an engine edit's inverse needs: the deck's track, its slot, cue point or grid before the edit.
    pub(super) fn engine_snapshot(&self, call: &Call) -> BackendResult<Value> {
        let p = call.params;
        let deck = p["deck"].as_u64().unwrap_or(0) as u8;
        let live = self.live.state().deck(deck);
        let hash = live.track_hash().map(str::to_owned);
        let cues = live.cues.clone().unwrap_or(Value::Null);
        let slot = |list: &str| cues[list].as_array().into_iter().flatten().find(|c| c["index"] == p["index"]).cloned().unwrap_or(Value::Null);
        let before = match call.spec.id.as_str() {
            "deck.hotcue.set" | "deck.hotcue.clear" => slot("hot_cues"),
            "deck.loop.save" => slot("saved_loops"),
            "deck.cue.set" => cues["cue_point"].clone(),
            "deck.beatgrid.set_bpm" | "deck.beatgrid.set_downbeat" => live.grid.clone().unwrap_or(Value::Null),
            // The deck's edits were saved as they happened, so the grid stored before them is what the save commits over.
            "deck.beatgrid.save" => {
                let (_, track) = self.deck_track(deck)?;
                let stored = match self.library.deck_grid_baseline(&track.uid) {
                    Some(baseline) => baseline,
                    None => self.lib(|tx| tx.grid_get(&TrackArg { track: track.uid.clone() }))?,
                };
                json!({"track": track.uid, "grid": stored})
            }
            _ => Value::Null,
        };
        Ok(json!({"track_hash": hash, "before": before}))
    }

    pub(super) fn engine_revert(&self, call: &Call, snapshot: &Value) -> BackendResult<()> {
        let p = call.params;
        let deck = p["deck"].as_u64().unwrap_or(0) as u8;
        let before = &snapshot["before"];
        if call.spec.id == "deck.beatgrid.save" {
            let track = before["track"].as_str().unwrap_or_default().to_owned();
            return match before["grid"].is_null() {
                true => {
                    let beat_grid = self.analysis_grid(&track)?;
                    self.lib(|tx| tx.grid_clear(&GridClear { track: track.clone(), beat_grid: beat_grid.clone() })).map(drop)
                }
                false => {
                    let grid = grid_input(&input(&before["grid"])?)?;
                    self.lib(|tx| tx.grid_put(&grid)).map(drop)
                }
            };
        }
        let live = self.live.state().deck(deck);
        if live.track_hash() != snapshot["track_hash"].as_str() {
            return Err(engine_failure("deck_empty", format!("deck {deck} no longer holds the track {} changed", call.spec.id)));
        }
        let ms = |mark: &Value| json!({"ms": mark["ms"]});
        let commands = match call.spec.id.as_str() {
            "deck.hotcue.set" | "deck.hotcue.clear" if before.is_null() => vec![json!({"cmd": "deck.hotcue.clear", "deck": deck, "index": p["index"]})],
            "deck.hotcue.set" | "deck.hotcue.clear" => vec![json!({"cmd": "deck.hotcue.set", "deck": deck, "index": p["index"], "position": ms(before)})],
            "deck.loop.save" if before.is_null() => vec![json!({"cmd": "deck.loop.saved.set", "deck": deck, "index": p["index"], "loop": null})],
            "deck.loop.save" => vec![json!({"cmd": "deck.loop.saved.set", "deck": deck, "index": p["index"], "loop": {"start": {"beat": before["start_beat"]}, "beats": before["beats"]}})],
            "deck.cue.set" if before["ms"].is_null() => return Err(engine_failure("invalid_value", format!("deck {deck} had no cue point to restore"))),
            "deck.cue.set" => vec![json!({"cmd": "deck.cue.set", "deck": deck, "position": ms(before)})],
            "deck.beatgrid.shift" => vec![json!({"cmd": "deck.beatgrid.shift", "deck": deck, "ms": -p["ms"].as_f64().unwrap_or(0.0)})],
            "deck.beatgrid.scale" => vec![json!({"cmd": "deck.beatgrid.scale", "deck": deck, "factor": if p["factor"].as_f64() == Some(2.0) { 0.5 } else { 2.0 }})],
            "deck.beatgrid.set_bpm" if before.is_null() => vec![json!({"cmd": "deck.beatgrid.reset", "deck": deck})],
            "deck.beatgrid.set_bpm" => vec![json!({"cmd": "deck.beatgrid.set_bpm", "deck": deck, "bpm": before["bpm"]})],
            "deck.beatgrid.set_downbeat" => {
                let index = before["downbeat_index"].as_u64().unwrap_or(0) as usize;
                let seconds = before["beats"].get(index).and_then(Value::as_f64).ok_or_else(|| engine_failure("invalid_value", format!("deck {deck} had no grid to restore")))?;
                vec![json!({"cmd": "deck.beatgrid.set_downbeat", "deck": deck, "position": {"ms": seconds * 1000.0}})]
            }
            other => return Err(BackendError::Internal(format!("{other} has no engine inverse"))),
        };
        commands.into_iter().try_for_each(|command| self.engine_send(command).map(drop))
    }

    // Library

    pub(super) fn library_undoable(&self, call: &Call) -> BackendResult<Value> {
        let p = call.params;
        match call.spec.id.as_str() {
            "library.tag.category.create" => json_of(self.lib(|tx| tx.tags_create_category(&input::<CategoryCreate>(p).map_err(unread)?))?),
            "library.tag.create" => json_of(self.lib(|tx| tx.tags_create(&input::<TagCreate>(p).map_err(unread)?))?),
            "library.tag.update" => json_of(self.lib(|tx| tx.tags_update(&input::<TagUpdate>(p).map_err(unread)?))?),
            "library.history.rename" => json_of(self.lib(|tx| tx.history_rename(&input::<HistoryRename>(p).map_err(unread)?))?),
            "crate.create" | "crate.create_smart" => {
                let mut create = p.clone();
                if call.spec.id == "crate.create_smart" {
                    create["kind"] = json!("smart");
                }
                json_of(self.lib(|tx| tx.crates_create(&input::<CrateCreate>(&create).map_err(unread)?))?)
            }
            "crate.rename" | "crate.move" | "crate.rules" => json_of(self.lib(|tx| tx.crates_update(&input::<CrateUpdate>(p).map_err(unread)?))?),
            "crate.add" => json_of(self.lib(|tx| tx.crates_add(&input::<CratesAdd>(p).map_err(unread)?))?),
            "crate.remove" => json_of(self.lib(|tx| tx.crates_remove(&input::<CratesRemove>(p).map_err(unread)?))?),
            "crate.reorder" => json_of(self.lib(|tx| tx.crates_reorder(&input::<CratesRemove>(p).map_err(unread)?))?),
            "crate.build" => self.build_crate(p),
            "track.rate" | "track.colour" => {
                let updates: Vec<TrackUpdate> = uids(p, "uids")
                    .into_iter()
                    .map(|uid| if call.spec.id == "track.rate" { input(&json!({"uid": uid, "rating": p["rating"]})) } else { input(&json!({"uid": uid, "colour": p["colour"]})) })
                    .collect::<BackendResult<_>>()?;
                let tracks = self.lib(|tx| updates.iter().map(|u| tx.tracks_update(u)).collect::<Result<Vec<_>, _>>())?;
                Ok(json!({"updated": tracks.len()}))
            }
            "track.comment" => json_of(self.lib(|tx| tx.tracks_update(&input::<TrackUpdate>(p).map_err(unread)?))?.uid).map(|uid| json!({"uid": uid})),
            "track.override" => {
                let update = TrackUpdate { uid: text(p, "uid"), overrides: Some(input::<OverridesUpdate>(&p["overrides"])?), ..TrackUpdate::default() };
                Ok(json!({"uid": self.lib(|tx| tx.tracks_update(&update))?.uid}))
            }
            "track.tag" => json_of(self.lib(|tx| tx.tracks_tag(&input::<TagTracks>(p).map_err(unread)?))?),
            "track.cues.put" => json_of(self.lib(|tx| tx.cues_put(&input::<Cues>(&p["cues"]).map_err(unread)?))?),
            "track.grid.put" => {
                let grid = grid_input(&input(&p["grid"]).or_else(|_| input::<mint_studio_library::Grid>(&with_stamp(&p["grid"])))?)?;
                let put = json_of(self.lib(|tx| tx.grid_put(&grid))?);
                self.library.commit_deck_grid(&grid.track);
                put
            }
            "track.grid.lock" => {
                let track = text(p, "track");
                let stored = self.lib(|tx| tx.grid_get(&TrackArg { track: track.clone() }))?;
                let beat_grid = if stored.is_none() { self.analysis_grid(&track)? } else { None };
                let lock = GridLock { track, locked: p["locked"].as_bool().unwrap_or(true), beat_grid };
                let locked = json_of(self.lib(|tx| tx.grid_lock(&lock))?);
                self.library.commit_deck_grid(&lock.track);
                locked
            }
            "track.grid.clear" => {
                let track = text(p, "track");
                let clear = GridClear { beat_grid: self.analysis_grid(&track)?, track };
                let cleared = json_of(self.lib(|tx| tx.grid_clear(&clear))?);
                self.library.commit_deck_grid(&clear.track);
                cleared
            }
            "track.edit.put" => json_of(self.lib(|tx| tx.edits_put(&input::<EditList>(&p["edit"]).map_err(unread)?))?),
            "track.edit.delete" => json_of(self.lib(|tx| tx.edits_delete(&UidArg { uid: text(p, "uid") }))?),
            "clip.update" => json_of(self.lib(|tx| tx.clips_update(&input::<ClipUpdate>(p).map_err(unread)?))?),
            "set.put" => {
                let set: LibrarySet = input(&p["set"])?;
                let arrangement = serde_json::from_value(set.arrangement.clone()).map_err(|e| BackendError::owner(Domain::Automix, "invalid_arrangement", e.to_string()))?;
                self.suggester.check(&arrangement).map_err(super::automix_error)?;
                json_of(self.lib(|tx| tx.sets_put(&set))?)
            }
            "set.plan" => self.plan_set(p),
            other => Err(BackendError::Internal(format!("{other} is undoable but has no library call"))),
        }
    }

    pub(super) fn library_snapshot(&self, call: &Call) -> BackendResult<Value> {
        let p = call.params;
        match call.spec.id.as_str() {
            "library.tag.update" => {
                let uid = text(p, "uid");
                let catalog = self.lib(|tx| tx.tags_catalog())?;
                let found = catalog.categories.iter().find_map(|c| c.tags.iter().find(|t| t.uid == uid).map(|t| json!({"uid": t.uid, "name": t.name, "category": c.uid, "position": t.position})));
                found.ok_or_else(|| not_found(format!("no tag {uid}")))
            }
            "library.history.rename" => {
                let session = self.lib(|tx| tx.history_get(&UidArg { uid: text(p, "uid") }))?;
                Ok(json!({"uid": session.uid, "name": session.name}))
            }
            "crate.rename" | "crate.move" | "crate.rules" => {
                let uid = text(p, "uid");
                let node = self.lib(|tx| node(tx, &uid))?.ok_or_else(|| not_found(format!("no crate {uid}")))?;
                let position = self.lib(|tx| Ok(tx.crates_tree()?.nodes.iter().filter(|n| n.parent == node.parent && n.position < node.position).count()))?;
                Ok(json!({"uid": node.uid, "name": node.name, "parent": node.parent, "position": position, "smart": node.smart}))
            }
            "crate.add" | "crate.remove" | "crate.reorder" => {
                let crate_uid = text(p, "crate");
                Ok(json!({"members": self.lib(|tx| members(tx, &crate_uid))?}))
            }
            "track.rate" | "track.colour" | "track.comment" | "track.tag" | "track.override" => {
                let list = if p["uids"].is_array() { uids(p, "uids") } else { vec![text(p, "uid")] };
                let tracks = self.lib(|tx| list.iter().map(|uid| track(tx, uid)).collect::<Result<Vec<_>, _>>())?;
                json_of(tracks)
            }
            "track.cues.put" => {
                let track = p["cues"]["track"].as_str().unwrap_or_default().to_owned();
                json_of(self.lib(|tx| tx.cues_get(&TrackArg { track: track.clone() }))?)
            }
            "track.grid.put" | "track.grid.lock" | "track.grid.clear" => {
                let track = p["grid"]["track"].as_str().or(p["track"].as_str()).unwrap_or_default().to_owned();
                Ok(json!({"track": track, "grid": self.lib(|tx| tx.grid_get(&TrackArg { track: track.clone() }))?}))
            }
            "track.edit.put" => {
                let uid = p["edit"]["uid"].as_str().unwrap_or_default().to_owned();
                json_of(self.lib(|tx| find_edit(tx, &uid))?)
            }
            "track.edit.delete" => {
                let uid = text(p, "uid");
                json_of(self.lib(|tx| find_edit(tx, &uid))?.ok_or_else(|| not_found(format!("no edit list {uid}")))?)
            }
            "clip.update" => {
                let uid = text(p, "uid");
                json_of(self.lib(|tx| clip(tx, &uid))?.ok_or_else(|| not_found(format!("no clip {uid}")))?)
            }
            "set.put" => {
                let uid = p["set"]["uid"].as_str().unwrap_or_default().to_owned();
                Ok(self.lib(|tx| Ok(tx.sets_get(&UidArg { uid: uid.clone() }).ok()))?.map_or(Value::Null, |set| json!(set)))
            }
            "grid.preset.save" => match p["preset"].as_str() {
                Some(uid) => Ok(json!(self.lib(|tx| tx.pads_list())?.presets.into_iter().find(|preset| preset.uid == uid))),
                None => Ok(Value::Null),
            },
            _ => Ok(Value::Null),
        }
    }

    pub(super) fn library_revert(&self, call: &Call, before: &Value, result: &Value) -> BackendResult<()> {
        let p = call.params;
        let created = || result["uid"].as_str().map(str::to_owned).ok_or_else(|| BackendError::Internal(format!("{} answered no uid", call.spec.id)));
        match call.spec.id.as_str() {
            "library.tag.category.create" | "library.tag.create" => {
                let uid = created()?;
                self.lib(|tx| tx.tags_delete(&UidArg { uid: uid.clone() })).map(drop)
            }
            "library.tag.update" => {
                let update: TagUpdate = input(before)?;
                self.lib(|tx| tx.tags_update(&update)).map(drop)
            }
            "library.history.rename" => {
                let rename: HistoryRename = input(before)?;
                self.lib(|tx| tx.history_rename(&rename)).map(drop)
            }
            "crate.create" | "crate.create_smart" | "crate.build" => {
                let uid = result["crate"]["uid"].as_str().map(str::to_owned).map_or_else(created, Ok)?;
                self.lib(|tx| tx.crates_delete(&UidArg { uid: uid.clone() })).map(drop)
            }
            "crate.rename" | "crate.move" | "crate.rules" => {
                let mut update = json!({"uid": before["uid"]});
                match call.spec.id.as_str() {
                    "crate.rename" => update["name"] = before["name"].clone(),
                    "crate.move" => {
                        update["parent"] = before["parent"].clone();
                        update["position"] = before["position"].clone();
                    }
                    _ => update["smart"] = before["smart"].clone(),
                }
                let update: CrateUpdate = input(&update)?;
                self.lib(|tx| tx.crates_update(&update)).map(drop)
            }
            "crate.add" | "crate.remove" | "crate.reorder" => {
                let crate_uid = text(p, "crate");
                let before: Vec<String> = input(&before["members"])?;
                self.lib(|tx| {
                    let now: BTreeSet<String> = members(tx, &crate_uid)?.into_iter().collect();
                    let was: BTreeSet<String> = before.iter().cloned().collect();
                    let added: Vec<String> = now.difference(&was).cloned().collect();
                    let removed: Vec<String> = before.iter().filter(|uid| !now.contains(*uid)).cloned().collect();
                    if !added.is_empty() {
                        tx.crates_remove(&CratesRemove { crate_: crate_uid.clone(), tracks: added })?;
                    }
                    if !removed.is_empty() {
                        tx.crates_add(&CratesAdd { crate_: crate_uid.clone(), tracks: removed, position: None })?;
                    }
                    if !before.is_empty() {
                        tx.crates_reorder(&CratesRemove { crate_: crate_uid.clone(), tracks: before.clone() })?;
                    }
                    Ok(())
                })
            }
            "track.rate" | "track.colour" | "track.comment" | "track.tag" | "track.override" => {
                let tracks: Vec<Track> = input(before)?;
                let keys: Vec<String> = p["overrides"].as_object().map(|o| o.keys().cloned().collect()).unwrap_or_default();
                self.lib(|tx| {
                    for was in &tracks {
                        match call.spec.id.as_str() {
                            "track.tag" => {
                                let now = track(tx, &was.uid)?;
                                let add: Vec<String> = was.user.tags.iter().filter(|t| !now.user.tags.contains(t)).cloned().collect();
                                let remove: Vec<String> = now.user.tags.iter().filter(|t| !was.user.tags.contains(t)).cloned().collect();
                                tx.tracks_tag(&TagTracks { uids: vec![was.uid.clone()], add, remove })?;
                            }
                            "track.override" => {
                                let overrides = restore_overrides(was, &keys).map_err(|e| mint_studio_library::LibraryError::new(mint_studio_library::ErrorCode::InvalidArgument, e))?;
                                tx.tracks_update(&TrackUpdate { uid: was.uid.clone(), overrides: Some(overrides), ..TrackUpdate::default() })?;
                            }
                            _ => {
                                let update = TrackUpdate { uid: was.uid.clone(), rating: Some(was.user.rating), colour: Some(was.user.colour), comment: Some(was.user.comment.clone()), overrides: None };
                                tx.tracks_update(&update)?;
                            }
                        }
                    }
                    Ok(())
                })
            }
            "track.cues.put" => {
                let cues: Cues = input(before)?;
                self.lib(|tx| tx.cues_put(&cues)).map(drop)
            }
            "track.grid.put" | "track.grid.lock" | "track.grid.clear" => {
                let track = before["track"].as_str().unwrap_or_default().to_owned();
                if before["grid"].is_null() {
                    let beat_grid = self.analysis_grid(&track)?;
                    return self.lib(|tx| tx.grid_clear(&GridClear { track: track.clone(), beat_grid: beat_grid.clone() })).map(drop);
                }
                let grid = grid_input(&input(&before["grid"])?)?;
                self.lib(|tx| tx.grid_put(&grid)).map(drop)
            }
            "track.edit.put" if before.is_null() => {
                let uid = p["edit"]["uid"].as_str().unwrap_or_default().to_owned();
                self.lib(|tx| tx.edits_delete(&UidArg { uid: uid.clone() })).map(drop)
            }
            "track.edit.put" | "track.edit.delete" => {
                let edit: EditList = input(before)?;
                self.lib(|tx| tx.edits_put(&edit)).map(drop)
            }
            "clip.update" => {
                let was: Clip = input(before)?;
                let update = ClipUpdate { uid: was.uid.clone(), name: Some(was.name.clone()), colour: Some(was.colour), gain_db: Some(was.gain_db), bpm: was.bpm, beats: was.beats };
                self.lib(|tx| tx.clips_update(&update)).map(drop)
            }
            "set.put" | "grid.preset.save" if !before.is_null() => {
                if call.spec.id == "set.put" {
                    let set: LibrarySet = input(before)?;
                    self.lib(|tx| tx.sets_put(&set)).map(drop)
                } else {
                    let preset: PadPreset = input(before)?;
                    self.lib(|tx| tx.pads_put(&preset)).map(drop)
                }
            }
            "set.put" | "set.plan" => {
                let uid = created()?;
                self.lib(|tx| tx.sets_delete(&UidArg { uid: uid.clone() })).map(drop)
            }
            "grid.preset.save" => {
                let uid = created()?;
                self.lib(|tx| tx.pads_delete(&UidArg { uid: uid.clone() })).map(drop)
            }
            other => Err(BackendError::Internal(format!("{other} has no library inverse"))),
        }
    }

    /// `crate.build`: a crate of the named tracks, a query's results or a suggestion chain.
    fn build_crate(&self, p: &Value) -> BackendResult<Value> {
        let tracks: Vec<String> = if p["tracks"].is_array() {
            uids(p, "tracks")
        } else if p["query"].is_object() {
            let mut query: Query = input(&p["query"])?;
            let mut found = Vec::new();
            loop {
                let page = self.lib(|tx| tx.tracks_query(&query))?;
                found.extend(page.tracks.into_iter().map(|t| t.uid));
                match page.next {
                    Some(next) => query.cursor = Some(next),
                    None => break found,
                }
            }
        } else {
            let chain = &p["chain"];
            let direction = serde_json::from_value(chain["direction"].clone()).ok();
            let bold = serde_json::from_value(chain["bold"].clone()).ok();
            let length = chain["length"].as_u64().unwrap_or(2) as usize;
            self.suggester
                .chain(chain["seed"].as_str().unwrap_or_default(), length, chain["from_crate"].as_str(), direction, bold, chain["require_stems"].as_bool().unwrap_or(false))
                .map_err(super::automix_error)?
        };
        let create = CrateCreate { parent: p["parent"].as_str().map(str::to_owned), kind: NodeKind::Crate, name: text(p, "name"), position: None, smart: None };
        let (node, added) = self.lib(|tx| {
            let node = tx.crates_create(&create)?;
            let added = if tracks.is_empty() { 0 } else { tx.crates_add(&CratesAdd { crate_: node.uid.clone(), tracks: tracks.clone(), position: None })?.added };
            Ok((node, added))
        })?;
        Ok(json!({"crate": node, "added": added}))
    }

    /// `set.plan`: plans the crate's or the named tracks and saves the arrangement as a new set.
    fn plan_set(&self, p: &Value) -> BackendResult<Value> {
        let library = self.handle()?;
        let listed = match p["crate"].as_str() {
            Some(uid) => crate::tracks::all(library, Some(uid)),
            None => crate::tracks::by_uid(library, &uids(p, "tracks")),
        }
        .map_err(|e| BackendError::owner(Domain::Library, "io_failed", e))?;
        let tracks: Vec<_> = self.suggester.automix_tracks(&listed).map_err(super::automix_error)?.into_iter().map(|(_, t)| t).collect();
        let options = match p.get("options") {
            Some(options) => serde_json::from_value(options.clone()).map_err(|e| invalid(format!("options: {e}")))?,
            None => crate::suggest::default_options(2),
        };
        let arrangement = self.suggester.plan_tracks(tracks, options, p["seed"].as_u64().unwrap_or(7)).map_err(super::automix_error)?;
        let set = LibrarySet { uid: new_uid(), name: text(p, "name"), arrangement: json_of(&arrangement)?, created_at: String::new(), updated_at: String::new() };
        json_of(self.lib(|tx| tx.sets_put(&set))?)
    }

    /// `track.relocate`: the path passed the client's grants, so it counts as chosen for the library's file checks.
    pub(super) fn relocate(&self, p: &Value) -> BackendResult<Value> {
        let path = text(p, "path");
        let uid = text(p, "uid");
        let chosen = self.library.picks().remember(Pick::File, Path::new(&path)).ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("{path} does not exist")))?;
        let held = self.lib(|tx| track(tx, &uid))?;
        let plugin_id = crate::tracks::location(&held).or(held.locations.first()).map_or(FILE_PLUGIN.to_owned(), |l| l.plugin_id.clone());
        let relocate = Relocate { uid, plugin_id, track_id: chosen.to_string_lossy().into_owned(), file: None };
        json_of(tauri::async_runtime::block_on(self.library.tracks_relocate(relocate)).map_err(super::library_error)?)
    }

    /// `grid.preset.save`: the pads loaded now, as a new preset or over `preset`.
    pub(super) fn save_preset(&self, p: &Value) -> BackendResult<Value> {
        let live = self.live.state();
        let clips = self.lib(|tx| tx.clips_list())?.clips;
        let store = self.handle()?.clip_store();
        let pads: Vec<Value> = live
            .pads
            .iter()
            .filter_map(|((row, column), state)| {
                let file = live.pad_clips.get(&(*row, *column))?;
                let clip = clips.iter().find(|c| crate::picks::within(Path::new(file), &store.join(&c.file)))?;
                Some(json!({"row": row, "column": column, "clip": clip.uid, "launch_mode": state["mode"]}))
            })
            .collect();
        let quantize = live.controls.get("grid.quantize").cloned().unwrap_or(json!("bar"));
        let uid = p["preset"].as_str().map_or_else(new_uid, str::to_owned);
        let preset: PadPreset = input(&json!({"uid": uid, "name": p["name"], "quantize": quantize, "pads": pads, "created_at": "", "updated_at": ""}))?;
        json_of(self.lib(|tx| tx.pads_put(&preset))?)
    }

    /// The `app.inspect` parts the shell knows; the executor picks those asked for.
    pub(super) fn inspect(&self) -> BackendResult<Value> {
        let live = self.live.state();
        let library = self.handle().ok();
        let mut out = Map::new();
        out.insert("workspace".into(), json!(self.workspace_now()));
        if let Some(library) = library {
            out.insert("library".into(), library_counts(library).map_err(super::library_error)?);
        }
        let decks: Vec<Value> = (1..=4u8)
            .filter(|d| live.decks.contains_key(d))
            .map(|d| {
                let deck = live.deck(d);
                let mut part = json!({"deck": d, "loaded": deck.is_loaded()});
                if !deck.is_loaded() {
                    return part;
                }
                let state = &deck.state;
                if let Some(found) = deck.track_hash().and_then(|hash| library?.tracks_lookup(&LookupTrack::Hash { content_hash: hash.to_owned() }).ok()) {
                    part["track"] = json!(found.uid);
                    part["title"] = json!(found.meta.title);
                    part["artist"] = json!(found.meta.artist);
                    if let Some(key) = found.analysis.as_ref().and_then(|a| a.key).or(found.meta.key) {
                        part["key"] = json!(key);
                    }
                }
                part["playing"] = json!(deck.is_playing());
                part["on_air"] = json!(live.on_air(d));
                for (field, value) in [("bpm", &state["bpm"]), ("beat", &state["beat"])] {
                    if value.is_number() {
                        part[field] = value.clone();
                    }
                }
                if let Some(pitch) = state["pitch_semitones"].as_f64() {
                    part["pitch_semitones"] = json!(pitch.round() as i64);
                }
                if let Some(sync) = state["sync"].as_str() {
                    part["sync"] = json!(sync);
                }
                part["loop"] = json!(state["loop"]["active"] == true);
                let loaded = deck.loaded.clone().unwrap_or(Value::Null);
                if let (Some(total), Some(rate)) = (loaded["duration_frames"].as_u64(), loaded["sample_rate"].as_u64()) {
                    let left = total.saturating_sub(state["position_frame"].as_u64().unwrap_or(0)) as f64 / rate.max(1) as f64;
                    part["remaining_s"] = json!(left / state["tempo_ratio"].as_f64().filter(|r| *r > 0.0).unwrap_or(1.0));
                }
                part
            })
            .collect();
        out.insert("decks".into(), json!(decks));
        let clock = live.clock.as_ref().filter(|c| c["bpm"].is_number()).map(|c| {
            json!({"bpm": c["bpm"], "beat": c["beat"], "bar": c["bar"].as_i64().unwrap_or(0), "beats_per_bar": c["beats_per_bar"].as_u64().unwrap_or(4), "source": c["source"], "master_deck": c["master_deck"]})
        });
        out.insert("clock".into(), clock.unwrap_or(Value::Null));
        let faders: Vec<f64> = (1..=4u8).filter(|d| live.decks.contains_key(d)).map(|d| live.control_f64(&format!("deck.{d}.fader"), 1.0)).collect();
        out.insert("mixer".into(), json!({"crossfader": live.control_f64("mixer.crossfader", 0.0), "master_gain": live.control_f64("mixer.master.gain", 1.0), "faders": faders}));
        let clips = library.and_then(|l| l.clips_list().ok()).map(|c| c.clips).unwrap_or_default();
        let store = library.map(Library::clip_store);
        let pads: Vec<Value> = live
            .pads
            .iter()
            .map(|((row, column), state)| {
                let mut pad = json!({"row": row, "column": column, "state": state["state"], "mode": state["mode"]});
                let file = live.pad_clips.get(&(*row, *column));
                if let (Some(file), Some(store)) = (file, &store) {
                    if let Some(clip) = clips.iter().find(|c| crate::picks::within(Path::new(file), &store.join(&c.file))) {
                        pad["clip"] = json!(clip.uid);
                        pad["name"] = json!(clip.name);
                    }
                }
                pad
            })
            .collect();
        out.insert("grid".into(), json!({"quantize": live.controls.get("grid.quantize").cloned().unwrap_or(json!("bar")), "pads": pads}));
        out.insert("output".into(), live.output_part());
        Ok(Value::Object(out))
    }

    fn workspace_now(&self) -> Value {
        json!(mint_studio_control::Backend::workspace(self))
    }
}


/// A `library.grid` that lacks `updated_at` reads as one with an empty stamp.
fn with_stamp(grid: &Value) -> Value {
    let mut grid = grid.clone();
    if let Some(fields) = grid.as_object_mut() {
        fields.entry("updated_at").or_insert(json!(""));
    }
    grid
}

/// An owner input that did not read, as the library's own error.
fn unread(error: BackendError) -> mint_studio_library::LibraryError {
    let message = match error {
        BackendError::Owner { message, .. } | BackendError::Timeout(message) | BackendError::Internal(message) => message,
        BackendError::Cancelled => "cancelled".into(),
    };
    mint_studio_library::LibraryError::new(mint_studio_library::ErrorCode::InvalidArgument, message)
}

/// The overrides `keys` held before: the old value where one was set, else cleared.
fn restore_overrides(was: &Track, keys: &[String]) -> Result<OverridesUpdate, String> {
    let meta = serde_json::to_value(&was.meta).map_err(|e| e.to_string())?;
    let held = serde_json::to_value(&was.overrides).map_err(|e| e.to_string())?;
    let mut update = Map::new();
    for key in keys {
        let overridden = held.as_array().is_some_and(|list| list.iter().any(|f| f == key));
        update.insert(key.clone(), if overridden { meta[key].clone() } else { Value::Null });
    }
    serde_json::from_value(Value::Object(update)).map_err(|e| e.to_string())
}

/// `control-inspect` `library`: revision and counts.
fn library_counts(library: &Library) -> Result<Value, mint_studio_library::LibraryError> {
    let count = |rule: Option<&str>| -> Result<(u64, u64), mint_studio_library::LibraryError> {
        let mut query = Query::new(1);
        query.filter = rule.map(|field| serde_json::from_value(json!({"match": "all", "rules": [{"field": field, "op": "is", "value": true}]})).expect("a flag rule reads"));
        let page = library.tracks_query(&query)?;
        Ok((page.total, page.revision))
    };
    let (tracks, revision) = count(None)?;
    let nodes = library.crates_tree()?.nodes;
    Ok(json!({
        "revision": revision,
        "tracks": tracks,
        "analyzed": count(Some("analyzed"))?.0,
        "with_stems": count(Some("has_stems"))?.0,
        "missing": count(Some("missing"))?.0,
        "crates": nodes.iter().filter(|n| n.kind == NodeKind::Crate).count(),
        "smart_crates": nodes.iter().filter(|n| n.kind == NodeKind::Smart).count(),
        "sets": library.sets_list()?.sets.len(),
        "clips": library.clips_list()?.clips.len(),
    }))
}
