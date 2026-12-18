//! The executor over the shell's backend with a temp library and no engine: undo and redo of library commands, scripts
//! that roll back, forwarding to the UI's runner and `app.inspect` against its schema.
use std::sync::mpsc::Receiver;
use std::time::Instant;

use mint_studio_analysis::ModelSet;
use mint_studio_control::channel::{attach, Hello};
use mint_studio_engine::backend::{Offline, StreamRequest};
use mint_studio_engine::{Engine, EngineConfig};
use mint_studio_library::CrateTree;
use mint_studio_plugin_host::keychain::MemoryKeychain;
use mint_studio_stems::provision::DataDirs;

use super::*;
use crate::automix::Automix;
use crate::engine_host::{EngineHost, Pump};
use crate::library_service::{self, Deps};
use crate::plugins::{node_runtime, PluginPaths};
use crate::prep::PrepContext;

struct Fixture {
    control: ControlService,
    library: Library,
    requests: Receiver<Value>,
    root: PathBuf,
    /// Every client list the channel reported.
    clients: Arc<Mutex<Vec<Vec<ConnectedClient>>>>,
    _runtime: tokio::runtime::Runtime,
}

fn fixture(name: &str) -> Fixture {
    fixture_with(name, Live::default())
}

/// A fixture whose engine commands go through `live`.
fn fixture_with(name: &str, live: Live) -> Fixture {
    let root = crate::testutil::scratch_dir(name);
    let runtime = tokio::runtime::Runtime::new().unwrap();
    let paths = PluginPaths { data_root: root.join("plugin-data"), state_file: root.join("plugins.json"), audio_cache: root.join("audio") };
    let plugins = Arc::new(PluginService::with_keychain(paths, node_runtime(None), Arc::new(MemoryKeychain::default())).unwrap());
    let opened = library_service::open(&root.join("library"));
    let library = opened.as_ref().unwrap().clone();
    let analysis = Arc::new(AnalysisService::start(&root.join("cache"), ModelSet::none(), 1, Some(library.clone()), Arc::new(|_| {})));
    let deps = Deps { plugins: plugins.clone(), analysis: analysis.clone(), cache_dir: root.join("cache"), models_dir: root.join("models"), runtime: runtime.handle().clone() };
    let service = Arc::new(LibraryService::new(opened, root.join("library"), deps, Arc::new(|_| {})));
    let dirs = DataDirs::under(&root);
    let splitter = Arc::new(Splitter::new(PrepContext { cache_dir: dirs.cache.clone(), models_dir: dirs.models.clone(), runtime_dir: dirs.runtime.clone() }));
    let setup = Arc::new(SetupService::new(dirs, root.join("stem-sources.json"), splitter.clone(), Arc::new(|_| {})));
    let sample_rate = Arc::new(Mutex::new(48_000));
    let suggester = Arc::new(Suggester::new(service.clone(), analysis.clone(), root.join("cache"), live.clone(), Automix::default(), sample_rate.clone()));
    let services = Services { library: service, analysis, plugins, splitter, setup, suggester, live, cache_dir: root.join("cache") };
    let (sender, requests) = channel();
    let sender = Mutex::new(sender);
    let clients: Arc<Mutex<Vec<Vec<ConnectedClient>>>> = Arc::default();
    let seen = clients.clone();
    let sink: ClientsSink = Arc::new(move |list: &[ConnectedClient]| seen.lock().unwrap().push(list.to_vec()));
    let control = ControlService::new(services, Arc::new(move |request| sender.lock().unwrap().send(request).unwrap()), sink, root.join("data"), "0.1.0-test");
    Fixture { control, library, requests, root, clients, _runtime: runtime }
}

fn run(fixture: &Fixture, command: &str, params: Value) -> Value {
    fixture.control.run_for_ui(Request::new(command, params))
}

fn crate_names(library: &Library) -> Vec<String> {
    let CrateTree { nodes, .. } = library.crates_tree().unwrap();
    nodes.into_iter().map(|n| n.name).collect()
}

#[test]
fn library_commands_undo_and_redo() {
    let f = fixture("control-undo");
    let created = run(&f, "crate.create", json!({"name": "Warm-up", "kind": "crate"}));
    assert_eq!(created["ok"], true, "{created}");
    assert_eq!(created["undo"], true);
    let uid = created["result"]["uid"].as_str().unwrap().to_owned();
    let renamed = run(&f, "crate.rename", json!({"uid": uid, "name": "Peak time"}));
    assert_eq!(renamed["ok"], true, "{renamed}");
    assert_eq!(crate_names(&f.library), ["Peak time"]);

    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    assert_eq!(crate_names(&f.library), ["Warm-up"]);
    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    assert!(crate_names(&f.library).is_empty());
    assert_eq!(run(&f, "app.undo", json!({}))["error"]["code"], "nothing_to_undo");

    assert_eq!(run(&f, "app.redo", json!({}))["ok"], true);
    assert_eq!(crate_names(&f.library), ["Warm-up"]);
}

#[test]
fn tag_updates_are_restored_by_undo() {
    let f = fixture("control-tags");
    let category = run(&f, "library.tag.category.create", json!({"name": "Mood"}));
    let category = category["result"]["uid"].as_str().unwrap().to_owned();
    let tag = run(&f, "library.tag.create", json!({"category": category, "name": "Dark"}));
    let tag = tag["result"]["uid"].as_str().unwrap().to_owned();
    assert_eq!(run(&f, "library.tag.update", json!({"uid": tag, "name": "Moody"}))["ok"], true);
    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    let names: Vec<String> = f.library.tags_catalog().unwrap().categories.into_iter().flat_map(|c| c.tags).map(|t| t.name).collect();
    assert_eq!(names, ["Dark"]);
}

#[test]
fn a_failing_script_line_rolls_the_whole_script_back() {
    let f = fixture("control-script");
    let script = json!({"requests": [
        {"command": "crate.create", "params": {"name": "Openers", "kind": "crate"}},
        {"command": "crate.rename", "params": {"uid": "01JAAAAAAAAAAAAAAAAAAAAAAA", "name": "Nowhere"}},
    ]});
    let ran = run(&f, "app.script", script);
    assert_eq!(ran["error"]["code"], "script_rolled_back", "{ran}");
    assert_eq!(ran["error"]["line"], 2);
    assert!(crate_names(&f.library).is_empty(), "the first line was rolled back");

    let script = json!({"requests": [
        {"command": "crate.create", "params": {"name": "Openers", "kind": "crate"}},
        {"command": "crate.create", "params": {"name": "Closers", "kind": "crate"}},
    ]});
    let ran = run(&f, "app.script", script);
    assert_eq!(ran["ok"], true, "{ran}");
    assert_eq!(crate_names(&f.library).len(), 2);
    assert_eq!(run(&f, "app.undo", json!({}))["ok"], true);
    assert!(crate_names(&f.library).is_empty(), "one undo entry for the script");
}

#[test]
fn commands_the_ui_owns_are_forwarded_and_answered() {
    let f = fixture("control-forward");
    let answered = std::thread::scope(|scope| {
        let ran = scope.spawn(|| f.control.run_for_ui(Request::new("view.browse.up", json!({}))));
        let forwarded = f.requests.recv_timeout(Duration::from_secs(5)).expect("the request reaches the UI");
        assert_eq!(forwarded["request"]["command"], "view.browse.up");
        let token = forwarded["token"].as_u64().unwrap();
        assert!(f.control.answer(token, json!({"ok": true, "command": "view.browse.up", "result": null})));
        ran.join().unwrap()
    });
    assert_eq!(answered["ok"], true, "{answered}");

    let refused = std::thread::scope(|scope| {
        let ran = scope.spawn(|| f.control.run_for_ui(Request::new("view.browse.up", json!({}))));
        let token = f.requests.recv_timeout(Duration::from_secs(5)).unwrap()["token"].as_u64().unwrap();
        f.control.answer(token, json!({"ok": false, "error": {"code": "failed", "message": "Nothing on screen", "domain": "app", "domain_code": "not_shown"}}));
        ran.join().unwrap()
    });
    assert_eq!(refused["error"]["code"], "failed");
    assert_eq!(refused["error"]["domain_code"], "not_shown");
    assert!(!f.control.answer(999, json!({"ok": true})), "nothing waits for an unknown token");
}

#[test]
fn inspect_answers_the_contract_without_an_engine() {
    let f = fixture("control-inspect");
    let inspected = run(&f, "app.inspect", json!({}));
    assert_eq!(inspected["ok"], true, "{inspected}");
    assert_eq!(inspected["result"]["library"]["tracks"], 0);
    assert_eq!(inspected["result"]["workspace"], "studio");
    f.control.set_workspace(Workspace::Booth);
    assert_eq!(run(&f, "app.inspect", json!({"parts": ["workspace"]}))["result"]["workspace"], "booth");
}

#[test]
fn paths_outside_the_ui_s_choices_are_refused() {
    let f = fixture("control-paths");
    let ran = run(&f, "track.relocate", json!({"uid": "01JAAAAAAAAAAAAAAAAAAAAAAA", "path": "/etc/hostname"}));
    assert_eq!(ran["error"]["code"], "refused_path", "{ran}");
}

/// A one-second stereo tone.
fn tone(path: &Path, hz: f32) {
    let spec = hound::WavSpec { channels: 2, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..44_100 {
        let sample = ((std::f32::consts::TAU * hz * i as f32 / 44_100.0).sin() * 8_000.0) as i16;
        writer.write_sample(sample).unwrap();
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
}

fn eventually(what: &str, done: impl Fn() -> bool) {
    let until = Instant::now() + Duration::from_secs(15);
    while !done() {
        assert!(Instant::now() < until, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn an_attached_cli_finds_and_adds_files_and_is_listed_while_connected() {
    let f = fixture("control-attach");
    assert!(f.control.clients().is_empty(), "no channel, no clients");
    f.control.serve();
    let music = f.root.join("music");
    std::fs::create_dir_all(&music).unwrap();
    let (one, copy) = (music.join("one.wav"), music.join("copy of one.wav"));
    tone(&one, 220.0);
    std::fs::copy(&one, &copy).unwrap();

    let hello = Hello { kind: ClientKind::Cli, name: "mint".into(), allow_write: None, allow_live: false, grants: None };
    let attached = attach(&f.root.join("data"), &hello).expect("the CLI attaches");
    let listed = f.control.clients();
    assert_eq!(listed.len(), 1);
    assert_eq!((listed[0].kind, listed[0].name.as_str(), listed[0].allow_write, listed[0].allow_live), (ClientKind::Cli, "mint", true, false));
    assert_eq!(f.clients.lock().unwrap().last().map(Vec::len), Some(1), "the listener heard the client join");

    let send = |command: &str, path: &Path| attached.request(Request::new(command, json!({"path": path.to_string_lossy()}))).unwrap();
    let unknown = send("track.lookup", &one);
    assert_eq!(unknown.error.and_then(|e| e.domain_code).as_deref(), Some("not_found"));
    let added = send("track.add", &one);
    assert!(added.ok, "{:?}", added.error);
    let track = added.result.unwrap();
    assert_eq!(track["meta"]["title"], "one");
    let uid = track["uid"].clone();
    assert_eq!(send("track.add", &one).result.unwrap()["uid"], uid, "adding a known file answers its track");
    assert_eq!(send("track.lookup", &one).result.unwrap()["uid"], uid, "found by its location");
    assert_eq!(send("track.lookup", &copy).error.and_then(|e| e.domain_code).as_deref(), Some("not_found"), "not hashed yet");
    let hash = mint_studio_stems::audio::decode_track(&one).unwrap().track_hash.clone();
    f.library.tracks_set_content_hash(&mint_studio_library::SetContentHash { uid: uid.as_str().unwrap().to_owned(), content_hash: hash }).unwrap();
    assert_eq!(send("track.lookup", &copy).result.unwrap()["uid"], uid, "found by its content hash once hashed");
    assert_eq!(f.library.tracks_query(&mint_studio_library::Query::new(10)).unwrap().total, 1);

    drop(attached);
    eventually("the client to leave", || f.control.clients().is_empty());
    assert_eq!(f.clients.lock().unwrap().last().map(Vec::len), Some(0), "the listener heard the client leave");
}

#[test]
fn stopping_removes_the_port_file() {
    let f = fixture("control-stop");
    f.control.serve();
    let port = f.root.join("data").join("control").join("port.json");
    assert!(port.is_file(), "serving writes the port file");
    f.control.stop();
    assert!(!port.exists(), "a clean quit removes it");
    assert!(f.control.clients().is_empty());
}

/// An offline engine only advances when it is rendered; this stands in for the audio callback.
struct Render;
impl Pump for Render {
    fn before(&mut self, engine: &mut Engine) {
        let _ = engine.render(256);
    }
}

#[test]
fn undo_puts_a_cue_point_back_while_the_deck_plays() {
    let live = Live::default();
    let f = fixture_with("control-cue-undo", live.clone());
    let cache = f.root.join("engine-cache");
    let hash = "c".repeat(64);
    let stems = cache.join("stems").join(&hash).join("demo");
    std::fs::create_dir_all(&stems).unwrap();
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for (name, hz) in names.iter().zip([220.0, 440.0, 880.0, 1760.0]) {
        tone(&stems.join(name), hz);
    }
    let meta = json!({"schema_version": 1, "track_hash": hash, "model_id": "demo", "layout": "stereo-per-stem", "format": "wav", "files": names, "sample_rate": 44_100, "duration_seconds": 1.0});
    std::fs::write(stems.join("meta.json"), meta.to_string()).unwrap();
    std::fs::write(stems.join("done"), "").unwrap();
    let request = StreamRequest { buffer_frames: 256, sample_rate: 44_100, ..StreamRequest::default() };
    let _host = EngineHost::start(move || Engine::open(EngineConfig { cache, request }, Offline).map_err(|e| e.to_string()), vec![Box::new(Render), live.pump()], Arc::new(|_| {}));

    let beats: Vec<f64> = (0..4).map(|i| f64::from(i) * 0.25).collect();
    let load = json!({"cmd": "deck.load", "deck": 1, "track": {"plugin_id": "p", "track_id": "t"}, "stems": {"track_hash": hash, "model_id": "demo"}, "beat_grid": {"beats": beats, "bpm": 240, "downbeat_index": 0}, "prepare": true});
    eventually("the engine to load the deck", || live.request(load.clone()).is_ok());
    let cue_ms = || live.state().deck(1).cues.and_then(|c| c["cue_point"]["ms"].as_f64());
    eventually("the deck's cues", || cue_ms().is_some());
    let first = cue_ms().unwrap();
    live.request(json!({"cmd": "deck.seek", "deck": 1, "to": {"ms": 500}})).unwrap();
    let set = run(&f, "deck.cue.set", json!({"deck": 1}));
    assert_eq!((set["ok"].clone(), set["undo"].clone()), (json!(true), json!(true)), "{set}");
    eventually("the new cue point", || cue_ms().is_some_and(|ms| (ms - 500.0).abs() < 10.0));

    live.request(json!({"cmd": "deck.play", "deck": 1})).unwrap();
    eventually("the deck to play", || live.state().deck(1).is_playing());
    let undone = run(&f, "app.undo", json!({}));
    assert_eq!(undone["ok"], true, "{undone}");
    eventually("the old cue point", || cue_ms().is_some_and(|ms| (ms - first).abs() < 1.0));
    assert!(live.state().deck(1).is_playing(), "putting the cue point back does not stop the deck");

    let stored = run(&f, "deck.cue.set", json!({"deck": 1, "position": {"ms": 250}}));
    assert_eq!((stored["ok"].clone(), stored["undo"].clone()), (json!(true), json!(true)), "{stored}");
    eventually("the cue point at the given position", || cue_ms().is_some_and(|ms| (ms - 250.0).abs() < 10.0));
    assert!(live.state().deck(1).is_playing(), "storing a cue point elsewhere leaves the deck playing");
}

#[test]
fn a_preview_outside_one_to_sixteen_bars_is_refused() {
    let f = fixture("control-preview-bars");
    let (from, to) = ("01JAAAAAAAAAAAAAAAAAAAAAAA", "01JBBBBBBBBBBBBBBBBBBBBBBB");
    // The registry's params schema holds both to 1..16 bars, so the executor refuses before automix sees the request.
    for (bars, param) in [(json!({"lead_bars": 0}), "/lead_bars"), (json!({"tail_bars": 0}), "/tail_bars")] {
        let mut params = json!({"from": from, "to": to});
        params.as_object_mut().unwrap().extend(bars.as_object().unwrap().clone());
        let refused = run(&f, "set.preview", params);
        assert_eq!((refused["error"]["code"].clone(), refused["error"]["param"].clone()), (json!("invalid_params"), json!(param)), "{refused}");
    }
}

