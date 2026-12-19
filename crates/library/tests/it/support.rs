//! Shared helpers for the library's integration tests: temporary libraries, fictional tracks and
//! schema validation of every output.

use jsonschema::{Resource, Validator};
use mint_studio_library::*;
use serde::Serialize;
use serde_json::Value;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

pub fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

pub fn read(path: &str) -> Value {
    let text = std::fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
    serde_json::from_str(&text).unwrap()
}

/// A validator for one schema, with every schema of the repository registered for `$ref`.
pub fn validator(name: &str) -> Validator {
    let mut options = jsonschema::options();
    for entry in std::fs::read_dir(root().join("schemas")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            let value: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            if let Some(uri) = value["$id"].as_str() {
                let uri = uri.to_owned();
                options = options.with_resource(&uri, Resource::from_contents(value).unwrap());
            }
        }
    }
    options.build(&read(&format!("schemas/{name}.schema.json"))).unwrap()
}

/// Asserts that `value` serialises to an instance of schema `name`.
pub fn assert_schema<T: Serialize>(name: &str, value: &T) {
    let json = serde_json::to_value(value).unwrap();
    let v = validator(name);
    let errors: Vec<String> = v.iter_errors(&json).map(|e| format!("{e} at {}", e.instance_path)).collect();
    assert!(errors.is_empty(), "{name}: {errors:?}\n{json:#}");
}

pub struct TestLibrary {
    pub lib: Library,
    pub dir: tempfile::TempDir,
    pub db: PathBuf,
}

pub fn open() -> TestLibrary {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("library").join("library.db");
    let lib = Library::open(&OpenOptions { path: db.clone(), read_only: false }).unwrap();
    TestLibrary { lib, dir, db }
}

pub const LOCAL: &str = "org.mint.source.local-files";
pub const REMOTE: &str = "org.mint.source.mint";

/// A fictional local file track.
pub fn source(id: &str, title: &str, artist: &str) -> SourceTrack {
    SourceTrack { id: id.into(), title: title.into(), artist: artist.into(), content_change_token: Some("100-1000".into()), ..SourceTrack::default() }
}

pub fn ensure(lib: &Library, id: &str, title: &str, artist: &str) -> Track {
    let file = FileFacts { path: format!("/music/{id}"), size_bytes: 1000 };
    lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: source(id, title, artist), file: Some(file) }).unwrap()
}

pub fn hash(n: u64) -> String {
    format!("{n:064x}")
}

pub fn summary(bpm: Option<f64>, key: Option<Key>, energy: f64) -> AnalysisSummary {
    AnalysisSummary {
        bpm,
        key,
        key_confidence: key.map(|_| 0.62),
        energy: Some(energy),
        loudness_lufs: Some(-9.0),
        grid_trust: bpm.map(|_| 0.9),
        beats_per_bar: bpm.map(|_| 4),
        downbeat_index: bpm.map(|_| 0),
        analyzed_at: "2026-12-17T10:00:00Z".into(),
        analysis_version: 1,
    }
}

/// Gives a track a hash and an analysis summary.
pub fn analyse(lib: &Library, uid: &str, n: u64, bpm: f64, key: Key, energy: f64) {
    lib.tracks_set_content_hash(&SetContentHash { uid: uid.into(), content_hash: hash(n) }).unwrap();
    lib.tracks_set_analysis(&SetAnalysis { content_hash: hash(n), summary: summary(Some(bpm), Some(key), energy) }).unwrap();
}

pub fn key(tonic: u8, minor: bool) -> Key {
    Key { tonic, mode: if minor { Mode::Minor } else { Mode::Major } }
}

/// Records every event the library emits.
pub fn record(lib: &Library) -> (Subscription, Arc<Mutex<Vec<LibraryEvent>>>) {
    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let sub = lib.subscribe(move |e| sink.lock().unwrap().push(e.clone()));
    (sub, events)
}

pub fn query(limit: u32) -> Query {
    Query::new(limit)
}

/// Asserts that `value` is an instance of the schema node at `uri` (e.g. an engine `$defs` entry).
pub fn assert_ref<T: Serialize>(uri: &str, value: &T) {
    let json = serde_json::to_value(value).unwrap();
    let mut options = jsonschema::options();
    for entry in std::fs::read_dir(root().join("schemas")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            let schema: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
            if let Some(id) = schema["$id"].as_str() {
                let id = id.to_owned();
                options = options.with_resource(&id, Resource::from_contents(schema).unwrap());
            }
        }
    }
    let v = options.build(&serde_json::json!({ "$ref": uri })).unwrap();
    let errors: Vec<String> = v.iter_errors(&json).map(|e| format!("{e} at {}", e.instance_path)).collect();
    assert!(errors.is_empty(), "{uri}: {errors:?}\n{json:#}");
}

/// Waits for the final `library.job` event of `job` (done, failed or cancelled).
pub fn wait_job(events: &Arc<Mutex<Vec<LibraryEvent>>>, job: &str) -> LibraryEvent {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(120);
    loop {
        let found = events.lock().unwrap().iter().find(|e| matches!(e, LibraryEvent::Job { job: j, state, .. } if j == job && *state != JobState::Running)).cloned();
        if let Some(e) = found {
            return e;
        }
        assert!(std::time::Instant::now() < deadline, "job {job} did not finish");
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

/// The report path of a finished job, after checking it ended `done`.
pub fn done_report(event: &LibraryEvent) -> PathBuf {
    match event {
        LibraryEvent::Job { state: JobState::Done, report: Some(r), .. } => PathBuf::from(r),
        other => panic!("job did not finish done: {other:?}"),
    }
}

/// Generated stand-in audio bytes (the library never decodes them).
pub fn audio_bytes(seed: u8, len: usize) -> Vec<u8> {
    (0..len).map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed)).collect()
}
