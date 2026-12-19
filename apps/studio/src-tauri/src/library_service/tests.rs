//! The library service with a temp library, the fake folder source in `tests/fixtures/fake-source` and generated audio.
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use mint_studio_analysis::ModelSet;
use mint_studio_library::Query;
use mint_studio_plugin_host::keychain::MemoryKeychain;
use serde_json::json;

use super::*;
use crate::picks::Pick;
use crate::plugins::{node_runtime, PluginPaths};

const FAKE: &str = "test.fake-source";

fn sine(path: &Path, seconds: u32) {
    let spec = hound::WavSpec { channels: 2, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..44_100 * seconds {
        let sample = ((std::f32::consts::TAU * 220.0 * i as f32 / 44_100.0).sin() * 8_000.0) as i16;
        writer.write_sample(sample).unwrap();
        writer.write_sample(sample).unwrap();
    }
    writer.finalize().unwrap();
}

fn input<T: serde::de::DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}

struct Fixture {
    root: PathBuf,
    plugins: Arc<PluginService>,
}

impl Fixture {
    /// A plugin service with the fake source installed, `music` granted and the source serving.
    async fn start(name: &str, music: &[&str]) -> Fixture {
        let root = crate::testutil::scratch_dir(name);
        let plugin_dir = root.join("plugins").join("fake-source");
        std::fs::create_dir_all(&plugin_dir).unwrap();
        let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/fake-source");
        for file in ["manifest.json", "plugin.mjs"] {
            std::fs::copy(fixtures.join(file), plugin_dir.join(file)).unwrap();
        }
        let paths = PluginPaths { data_root: root.join("plugin-data"), state_file: root.join("plugins.json"), audio_cache: root.join("audio") };
        let plugins = Arc::new(PluginService::with_keychain(paths, node_runtime(None), Arc::new(MemoryKeychain::default())).unwrap());
        assert!(plugins.load_dirs(&[root.join("plugins")]).await.is_empty());
        for folder in music {
            let dir = root.join(folder);
            std::fs::create_dir_all(&dir).unwrap();
            plugins.grant_folder(FAKE, &dir).await.unwrap();
        }
        plugins.set_enabled(FAKE, true).await.unwrap();
        let until = Instant::now() + Duration::from_secs(20);
        while !plugins.registry().status(FAKE).is_some_and(|s| s.state.is_serving()) {
            assert!(Instant::now() < until, "the fake source never served: {:?}", plugins.registry().status(FAKE));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        Fixture { root, plugins }
    }

    /// A library service over `<root>/<name>` and the events it forwards.
    fn library(&self, name: &str) -> (Arc<LibraryService>, Receiver<LibraryEvent>) {
        let dir = self.root.join(name);
        let opened = open(&dir);
        let analysis = Arc::new(AnalysisService::start(&self.root.join("cache"), ModelSet::none(), 1, opened.as_ref().ok().cloned(), Arc::new(|_| {})));
        let (sender, events) = channel();
        let sender = Mutex::new(sender);
        let deps = Deps { plugins: self.plugins.clone(), analysis, cache_dir: self.root.join("cache"), models_dir: self.root.join("models"), recordings: self.root.join("recordings"), runtime: Handle::current(), live: crate::live::Live::default() };
        let emit: EmitLibrary = Arc::new(move |event| {
            let _ = sender.lock().unwrap().send(event.clone());
        });
        (Arc::new(LibraryService::new(opened, dir, deps, emit)), events)
    }
}

/// The final `library.job` of `job`: its state and report.
fn finished(events: &Receiver<LibraryEvent>, job: &str) -> (JobState, Option<String>, Option<mint_studio_library::JobCounts>) {
    tokio::task::block_in_place(|| loop {
        let event = events.recv_timeout(Duration::from_secs(30)).expect("the job ends");
        if let LibraryEvent::Job { job: id, state, report, counts, error, .. } = event {
            if id == job && state != JobState::Running {
                // No test here expects a failed job: say why it failed (a source call under load, say) rather than a bare state.
                assert!(state != JobState::Failed && error.is_none(), "job {job} ended {state:?}: {error:?}");
                return (state, report, counts);
            }
        }
    })
}

fn titles(service: &LibraryService) -> Vec<String> {
    let mut titles: Vec<String> = service.tracks_query(&Query::new(100)).unwrap().tracks.into_iter().map(|t| t.meta.title).collect();
    titles.sort();
    titles
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_scan_pages_the_source_into_the_library_and_a_rescan_changes_nothing() {
    let fixture = Fixture::start("library-scan", &["music"]).await;
    for name in ["alpha", "bravo", "charlie", "delta", "echo"] {
        sine(&fixture.root.join("music").join(format!("{name}.wav")), 1);
    }
    let (service, events) = fixture.library("library");
    assert!(service.index_sources().contains(&FAKE.to_owned()), "a running source with index is scanned when library.scan names none");

    let job = service.scan_start(FAKE, false).await.unwrap().job;
    let (state, _, counts) = finished(&events, &job);
    assert_eq!(state, JobState::Done);
    assert_eq!(counts.unwrap().added, Some(5), "five tracks over three pages");
    assert_eq!(titles(&service), ["alpha", "bravo", "charlie", "delta", "echo"]);
    let track = service.tracks_query(&Query::new(1)).unwrap().tracks.remove(0);
    assert_eq!(track.locations[0].plugin_id, FAKE);
    let alpha = service.tracks_query(&input(json!({"text": "alpha", "limit": 10}))).unwrap().tracks.remove(0);
    let file = alpha.locations[0].file.clone().expect("a folder source's scanned track keeps its file");
    assert_eq!(Path::new(&file.path).file_name().unwrap(), "alpha.wav");
    assert_eq!(file.size_bytes, std::fs::metadata(fixture.root.join("music/alpha.wav")).unwrap().len());
    let registry = fixture.plugins.registry();
    let ensured = super::folder_track_file(registry, FAKE, &alpha.locations[0].track_id).await.expect("a deck load of a folder source's track carries its file");
    assert_eq!(ensured, file);
    assert!(super::folder_track_file(registry, FILE_PLUGIN, &file.path).await.is_none(), "only folder sources resolve files here");

    let again = service.scan_start(FAKE, false).await.unwrap().job;
    let (state, _, counts) = finished(&events, &again);
    assert_eq!((state, counts.unwrap().unchanged), (JobState::Done, Some(5)));

    std::fs::remove_file(fixture.root.join("music/echo.wav")).unwrap();
    let full = service.scan_start(FAKE, true).await.unwrap().job;
    let (state, _, counts) = finished(&events, &full);
    assert_eq!((state, counts.unwrap().missing), (JobState::Done, Some(1)));
    let echo = service.tracks_query(&input(json!({"text": "echo", "limit": 10}))).unwrap().tracks.remove(0);
    assert!(echo.flags.missing, "a full scan marks what the source no longer lists");

    let cancelled = service.scan_start(FAKE, true).await.unwrap().job;
    service.library().unwrap().job_cancel(&JobArg { job: cancelled.clone() }).unwrap();
    assert_eq!(finished(&events, &cancelled).0, JobState::Cancelled);

    let refused = service.scan_start("no.such.plugin", false).await.unwrap_err();
    assert_eq!(refused.code, ErrorCode::NotFound);
    fixture.plugins.set_enabled(FAKE, false).await.unwrap();
    assert!(!service.index_sources().contains(&FAKE.to_owned()), "a source that is not running is left out");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn rekordbox_exports_and_imports_through_the_service() {
    let fixture = Fixture::start("library-rekordbox", &["music"]).await;
    let music = fixture.root.join("music");
    sine(&music.join("one.wav"), 2);
    sine(&music.join("two.wav"), 2);
    let (first, events) = fixture.library("first");
    first.picks().remember(Pick::Folder, &music).unwrap();
    let mut uids = Vec::new();
    for name in ["one", "two"] {
        let path = music.join(format!("{name}.wav")).to_string_lossy().into_owned();
        let track = first.tracks_ensure(&input(json!({"plugin_id": FILE_PLUGIN, "track": {"id": path, "title": name, "artist": "Fake Artist"}}))).unwrap();
        uids.push(track.uid);
    }
    let cue = json!({"uid": "01HZX3K5Q8W2N6M4R7T9V1B3C5", "kind": "hot", "index": 1, "name": "Drop", "colour": null, "position_ms": 500.0, "position_beats": null, "loop": null, "active_loop": false});
    first.library().unwrap().cues_put(&input(json!({"track": uids[0], "cues": [cue]}))).unwrap();

    let xml = fixture.root.join("exported.xml");
    let unpicked = first.rekordbox_export(&input(json!({"path": xml.to_string_lossy(), "scope": "all"}))).unwrap_err();
    assert_eq!(unpicked.code, ErrorCode::InvalidArgument);
    first.picks().remember(Pick::Save, &xml).unwrap();
    let job = first.rekordbox_export(&input(json!({"path": xml.to_string_lossy(), "scope": "all"}))).unwrap().job;
    let (state, report, _) = finished(&events, &job);
    assert_eq!(state, JobState::Done);
    let report = first.report_read(&report.expect("a report")).unwrap();
    assert_eq!((report["direction"].as_str(), report["counts"]["tracks"].as_u64()), (Some("export"), Some(2)));

    let (second, events) = fixture.library("second");
    let refused = second.rekordbox_import(&input(json!({"path": xml.to_string_lossy()}))).unwrap_err();
    assert_eq!(refused.code, ErrorCode::InvalidArgument, "the second library's user has not chosen the file");
    second.picks().remember(Pick::File, &xml).unwrap();
    let job = second.rekordbox_import(&input(json!({"path": xml.to_string_lossy()}))).unwrap().job;
    let (state, report, _) = finished(&events, &job);
    assert_eq!(state, JobState::Done);
    assert_eq!(second.report_read(&report.unwrap()).unwrap()["counts"]["tracks_created"].as_u64(), Some(2));
    assert_eq!(titles(&second), ["one", "two"]);
    let one = second.tracks_query(&input(json!({"text": "one", "limit": 1}))).unwrap().tracks.remove(0);
    assert_eq!(one.locations[0].plugin_id, FAKE, "a file the source lists joins it through track.locate");
    let cues = second.library().unwrap().cues_get(&TrackArg { track: one.uid }).unwrap().cues;
    assert!(cues.iter().any(|c| c.name == "Drop" && (c.position_ms - 500.0).abs() < 1.0), "{cues:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn paths_from_the_webview_stay_where_the_user_and_the_library_put_them() {
    let fixture = Fixture::start("library-paths", &["music"]).await;
    let (service, _events) = fixture.library("library");
    let outside = fixture.root.join("elsewhere");
    std::fs::create_dir_all(&outside).unwrap();
    let secret = outside.join("notes.json");
    std::fs::write(&secret, "{}").unwrap();
    let wav = outside.join("loose.wav");
    sine(&wav, 1);
    let text = |p: &Path| p.to_string_lossy().into_owned();
    let code = |e: LibraryError| e.code;

    let ensure = json!({"plugin_id": FILE_PLUGIN, "track": {"id": text(&wav), "title": "Loose", "artist": "Nobody"}});
    assert_eq!(service.tracks_ensure(&input(ensure.clone())).map_err(code).unwrap_err(), ErrorCode::InvalidArgument);
    let with_file = json!({"plugin_id": FAKE, "track": {"id": "x", "title": "X", "artist": "Y"}, "file": {"path": text(&wav), "size_bytes": 1}});
    assert_eq!(service.tracks_ensure(&input(with_file)).map_err(code).unwrap_err(), ErrorCode::InvalidArgument, "file facts must be in the source's folders");
    assert_eq!(service.clips_import(&input(json!({"path": text(&wav), "bpm": 120, "beats": 4}))).map_err(code).unwrap_err(), ErrorCode::InvalidArgument);
    assert_eq!(service.club_export(&input(json!({"target": text(&outside), "scope": "all"}))).map_err(code).unwrap_err(), ErrorCode::TargetInvalid);
    assert_eq!(service.report_read(&text(&secret)).map_err(code).unwrap_err(), ErrorCode::InvalidArgument);
    let climbing = fixture.root.join("library/reports/../../elsewhere/notes.json");
    std::fs::create_dir_all(fixture.root.join("library/reports")).unwrap();
    assert_eq!(service.report_read(&text(&climbing)).map_err(code).unwrap_err(), ErrorCode::InvalidArgument);
    assert!(service.check_reveal(&text(&secret)).is_err());
    assert!(service.check_reveal(&text(&fixture.root.join("library"))).is_ok());
    assert!(service.check_reveal(&text(&fixture.root.join("music"))).is_ok(), "a granted folder may be shown");
    let recordings = fixture.root.join("recordings");
    std::fs::create_dir_all(&recordings).unwrap();
    std::fs::write(recordings.join("mint-studio-1.wav"), b"RIFF").unwrap();
    assert!(service.check_reveal(&text(&recordings.join("mint-studio-1.wav"))).is_ok(), "a recording in the default folder may be shown");
    assert!(service.check_engine_command(&json!({"cmd": "record.configure", "directory": text(&recordings)})).is_ok(), "the default recordings folder may be configured back");

    service.picks().remember(Pick::File, &wav).unwrap();
    assert_eq!(service.tracks_ensure(&input(ensure)).unwrap().meta.title, "Loose");
    assert!(service.check_reveal(&text(&wav)).is_ok());

    let captured = |path: &str| json!({"clip_captured": {"event": "clip.captured", "seq": 1, "client": null, "deck": 1, "row": 0, "column": 0,
        "clip": {"path": path, "bpm": 120, "beats": 4}, "stems": ["drums"], "source_regions": [{"source_beat": 0, "beats": 4}], "frames": 88200}, "track": "01HZX3K5Q8W2N6M4R7T9V1B3C5"});
    let forged = text(&service.library().unwrap().clip_store().join(".incoming/01HZX3K5Q8W2N6M4R7T9V1B3C6.wav"));
    assert_eq!(service.clips_add_captured(&input(captured(&forged))).map_err(code).unwrap_err(), ErrorCode::InvalidArgument);
    let issued = service.incoming_path().unwrap();
    assert!(Path::new(&issued).starts_with(service.library().unwrap().clip_store()));

    let capture = |path: &str| json!({"cmd": "clip.capture", "deck": 1, "bars": 1, "row": 0, "column": 0, "path": path});
    assert!(service.check_engine_command(&capture(&issued)).is_ok());
    assert!(service.check_engine_command(&capture(&forged)).is_err());
    let clip_load = |path: &str| json!({"cmd": "clip.load", "row": 0, "column": 0, "clip": {"path": path, "bpm": 120, "beats": 4}});
    assert!(service.check_engine_command(&clip_load(&text(&wav))).is_err());
    let stored = text(&service.library().unwrap().clip_store().join("01HZX3K5Q8W2N6M4R7T9V1B3C5.wav"));
    assert!(service.check_engine_command(&clip_load(&stored)).is_ok());
    assert!(service.check_engine_command(&json!({"cmd": "record.configure", "directory": text(&outside)})).is_err());
    let export = json!({"cmd": "export.start", "export_id": "e", "path": text(&outside.join("mix.wav")), "script": [{"cmd": "deck.play", "deck": 1}]});
    assert!(service.check_engine_command(&export).is_err());
    let scripted = json!({"cmd": "export.start", "export_id": "e", "path": text(&outside.join("mix.wav")), "script": [clip_load(&text(&wav))]});
    service.picks().remember(Pick::Folder, &outside).unwrap();
    assert!(service.check_engine_command(&export).is_ok(), "a new file in a chosen folder may be written");
    assert!(service.check_engine_command(&scripted).is_err(), "script lines are checked too");
    assert!(service.check_engine_command(&json!({"cmd": "record.configure", "directory": text(&outside)})).is_ok());
    assert!(service.club_export(&input(json!({"target": text(&outside), "scope": "all"}))).is_ok(), "a chosen folder is an export target");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_library_that_cannot_open_answers_not_open_naming_why() {
    let root = crate::testutil::scratch_dir("library-unopened");
    std::fs::write(root.join("library"), b"a file where the folder should be").unwrap();
    let opened = open(&root.join("library"));
    assert_eq!(opened.as_ref().err().map(|e| e.code), Some(ErrorCode::IoFailed));
    let paths = PluginPaths { data_root: root.join("plugin-data"), state_file: root.join("plugins.json"), audio_cache: root.join("audio") };
    let plugins = Arc::new(PluginService::with_keychain(paths, node_runtime(None), Arc::new(MemoryKeychain::default())).unwrap());
    let analysis = Arc::new(AnalysisService::start(&root.join("cache"), ModelSet::none(), 1, None, Arc::new(|_| {})));
    let deps = Deps { plugins, analysis, cache_dir: root.join("cache"), models_dir: root.join("models"), recordings: root.join("recordings"), runtime: Handle::current(), live: crate::live::Live::default() };
    let service = LibraryService::new(opened, root.join("library"), deps, Arc::new(|_| {}));
    let refused = service.library().err().expect("no library is open");
    assert_eq!(refused.code, ErrorCode::NotOpen);
    assert!(refused.message.contains("io_failed"), "the open's own error is named: {}", refused.message);
    assert_eq!(service.tracks_query(&Query::new(1)).unwrap_err().code, ErrorCode::NotOpen);
    assert!(artwork_url("01HZX3K5Q8W2N6M4R7T9V1B3C5").ends_with("/01HZX3K5Q8W2N6M4R7T9V1B3C5"));
}
