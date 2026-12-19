//! Offline renders with no app and no device (docs/control.md, Offline render): a fresh engine on the offline backend
//! runs one `export.start` whose script loads the stems and plays them, or plays a compiled set. The library's
//! [`Host`](mint_studio_library::Host) for rekordbox and club exports lives here too, since its rendered edits take the
//! same path.

use std::path::{Path, PathBuf};
use std::time::Duration;

use mint_studio_automix::{compile, Arrangement, Clock, CompileOptions, Playback};
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::{Engine, EngineConfig};
use mint_studio_library::{BeatGrid, ErrorCode, LibraryError, Located, RenderEdit, StemsInfo, Track as LibraryTrack};
use serde_json::{json, Value};

use super::facts::{self, location};
use super::ops::Ops;
use super::{input, output, stems, DataPaths, HeadlessBackend, SharedAnalyzer};
use crate::backend::{BackendError, BackendResult};
use crate::jobs::JobHandle;
use crate::protocol::Domain;

/// How often the render loop looks at the engine's events.
const POLL: Duration = Duration::from_millis(5);

/// One export: what the engine renders and where.
struct Export {
    path: PathBuf,
    sample_rate: u32,
    bit_depth: u8,
    frames: u64,
    script: Vec<Value>,
}

fn engine_error(code: &str, message: impl Into<String>) -> BackendError {
    BackendError::owner(Domain::Engine, code, message)
}

/// The output path, absolute, in a folder that exists (`io_error` otherwise).
fn output_path(raw: &str) -> BackendResult<PathBuf> {
    let path = std::path::absolute(raw).map_err(|e| engine_error("io_error", format!("{raw}: {e}")))?;
    match path.parent() {
        Some(folder) if folder.is_dir() => Ok(path),
        _ => Err(engine_error("io_error", format!("the folder of {} does not exist", path.display()))),
    }
}

/// Runs `write` on a new temp file beside `path`, then renames it onto `path`: a link already at `path` is replaced,
/// never followed, so the file written is the one the client's grants were checked against. The temp file is removed
/// when `write` or the rename fails.
fn write_beside<T>(path: &Path, write: impl FnOnce(&Path) -> BackendResult<T>) -> BackendResult<T> {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(engine_error("io_error", format!("{} names no file", path.display())));
    };
    let temp = folder.join(format!(".{}.{}.part", name.to_string_lossy(), ulid::Ulid::new()));
    let written = write(&temp).and_then(|value| {
        std::fs::rename(&temp, path).map(|_| value).map_err(|e| engine_error("io_error", format!("{}: {e}", path.display())))
    });
    if written.is_err() {
        let _ = std::fs::remove_file(&temp);
    }
    written
}

/// Renders `export` on a fresh offline engine into a temp file renamed onto its path, reporting progress to `job`
/// (when given) and stopping when it is cancelled. Answers the frames written.
fn run_export(cache: &Path, export: Export, job: Option<&JobHandle>) -> BackendResult<u64> {
    let path = export.path.clone();
    write_beside(&path, |temp| render(cache, Export { path: temp.to_path_buf(), ..export }, job))
}

fn render(cache: &Path, export: Export, job: Option<&JobHandle>) -> BackendResult<u64> {
    let request = StreamRequest { buffer_frames: 256, sample_rate: export.sample_rate, ..StreamRequest::default() };
    let mut engine = Engine::open(EngineConfig { cache: cache.to_path_buf(), request }, Offline).map_err(|e| engine_error("internal", format!("{e:?}")))?;
    let id = format!("render-{}", ulid::Ulid::new());
    let start = json!({
        "v": 1, "seq": 1, "client": "ui", "cmd": "export.start", "export_id": id, "path": export.path.to_string_lossy(), "format": "wav",
        "sample_rate": export.sample_rate, "bit_depth": export.bit_depth, "duration_frames": export.frames, "script": export.script,
    });
    engine.handle_text(&start.to_string());
    let mut cancelling = false;
    loop {
        for event in engine.poll() {
            let event: Value = serde_json::from_str(&event.to_json()).map_err(|e| BackendError::Internal(format!("an engine event does not read: {e}")))?;
            let ours = event["export_id"] == json!(id) || event["seq"] == json!(1);
            match event["event"].as_str() {
                Some("export.progress") if ours => {
                    if let Some(job) = job {
                        job.progress((event["fraction"].as_f64().unwrap_or(0.0) * 1000.0) as u64, Some(1000));
                    }
                }
                Some("export.done") if ours => return Ok(event["frames"].as_u64().unwrap_or(export.frames)),
                Some("error") if ours => {
                    if cancelling {
                        return Err(BackendError::Cancelled);
                    }
                    return Err(engine_error(event["code"].as_str().unwrap_or("export_failed"), event["message"].as_str().unwrap_or("the export failed")));
                }
                _ => {}
            }
        }
        if !cancelling && job.is_some_and(JobHandle::is_cancelled) {
            cancelling = true;
            engine.handle_text(&json!({"v": 1, "seq": 2, "client": "ui", "cmd": "export.cancel", "export_id": id}).to_string());
        }
        std::thread::sleep(POLL);
    }
}

/// The track's own rate when the engine renders it natively, else 48 kHz.
fn default_rate(rate: u32) -> u32 {
    if rate == 44_100 || rate == 48_000 {
        rate
    } else {
        48_000
    }
}

/// The seconds of the timeline an edit list plays on `grid` (`Σ beats[source_beat + beats] − beats[source_beat]`).
fn timeline_seconds(grid: &[f64], regions: &[mint_studio_library::Region]) -> BackendResult<f64> {
    let mut seconds = 0.0;
    for region in regions {
        let (start, end) = (region.source_beat as usize, (region.source_beat + region.beats) as usize);
        match (grid.get(start), grid.get(end)) {
            (Some(a), Some(b)) => seconds += b - a,
            _ => return Err(engine_error("invalid_value", format!("region at beat {} runs past the beat grid", region.source_beat))),
        }
    }
    Ok(seconds)
}

/// What a render plays: the track's done stems, or its decoded full mix when it has none and none can be made.
enum Material {
    Stems(StemsInfo),
    Mix(String),
}

/// The script that plays one track (with its edit list, if any) from frame 0.
fn track_script(track_ref: Value, material: &Material, hash: &str, grid: Option<&Value>, regions: Option<&[mint_studio_library::Region]>) -> BackendResult<Vec<Value>> {
    let mut load = json!({"v": 1, "seq": 0, "client": "ui", "at": {"frame": 0}, "cmd": "deck.load", "deck": 1, "track": track_ref, "prepare": true});
    match material {
        Material::Stems(stems) => load["stems"] = json!({"track_hash": hash, "model_id": stems.model_id}),
        Material::Mix(path) => load["mix"] = json!({"path": path, "track_hash": hash}),
    }
    if let Some(grid) = grid {
        load["beat_grid"] = grid.clone();
    }
    if let Some(regions) = regions {
        load["edit"] = output(regions)?;
    }
    Ok(vec![load, json!({"v": 1, "seq": 1, "client": "ui", "at": {"frame": 0}, "cmd": "deck.play", "deck": 1})])
}

/// What `export.track` renders of `track`: its done stems; else, when stems can be made here, the stems of a split run
/// now; else its decoded full mix. Answers the track as it is afterwards (a split records its hash) and the material.
fn material(backend: &HeadlessBackend, ops: &dyn Ops, track: LibraryTrack, job: &JobHandle) -> BackendResult<(LibraryTrack, Material)> {
    let done = |track: &LibraryTrack| track.content_hash.as_deref().and_then(|h| stems_info(&backend.paths().cache, h));
    if let Some(stems) = done(&track) {
        return Ok((track, Material::Stems(stems)));
    }
    if !stems::can_split(backend)? {
        if track.content_hash.is_none() || facts::analysis_of(backend, ops, &track)?.is_none() {
            return Err(BackendError::owner(Domain::Analysis, "invalid_input", format!("{} has no stems, none can be made here, and it has not been analysed; analyse it first to render its full mix", track.uid)));
        }
        let path = stems::local_file(&track).ok_or_else(|| BackendError::owner(Domain::Library, "source_unavailable", format!("{} has no local file to render; tracks of other sources render in the app", track.uid)))?;
        return Ok((track, Material::Mix(path)));
    }
    stems::split(backend, std::slice::from_ref(&track.uid), None, false, job)?;
    let track = facts::track(ops, &track.uid)?;
    let stems = done(&track).ok_or_else(|| BackendError::owner(Domain::Stems, "cache_io_failed", format!("{} has no finished stems after the split", track.uid)))?;
    Ok((track, Material::Stems(stems)))
}

/// `export.track`: the track's stems (split first when missing, or its full mix when no stems can be made), its
/// effective grid and the edit list, rendered.
pub(super) fn export_track(backend: &HeadlessBackend, ops: &dyn Ops, p: &Value, job: &JobHandle) -> BackendResult<Value> {
    let uid = p["track"].as_str().unwrap_or_default();
    let path = output_path(p["path"].as_str().unwrap_or_default())?;
    let (track, material) = material(backend, ops, facts::track(ops, uid)?, job)?;
    let hash = track.content_hash.clone().unwrap_or_default();
    let place = location(&track).ok_or_else(|| BackendError::owner(Domain::Library, "source_unavailable", format!("{uid} has no available location")))?;
    let track_ref = json!({"plugin_id": place.plugin_id, "track_id": place.track_id});
    let analysis = facts::analysis_of(backend, ops, &track)?;
    let grid = analysis.as_ref().and_then(mint_studio_analysis::beat_grid);
    let own_rate = match &material {
        Material::Stems(stems) => Some(stems.sample_rate),
        Material::Mix(_) => analysis.as_ref().map(|a| a.decode_sample_rate),
    };
    let sample_rate = p["sample_rate"].as_u64().map_or_else(|| own_rate.map_or(48_000, default_rate), |r| r as u32);
    let bit_depth = p["bit_depth"].as_u64().unwrap_or(24) as u8;
    let (regions, seconds) = match p["edit"].as_str() {
        Some(edit) => {
            let lists = ops.call("edits_list", json!({"track": track.uid}))?;
            let list = lists["edit_lists"].as_array().into_iter().flatten().find(|l| l["uid"] == json!(edit)).cloned();
            let list: mint_studio_library::EditList = input(Domain::Library, list.ok_or_else(|| BackendError::owner(Domain::Library, "not_found", format!("track {uid} has no edit list {edit}")))?)?;
            let beats = &grid.as_ref().ok_or_else(|| engine_error("invalid_value", format!("{uid} has no beat grid for its edit list")))?.beats;
            let seconds = timeline_seconds(beats, &list.regions)?;
            (Some(list.regions), seconds)
        }
        None => {
            let seconds = analysis.as_ref().map(|a| a.duration_seconds).or_else(|| mint_studio_analysis::stems::newest(&backend.paths().cache, &hash).map(|e| e.meta.duration_seconds));
            (None, seconds.ok_or_else(|| engine_error("invalid_value", format!("{uid} has no known duration")))?)
        }
    };
    let grid = grid.map(output).transpose()?;
    let script = track_script(track_ref, &material, &hash, grid.as_ref(), regions.as_deref())?;
    let frames = (seconds * f64::from(sample_rate)).round() as u64;
    let written = run_export(&backend.paths().cache, Export { path: path.clone(), sample_rate, bit_depth, frames, script }, Some(job))?;
    Ok(json!({
        "path": path.to_string_lossy(), "frames": written, "sample_rate": sample_rate, "bit_depth": bit_depth, "seconds": written as f64 / f64::from(sample_rate),
        "stems": matches!(material, Material::Stems(_)),
    }))
}

/// `export.set`: the set's arrangement compiled for an export and rendered.
pub(super) fn export_set(backend: &HeadlessBackend, ops: &dyn Ops, p: &Value, job: &JobHandle) -> BackendResult<Value> {
    let path = output_path(p["path"].as_str().unwrap_or_default())?;
    let set = ops.call("sets_get", json!({"uid": p["uid"]}))?;
    let arrangement: Arrangement = input(Domain::Automix, set["arrangement"].clone())?;
    let tracks = facts::arrangement_tracks(backend, ops, &arrangement)?;
    let sample_rate = p["sample_rate"].as_u64().unwrap_or(48_000) as u32;
    let bit_depth = p["bit_depth"].as_u64().unwrap_or(24) as u8;
    let options = CompileOptions { mix_files: facts::mix_files(ops, &arrangement)?, ..CompileOptions::new(sample_rate, Playback::Export) };
    let commands = compile(&arrangement, &tracks, &options)
        .map_err(|e| BackendError::owner(Domain::Automix, "unplayable", e.to_string()))?;
    let script = commands.iter().enumerate().map(|(i, c)| output(c.wire(i as u64))).collect::<BackendResult<Vec<_>>>()?;
    let frames = Clock::new(&arrangement.tempo, sample_rate).frame(arrangement.total_beats);
    let written = run_export(&backend.paths().cache, Export { path: path.clone(), sample_rate, bit_depth, frames, script }, Some(job))?;
    Ok(json!({"path": path.to_string_lossy(), "frames": written, "sample_rate": sample_rate, "bit_depth": bit_depth, "seconds": written as f64 / f64::from(sample_rate)}))
}

/// The newest finished stems entry of a track.
fn stems_info(cache: &Path, hash: &str) -> Option<StemsInfo> {
    mint_studio_analysis::stems::newest(cache, hash).map(|entry| StemsInfo { model_id: entry.model_id, sample_rate: entry.meta.sample_rate })
}

/// The library's [`Host`](mint_studio_library::Host) headless: no source plugins run here, so files stay file
/// locations and remote tracks cannot be resolved; grids and stems come from the caches; edits render offline.
pub(super) struct Host {
    paths: DataPaths,
    analyzer: SharedAnalyzer,
}

impl Host {
    pub fn new(paths: DataPaths, analyzer: SharedAnalyzer) -> Self {
        Host { paths, analyzer }
    }
}

impl mint_studio_library::Host for Host {
    fn locate(&self, _path: &str) -> Option<Located> {
        None
    }

    fn analysis_grid(&self, content_hash: &str) -> Option<BeatGrid> {
        let analyzer = self.analyzer.get(&self.paths);
        let cached = analyzer.cache().result(content_hash, &analyzer.installed())?;
        let grid = mint_studio_analysis::beat_grid(&cached.result)?;
        Some(BeatGrid { beats: grid.beats, bpm: grid.bpm, downbeat_index: grid.downbeat_index, beats_per_bar: grid.beats_per_bar })
    }

    fn resolve_file(&self, plugin_id: &str, _track_id: &str) -> Result<PathBuf, LibraryError> {
        Err(LibraryError::new(ErrorCode::SourceUnavailable, format!("{plugin_id} runs in the app; start Mint Studio to export its tracks")))
    }

    fn stems(&self, content_hash: &str) -> Option<StemsInfo> {
        stems_info(&self.paths.cache, content_hash)
    }

    fn render_edit(&self, request: &RenderEdit) -> Result<(), LibraryError> {
        let failed = |e: BackendError| LibraryError::new(ErrorCode::IoFailed, e.to_error().message);
        let (material, sample_rate) = match &request.stems {
            Some(stems) => (Material::Stems(stems.clone()), stems.sample_rate),
            None => {
                let analyzer = self.analyzer.get(&self.paths);
                let cached = analyzer.cache().result(&request.content_hash, &analyzer.installed()).ok_or_else(|| LibraryError::new(ErrorCode::NotFound, "the track has no stems and has not been analysed, so its full mix has no known sample rate"))?;
                (Material::Mix(request.source.to_string_lossy().into_owned()), cached.result.decode_sample_rate)
            }
        };
        let seconds = timeline_seconds(&request.beat_grid.beats, &request.edit_list.regions).map_err(failed)?;
        let grid = output(&request.beat_grid).map_err(failed)?;
        let track_ref = json!({"plugin_id": mint_studio_library::FILE_PLUGIN, "track_id": request.track});
        let script = track_script(track_ref, &material, &request.content_hash, Some(&grid), Some(&request.edit_list.regions)).map_err(failed)?;
        let frames = (seconds * f64::from(sample_rate)).round() as u64;
        run_export(&self.paths.cache, Export { path: request.output.clone(), sample_rate, bit_depth: 16, frames, script }, None).map(drop).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_link_at_the_output_is_replaced_not_followed() {
        let dir = tempfile::tempdir().unwrap();
        let outside = dir.path().join("outside.wav");
        let output = dir.path().join("mix.wav");
        std::os::unix::fs::symlink(&outside, &output).unwrap();
        write_beside(&output, |temp| std::fs::write(temp, b"audio").map_err(|e| engine_error("io_error", e.to_string()))).unwrap();
        assert!(!outside.exists(), "the link's target was written");
        assert!(!output.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(std::fs::read(&output).unwrap(), b"audio");
    }

    #[test]
    fn a_failed_write_leaves_no_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let output = dir.path().join("mix.wav");
        let failed = write_beside(&output, |temp| {
            std::fs::write(temp, b"part").unwrap();
            Err::<(), _>(engine_error("export_failed", "the render failed"))
        });
        assert!(failed.is_err());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0, "the temp file stays behind");
    }
}
