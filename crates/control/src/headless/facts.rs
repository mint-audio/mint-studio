//! What analysis and automix read of library tracks: effective analysis results, beat grids, automix track facts,
//! suggestions, suggestion chains and planned sets (docs/control.md `library.suggest`, `crate.build`, `set.plan`;
//! docs/automix.md).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use mint_studio_analysis::types::{Mode as AnalysisMode, Section as AnalysisSection};
use mint_studio_analysis::{beat_grid, effective as apply_override, AnalysisResult, Override};
use mint_studio_automix::{
    plan, suggest, validate, Arrangement, Bold, CompileOptions, Current, Direction, Error as AutomixError, Facts, Key, Mode, Options, Playback, Request, SchemaVersion, Section, SectionKind, Severity,
    StemState, Stems, SuggestOptions, SuggestRequest, Track, TrackRef, Vibe, Stay,
};
use mint_studio_library::{LocationStatus, Track as LibraryTrack};
use serde_json::{json, Value};

use super::library::{query_uids, PAGE};
use super::ops::Ops;
use super::{analysis_error, code_name, input, output, HeadlessBackend};
use crate::backend::{BackendError, BackendResult};
use crate::protocol::Domain;

/// Most candidates one suggestion reads (`automix-suggest-request`).
const MAX_CANDIDATES: usize = 20_000;

fn automix_error(e: AutomixError) -> BackendError {
    let code = match &e {
        AutomixError::Request(_) => "request".to_owned(),
        AutomixError::Base(_) => "base".to_owned(),
        AutomixError::NoUsableTrack => "no_usable_track".to_owned(),
        AutomixError::LockedStemsNotReady(_) => "locked_stems_not_ready".to_owned(),
        AutomixError::Preview(_) => "preview".to_owned(),
        AutomixError::Options(_) => "options".to_owned(),
        AutomixError::Unplayable(diagnostics) => diagnostics.iter().find(|d| d.severity == Severity::Error).map_or("unplayable".to_owned(), |d| code_name(&d.code)),
    };
    BackendError::owner(Domain::Automix, code, e.to_string())
}

/// One library track by uid (aliases resolved).
pub(super) fn track(ops: &dyn Ops, uid: &str) -> BackendResult<LibraryTrack> {
    tracks(ops, &[uid.to_owned()])?.into_iter().next().ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("No track {uid}.")))
}

/// Library tracks by uid, in the order asked; unknown uids are left out.
pub(super) fn tracks(ops: &dyn Ops, uids: &[String]) -> BackendResult<Vec<LibraryTrack>> {
    let mut out = Vec::with_capacity(uids.len());
    for chunk in uids.chunks(PAGE as usize) {
        let got = ops.call("tracks_get", json!({"uids": chunk}))?;
        out.extend(input::<Vec<LibraryTrack>>(Domain::Library, got["tracks"].clone())?);
    }
    Ok(out)
}

/// `result` with the library's grid and key overrides of track `uid` applied.
pub(super) fn effective(ops: &dyn Ops, uid: &str, result: AnalysisResult) -> BackendResult<AnalysisResult> {
    let stored = ops.call("tracks_analysis_override", json!({"uid": uid}))?;
    if stored.is_null() {
        return Ok(result);
    }
    let over: Override = input(Domain::Analysis, stored)?;
    apply_override(&result, &over).map_err(|e| analysis_error(&e))
}

/// The cached analysis of a library track with its overrides applied; `None` when it has none yet.
pub(super) fn analysis_of(backend: &HeadlessBackend, ops: &dyn Ops, track: &LibraryTrack) -> BackendResult<Option<AnalysisResult>> {
    let Some(hash) = track.content_hash.as_deref() else { return Ok(None) };
    let analyzer = backend.analyzer();
    match analyzer.cache().result(hash, &analyzer.installed()) {
        Some(cached) => effective(ops, &track.uid, cached.result).map(Some),
        None => Ok(None),
    }
}

/// The analysis beat grid of a track in `deck.load` shape (no overrides), or null without one.
pub(super) fn analysis_grid(backend: &HeadlessBackend, ops: &dyn Ops, uid: &str) -> BackendResult<Option<Value>> {
    let track = track(ops, uid)?;
    let Some(hash) = track.content_hash.as_deref() else { return Ok(None) };
    let analyzer = backend.analyzer();
    let grid = analyzer.cache().result(hash, &analyzer.installed()).and_then(|cached| beat_grid(&cached.result));
    grid.map(output).transpose()
}

/// The location a track is read from: its primary one when available, else any available one.
pub(super) fn location(track: &LibraryTrack) -> Option<&mint_studio_library::Location> {
    let available = |l: &&mint_studio_library::Location| l.status == LocationStatus::Ok;
    track.locations.iter().filter(available).find(|l| l.primary).or_else(|| track.locations.iter().find(available))
}

fn section(s: &AnalysisSection) -> Option<Section> {
    let kind: SectionKind = serde_json::from_value(serde_json::to_value(s.kind).ok()?).ok()?;
    let start = f64::from(s.start_beat);
    Some(Section { start_beat: start, end_beat: start + f64::from(s.beats), kind, energy: Some(s.energy), has_voice: s.has_voice })
}

/// The automix track of a library track with an effective analysis that has a beat grid; `None` for one automix cannot
/// place (no available location, gridless).
pub(super) fn automix_track(backend: &HeadlessBackend, track: &LibraryTrack, result: &AnalysisResult) -> Option<Track> {
    let location = location(track)?;
    let grid = result.grid.as_ref()?;
    let stems = match mint_studio_analysis::stems::newest(&backend.paths().cache, &result.track_hash) {
        Some(entry) => Stems { state: StemState::Ready, model_id: Some(entry.model_id) },
        None => Stems { state: StemState::Absent, model_id: None },
    };
    Some(Track {
        track: TrackRef { plugin_id: location.plugin_id.clone(), track_id: location.track_id.clone() },
        title: Some(track.meta.title.clone()).filter(|t| !t.is_empty()),
        artist: Some(track.meta.artist.clone()).filter(|a| !a.is_empty()),
        track_hash: result.track_hash.clone(),
        duration_seconds: result.duration_seconds,
        bpm: result.bpm?,
        beats: grid.beats.clone(),
        downbeat_index: grid.downbeat_index,
        beats_per_bar: grid.beats_per_bar,
        key: result.key.as_ref().map(|k| Key { tonic: k.tonic, mode: if k.mode == AnalysisMode::Major { Mode::Major } else { Mode::Minor } }),
        energy: result.energy,
        stems,
        sections: result.sections.iter().filter_map(section).collect(),
    })
}

/// Automix tracks of library tracks by uid, in order, with their uids; those automix cannot place are left out.
fn automix_tracks(backend: &HeadlessBackend, ops: &dyn Ops, uids: &[String]) -> BackendResult<Vec<(String, Track)>> {
    let mut out = Vec::new();
    for held in tracks(ops, uids)? {
        if let Some(result) = analysis_of(backend, ops, &held)? {
            if let Some(track) = automix_track(backend, &held, &result) {
                out.push((held.uid.clone(), track));
            }
        }
    }
    Ok(out)
}

/// The automix track of one library track, or why it cannot be used.
fn placeable(backend: &HeadlessBackend, ops: &dyn Ops, uid: &str) -> BackendResult<Track> {
    let held = track(ops, uid)?;
    let result = analysis_of(backend, ops, &held)?.ok_or_else(|| BackendError::owner(Domain::Automix, "request", format!("{} has not been analysed", held.meta.title)))?;
    automix_track(backend, &held, &result).ok_or_else(|| BackendError::owner(Domain::Automix, "request", format!("{} has no beat grid or no available location", held.meta.title)))
}

/// Track uids of a crate, or of the whole library.
fn candidates_of(ops: &dyn Ops, crate_uid: Option<&str>) -> BackendResult<Vec<String>> {
    let query = match crate_uid {
        Some(uid) => json!({"scope": {"crate": uid}}),
        None => json!({}),
    };
    let mut uids = query_uids(ops, query)?;
    uids.truncate(MAX_CANDIDATES);
    Ok(uids)
}

struct SuggestParams<'a> {
    from: &'a str,
    crate_uid: Option<&'a str>,
    limit: u16,
    direction: Direction,
    bold: Bold,
    max_shift_semitones: u8,
    require_stems: bool,
    exclude: &'a BTreeSet<String>,
}

/// Ranked suggestions to follow `from`, each with the uid of its library track added.
fn ranked(backend: &HeadlessBackend, ops: &dyn Ops, p: &SuggestParams) -> BackendResult<Value> {
    let from = placeable(backend, ops, p.from)?;
    let mut uids = candidates_of(ops, p.crate_uid)?;
    uids.retain(|uid| uid != p.from && !p.exclude.contains(uid));
    let candidates = automix_tracks(backend, ops, &uids)?;
    if candidates.is_empty() {
        return Err(BackendError::owner(Domain::Automix, "request", "no analysed track with a beat grid to suggest"));
    }
    let by_ref: HashMap<(String, String), String> = candidates.iter().map(|(uid, t)| ((t.track.plugin_id.clone(), t.track.track_id.clone()), uid.clone())).collect();
    let request = SuggestRequest {
        schema_version: SchemaVersion,
        current: vec![Current { facts: Facts::of(&from), shift_semitones: 0, beat: None }],
        candidates: candidates.iter().map(|(_, t)| Facts::of(t)).collect(),
        options: SuggestOptions { limit: p.limit, direction: p.direction, bold: p.bold, max_shift_semitones: p.max_shift_semitones, require_stems: p.require_stems, master_bpm: None },
    };
    let mut out = output(suggest(&request).map_err(automix_error)?)?;
    for suggestion in out["suggestions"].as_array_mut().into_iter().flatten() {
        let key = (suggestion["track"]["plugin_id"].as_str().unwrap_or_default().to_owned(), suggestion["track"]["track_id"].as_str().unwrap_or_default().to_owned());
        if let Some(uid) = by_ref.get(&key) {
            suggestion["uid"] = json!(uid);
        }
    }
    Ok(out)
}

fn enum_param<T: serde::de::DeserializeOwned>(value: &Value, default: T) -> BackendResult<T> {
    if value.is_null() {
        Ok(default)
    } else {
        input(Domain::Automix, value.clone())
    }
}

/// `library.suggest`. Headless there is no master deck, so a track is required.
pub(super) fn suggest_params(backend: &HeadlessBackend, ops: &dyn Ops, p: &Value) -> BackendResult<Value> {
    let from = p["track"].as_str().ok_or_else(|| BackendError::Internal("library.suggest without a track reached the headless backend; the executor refuses it".into()))?;
    let exclude = BTreeSet::new();
    ranked(
        backend,
        ops,
        &SuggestParams {
            from,
            crate_uid: p["crate"].as_str(),
            limit: p["limit"].as_u64().unwrap_or(20).clamp(1, 200) as u16,
            direction: enum_param(&p["direction"], Direction::Any)?,
            bold: enum_param(&p["bold"], Bold::Club)?,
            max_shift_semitones: p["max_shift_semitones"].as_u64().unwrap_or(2).min(2) as u8,
            require_stems: p["require_stems"].as_bool().unwrap_or(false),
            exclude: &exclude,
        },
    )
}

/// `crate.build` `chain`: from `seed`, repeatedly the top suggestion not yet in the chain.
pub(super) fn chain(backend: &HeadlessBackend, ops: &dyn Ops, chain: &Value) -> BackendResult<Vec<String>> {
    let seed = chain["seed"].as_str().unwrap_or_default().to_owned();
    let length = chain["length"].as_u64().unwrap_or(2) as usize;
    let direction = enum_param(&chain["direction"], Direction::Any)?;
    let bold = enum_param(&chain["bold"], Bold::Club)?;
    let mut order = vec![track(ops, &seed)?.uid];
    let mut taken: BTreeSet<String> = order.iter().cloned().collect();
    while order.len() < length {
        let current = order.last().cloned().unwrap_or_default();
        let params = SuggestParams {
            from: &current,
            crate_uid: chain["from_crate"].as_str(),
            limit: 1,
            direction,
            bold,
            max_shift_semitones: 2,
            require_stems: chain["require_stems"].as_bool().unwrap_or(false),
            exclude: &taken,
        };
        let next = match ranked(backend, ops, &params) {
            Ok(found) => found["suggestions"][0]["uid"].as_str().map(str::to_owned),
            Err(BackendError::Owner { domain: Domain::Automix, code, .. }) if code == "request" && order.len() > 1 => None,
            Err(e) => return Err(e),
        };
        let Some(next) = next else { break };
        taken.insert(next.clone());
        order.push(next);
    }
    Ok(order)
}

fn now() -> String {
    chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn default_options() -> Options {
    Options { vibe: Vibe::Smooth, bold: Bold::Club, stay: Stay::Medium, size: None, lead: false, max_decks: 2, load_lead_ms: None }
}

/// `set.plan`: an automix arrangement of the crate's or the listed tracks, saved as a new set.
pub(super) fn plan_set(backend: &HeadlessBackend, ops: &dyn Ops, p: &Value) -> BackendResult<Value> {
    let uids: Vec<String> = match p["tracks"].as_array() {
        Some(list) => list.iter().filter_map(|t| t.as_str().map(str::to_owned)).collect(),
        None => candidates_of(ops, p["crate"].as_str())?,
    };
    let placed = automix_tracks(backend, ops, &uids)?;
    let options = match p.get("options") {
        Some(options) => input(Domain::Automix, options.clone())?,
        None => default_options(),
    };
    let request = Request { schema_version: SchemaVersion, seed: p["seed"].as_u64().unwrap_or(1), options, tracks: placed.into_iter().map(|(_, t)| t).collect(), base: None, preview: None };
    let arrangement = with_songs(plan(&request).map_err(automix_error)?)?;
    let stamp = now();
    let set = json!({"uid": ulid::Ulid::new().to_string(), "name": p["name"], "arrangement": output(&arrangement)?, "created_at": stamp, "updated_at": stamp});
    ops.call("sets_put", set)
}

/// An arrangement that places at least one song; one that leaves out every track is automix's failure, with its first
/// diagnostic (`no_fit`…) as the code, not a set the library would refuse.
fn with_songs(arrangement: Arrangement) -> BackendResult<Arrangement> {
    if !arrangement.songs.is_empty() {
        return Ok(arrangement);
    }
    Err(match arrangement.diagnostics.first() {
        Some(why) => BackendError::owner(Domain::Automix, code_name(&why.code), why.message.clone()),
        None => BackendError::owner(Domain::Automix, "no_usable_track", "automix placed none of the tracks"),
    })
}

/// The automix tracks an arrangement's songs name, found by track hash.
pub(super) fn arrangement_tracks(backend: &HeadlessBackend, ops: &dyn Ops, arrangement: &Arrangement) -> BackendResult<Vec<Track>> {
    let mut out: Vec<Track> = Vec::new();
    for song in &arrangement.songs {
        if out.iter().any(|t| t.track_hash == song.track_hash) {
            continue;
        }
        let held: LibraryTrack = input(Domain::Library, ops.call("tracks_lookup", json!({"content_hash": song.track_hash}))?)?;
        let mut track = placeable(backend, ops, &held.uid)?;
        track.track = song.track.clone();
        out.push(track);
    }
    Ok(out)
}

/// The decoded file of each full-mix song (no `model_id`) by track hash, for `CompileOptions.mix_files`
/// (docs/automix.md, Full-mix songs): a song whose track has no local file is `source_unavailable`.
pub(super) fn mix_files(ops: &dyn Ops, arrangement: &Arrangement) -> BackendResult<BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    for song in arrangement.songs.iter().filter(|s| s.model_id.is_none()) {
        if out.contains_key(&song.track_hash) {
            continue;
        }
        let held: LibraryTrack = input(Domain::Library, ops.call("tracks_lookup", json!({"content_hash": song.track_hash}))?)?;
        let path = super::stems::local_file(&held).ok_or_else(|| {
            BackendError::owner(Domain::Library, "source_unavailable", format!("{} plays its full mix but has no local file; tracks of other sources play in the app", held.meta.title))
        })?;
        out.insert(song.track_hash.clone(), path);
    }
    Ok(out)
}

/// `set.put`: refused when automix finds an error in the arrangement, else saved.
pub(super) fn put_set(backend: &HeadlessBackend, ops: &dyn Ops, p: &Value) -> BackendResult<Value> {
    let set = p["set"].clone();
    let arrangement: Arrangement = input(Domain::Automix, set["arrangement"].clone())?;
    let tracks = arrangement_tracks(backend, ops, &arrangement)?;
    let options = CompileOptions::new(48_000, Playback::Export);
    if let Some(error) = validate(&arrangement, &tracks, &options).into_iter().find(|d| d.severity == Severity::Error) {
        return Err(BackendError::owner(Domain::Automix, code_name(&error.code), error.message));
    }
    ops.call("sets_put", set)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty_arrangement(diagnostics: Value) -> Arrangement {
        serde_json::from_value(json!({
            "schema_version": 1, "id": "plan", "revision": 1, "seed": 1, "options": default_options(), "beats_per_bar": 4,
            "tempo": [], "total_beats": 0.0, "songs": [], "lanes": [], "parts": [], "transitions": [], "scenes": [], "excluded": [],
            "diagnostics": diagnostics,
        }))
        .unwrap()
    }

    #[test]
    fn a_plan_without_songs_is_automix_failure_with_its_diagnostic() {
        let none_fit = empty_arrangement(json!([{"code": "no_fit", "severity": "warning", "message": "Fictional tune is too short to mix"}]));
        assert_eq!(with_songs(none_fit), Err(BackendError::owner(Domain::Automix, "no_fit", "Fictional tune is too short to mix")));
        let silent = empty_arrangement(json!([]));
        assert!(matches!(with_songs(silent), Err(BackendError::Owner { domain: Domain::Automix, code, .. }) if code == "no_usable_track"));
    }
}
