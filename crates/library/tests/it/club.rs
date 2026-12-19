//! "Export for club": copies, names, cdj-safe checks, rendered edits through a fake host,
//! resumable re-runs that delete nothing, target checks and cancel.

use crate::support::*;
use mint_studio_library::*;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

const RESOLVABLE: &str = "org.example.source.cloud";
const STEMS_HASH: u64 = 1;

/// A 44.1 kHz stereo 16-bit WAV of a generated tone.
fn wav(path: &Path, rate: u32, seconds: f64) {
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..(seconds * rate as f64) as usize {
        let s = ((i as f64 * 440.0 * std::f64::consts::TAU / rate as f64).sin() * 8000.0) as i16;
        w.write_sample(s).unwrap();
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

/// The full mix's sample rate in the fake host's renders without stems.
const MIX_RATE: u32 = 48_000;

/// The app shell stand-in: one resolvable remote source, stems for one hash, renders a tone (at
/// the stems' rate, or [`MIX_RATE`] from the full mix), and optionally cancels the running export
/// from inside the first render.
struct FakeHost {
    remote_file: PathBuf,
    renders: Mutex<Vec<RenderEdit>>,
    cancel: Mutex<Option<(Library, Arc<Mutex<Option<String>>>)>>,
}

impl Host for FakeHost {
    fn locate(&self, _: &str) -> Option<Located> {
        None
    }
    fn analysis_grid(&self, _: &str) -> Option<BeatGrid> {
        None
    }
    fn resolve_file(&self, plugin_id: &str, _: &str) -> std::result::Result<PathBuf, LibraryError> {
        match plugin_id {
            RESOLVABLE => Ok(self.remote_file.clone()),
            _ => Err(LibraryError::new(ErrorCode::NotResolvable, "this source does not resolve files")),
        }
    }
    fn stems(&self, content_hash: &str) -> Option<StemsInfo> {
        (content_hash == hash(STEMS_HASH)).then(|| StemsInfo { model_id: "htdemucs-ft-4s".into(), sample_rate: 44_100 })
    }
    fn render_edit(&self, request: &RenderEdit) -> std::result::Result<(), LibraryError> {
        if let Some((lib, job)) = self.cancel.lock().unwrap().as_ref() {
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
            let id = loop {
                if let Some(id) = job.lock().unwrap().clone() {
                    break id;
                }
                assert!(std::time::Instant::now() < deadline);
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            lib.job_cancel(&JobArg { job: id }).unwrap();
        }
        let beats: u64 = request.edit_list.regions.iter().map(|r| r.beats).sum();
        wav(&request.output, request.stems.as_ref().map_or(MIX_RATE, |s| s.sample_rate), beats as f64 * 0.5);
        self.renders.lock().unwrap().push(request.clone());
        Ok(())
    }
}

fn local(lib: &Library, path: &Path, title: &str, artist: &str) -> Track {
    let size = std::fs::metadata(path).map(|m| m.len()).unwrap_or(1000);
    let file = FileFacts { path: path.to_string_lossy().into_owned(), size_bytes: size };
    let id = path.file_name().unwrap().to_string_lossy().into_owned();
    lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: source(&id, title, artist), file: Some(file) }).unwrap()
}

fn cue(kind: CueKind, index: Option<u8>, ms: f64) -> Cue {
    Cue { uid: format!("01JF8Z3K7Q{:016}", ms as u64 * 10 + index.unwrap_or(0) as u64), kind, index, name: String::new(), colour: None, position_ms: ms, position_beats: None, loop_: None, active_loop: false }
}

struct Setup {
    t: TestLibrary,
    host: Arc<FakeHost>,
    target: PathBuf,
    bad: Track,
    crate_uid: String,
}

/// Tracks of every case: a WAV with cues, grid, stems and an edit; a badly named MP3 without
/// cues; its namesake; FLAC; OGG; a missing file; two remote tracks.
fn setup() -> Setup {
    let t = open();
    let music = t.dir.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let target = t.dir.path().join("USB");
    std::fs::create_dir_all(&target).unwrap();
    let remote_file = music.join("cache-remote.mp3");
    std::fs::write(&remote_file, audio_bytes(9, 3000)).unwrap();
    let host = Arc::new(FakeHost { remote_file, renders: Mutex::new(Vec::new()), cancel: Mutex::new(None) });
    t.lib.set_host(host.clone());
    let lib = &t.lib;

    let glass_path = music.join("glass.wav");
    wav(&glass_path, 44_100, 2.0);
    let glass = local(lib, &glass_path, "Glass Harbour", "Nova Field");
    let glass = Track { uid: lib.tracks_set_content_hash(&SetContentHash { uid: glass.uid.clone(), content_hash: hash(STEMS_HASH) }).unwrap().uid, ..glass };
    lib.tracks_set_stems(&SetStems { content_hash: hash(STEMS_HASH), has_stems: true }).unwrap();
    lib.grid_put(&GridInput { track: glass.uid.clone(), beats_per_bar: 4, markers: Some(vec![GridMarker { position_ms: 120.0, bpm: 120.0, beat_in_bar: 1 }]), locked: false, origin: GridOrigin::User, beats: None, bpm: None, downbeat_index: None }).unwrap();
    lib.cues_put(&Cues { track: glass.uid.clone(), cues: vec![cue(CueKind::Cue, None, 120.0), cue(CueKind::Hot, Some(1), 4120.0), cue(CueKind::Memory, None, 2120.0)] }).unwrap();
    let now = "2026-12-17T10:00:00Z".to_owned();
    lib.edits_put(&EditList { uid: "01JF8Z3K7Q0000000000000401".into(), track: glass.uid.clone(), name: "Extended intro".into(), position: 0, beats_per_bar: 4, regions: vec![Region { source_beat: 8, beats: 8 }, Region { source_beat: 0, beats: 4 }], created_at: now.clone(), updated_at: now.clone() }).unwrap();

    let bad_path = music.join("bad.mp3");
    std::fs::write(&bad_path, audio_bytes(2, 5000)).unwrap();
    let bad = local(lib, &bad_path, "Live?", "AC/DC: Tribute");
    let twin_path = music.join("twin.mp3");
    std::fs::write(&twin_path, audio_bytes(3, 4000)).unwrap();
    local(lib, &twin_path, "live?", "ac/dc: tribute");
    let flac_path = music.join("limited.flac");
    std::fs::write(&flac_path, audio_bytes(4, 2500)).unwrap();
    let flac = local(lib, &flac_path, "Limited", "Example Artist");
    let flac = Track { uid: lib.tracks_set_content_hash(&SetContentHash { uid: flac.uid.clone(), content_hash: hash(2) }).unwrap().uid, ..flac };
    // An edit on a track without stems: rendered from its full mix.
    lib.grid_put(&GridInput { track: flac.uid.clone(), beats_per_bar: 4, markers: Some(vec![GridMarker { position_ms: 0.0, bpm: 128.0, beat_in_bar: 1 }]), locked: false, origin: GridOrigin::User, beats: None, bpm: None, downbeat_index: None }).unwrap();
    lib.edits_put(&EditList { uid: "01JF8Z3K7Q0000000000000402".into(), track: flac.uid.clone(), name: "Short".into(), position: 0, beats_per_bar: 4, regions: vec![Region { source_beat: 0, beats: 4 }], created_at: now.clone(), updated_at: now }).unwrap();
    let ogg_path = music.join("vorbis.ogg");
    std::fs::write(&ogg_path, audio_bytes(5, 1500)).unwrap();
    local(lib, &ogg_path, "Vorbis", "Example Artist");
    local(lib, &music.join("gone.mp3"), "Gone", "Example Artist");
    lib.tracks_ensure(&EnsureTrack { plugin_id: RESOLVABLE.into(), track: source("r-1", "Cloud Song", "Cloud Band"), file: None }).unwrap();
    lib.tracks_ensure(&EnsureTrack { plugin_id: REMOTE.into(), track: source("r-2", "Stream Only", "Cloud Band"), file: None }).unwrap();

    let set = lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Crate, name: "Saturday".into(), position: None, smart: None }).unwrap();
    lib.crates_add(&CratesAdd { crate_: set.uid.clone(), tracks: vec![glass.uid.clone(), bad.uid.clone()], position: None }).unwrap();
    Setup { t, host, target, bad, crate_uid: set.uid }
}

fn run(s: &Setup, input: &ClubExport) -> (LibraryEvent, Option<ExportReport>) {
    let (_sub, events) = record(&s.t.lib);
    let job = s.t.lib.club_export(input).unwrap().job;
    let end = wait_job(&events, &job);
    let report = match &end {
        LibraryEvent::Job { report: Some(r), .. } => {
            let value: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(r).unwrap()).unwrap();
            assert_schema("library-export-report", &value);
            Some(serde_json::from_value(value).unwrap())
        }
        _ => None,
    };
    (end, report)
}

fn all(target: &Path) -> ClubExport {
    ClubExport { target: target.to_string_lossy().into_owned(), scope: ClubScope::All, profile: ClubProfile::CdjSafe, render_edits: true, skip_unsupported: false }
}

fn item<'a>(r: &'a ExportReport, title: &str) -> &'a ExportItem {
    r.items.iter().find(|i| i.title == title).unwrap_or_else(|| panic!("no item {title}"))
}

#[test]
fn exports_copies_renders_and_reports_every_case() {
    let s = setup();
    let keep = s.target.join("MintStudio").join("Music").join("keep.txt");
    std::fs::create_dir_all(keep.parent().unwrap()).unwrap();
    std::fs::write(&keep, b"the DJ's own file").unwrap();
    let (end, report) = run(&s, &all(&s.target));
    done_report(&end);
    let r = report.unwrap();

    let glass = item(&r, "Glass Harbour");
    assert_eq!((glass.action, glass.target_path.as_deref()), (ExportItemAction::Copied, Some("MintStudio/Music/Nova Field/Nova Field - Glass Harbour.wav")));
    assert!(glass.warnings.is_empty(), "{:?}", glass.warnings);
    let copied = std::fs::read(s.target.join(glass.target_path.as_ref().unwrap())).unwrap();
    assert_eq!(copied, std::fs::read(s.t.dir.path().join("music/glass.wav")).unwrap());

    let bad = item(&r, "Live?");
    assert_eq!(bad.target_path.as_deref(), Some("MintStudio/Music/AC_DC_ Tribute/AC_DC_ Tribute - Live_.mp3"));
    assert_eq!(bad.warnings, [ExportWarningCode::NameSanitized, ExportWarningCode::NoCues, ExportWarningCode::NoGrid]);
    assert_eq!(item(&r, "live?").target_path.as_deref(), Some("MintStudio/Music/ac_dc_ tribute/ac_dc_ tribute - live_ (2).mp3"));
    assert!(item(&r, "Limited").warnings.contains(&ExportWarningCode::FormatLimitedCdj));
    let ogg = item(&r, "Vorbis");
    assert_eq!(ogg.action, ExportItemAction::Copied);
    assert!(ogg.warnings.contains(&ExportWarningCode::FormatUnsupportedCdj));
    assert_eq!((item(&r, "Gone").action, item(&r, "Gone").reason), (ExportItemAction::Skipped, Some(SkipReason::SourceMissing)));
    assert_eq!(item(&r, "Cloud Song").action, ExportItemAction::Copied);
    assert_eq!(item(&r, "Stream Only").reason, Some(SkipReason::NotResolvable));

    let edit = item(&r, "Glass Harbour (Extended intro)");
    assert_eq!(edit.action, ExportItemAction::Rendered);
    assert_eq!(edit.target_path.as_deref(), Some("MintStudio/Edits/Nova Field - Glass Harbour (Extended intro).wav"));
    assert_eq!(edit.warnings, [ExportWarningCode::CueDroppedByEdit]);
    assert_eq!(edit.rendered_from, Some(RenderedFrom { model_id: Some("htdemucs-ft-4s".into()), sample_rate: 44_100 }));
    let mix_edit = item(&r, "Limited (Short)");
    assert_eq!((mix_edit.action, mix_edit.target_path.as_deref()), (ExportItemAction::Rendered, Some("MintStudio/Edits/Example Artist - Limited (Short).wav")));
    assert_eq!(mix_edit.rendered_from, Some(RenderedFrom { model_id: None, sample_rate: MIX_RATE }));
    assert!(mix_edit.warnings.is_empty(), "{:?}", mix_edit.warnings);
    let renders = s.host.renders.lock().unwrap();
    assert_eq!(renders.len(), 2);
    assert_eq!(renders[0].beat_grid.beats[..3], [0.12, 0.62, 1.12]);
    assert_eq!(renders[0].stems, Some(StemsInfo { model_id: "htdemucs-ft-4s".into(), sample_rate: 44_100 }));
    assert_eq!(renders[1].stems, None, "a track without stems renders from its full mix");
    assert_eq!(renders[1].source, s.t.dir.path().join("music").join("limited.flac"), "a full-mix render decodes the file the export copies");

    let total_bytes: u64 = ["glass.wav", "bad.mp3", "twin.mp3", "limited.flac", "vorbis.ogg", "cache-remote.mp3"].iter().map(|f| std::fs::metadata(s.t.dir.path().join("music").join(f)).unwrap().len()).sum();
    assert_eq!(r.totals, ExportTotals { tracks: 8, copied: 6, rendered: 2, up_to_date: 0, skipped: 2, bytes_copied: total_bytes, playlists: 1 });
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);

    // The XML points at the copies; importing it elsewhere gives the edit's mapped cues.
    let xml_path = s.target.join("MintStudio/rekordbox.xml");
    let xml = std::fs::read_to_string(&xml_path).unwrap();
    let target_url = s.target.to_string_lossy().replace(' ', "%20");
    assert_eq!(xml.matches(&format!("Location=\"file://localhost{target_url}/MintStudio/")).count(), 8, "{xml}");
    let other = open();
    let (_sub, events) = record(&other.lib);
    let job = other.lib.rekordbox_import(&RekordboxImport { path: xml_path.to_string_lossy().into_owned(), on_conflict: OnConflict::Merge, path_map: None, offset_ms: None, grids: GridsMode::Import, into_folder: None }).unwrap().job;
    done_report(&wait_job(&events, &job));
    let page = other.lib.tracks_query(&query(50)).unwrap();
    let edit_track = page.tracks.iter().find(|t| t.meta.title == "Glass Harbour (Extended intro)").unwrap();
    let cues = other.lib.cues_get(&TrackArg { track: edit_track.uid.clone() }).unwrap().cues;
    let at: Vec<(CueKind, i64)> = cues.iter().map(|c| (c.kind, c.position_ms.round() as i64)).collect();
    assert_eq!(at, [(CueKind::Cue, 4000), (CueKind::Hot, 0)]);
    let grid = other.lib.grid_get(&TrackArg { track: edit_track.uid.clone() }).unwrap().unwrap();
    assert_eq!(grid.markers.unwrap()[0], GridMarker { position_ms: 0.0, bpm: 120.0, beat_in_bar: 1 });
    assert_eq!(std::fs::read(&keep).unwrap(), b"the DJ's own file");
}

#[test]
fn a_second_run_resumes_and_deletes_nothing() {
    let s = setup();
    let (end, _) = run(&s, &ClubExport { render_edits: false, ..all(&s.target) });
    done_report(&end);
    let stray = s.target.join("MintStudio/Music/Nova Field/old mix.mp3");
    std::fs::write(&stray, b"older export").unwrap();
    let (end, report) = run(&s, &ClubExport { render_edits: false, ..all(&s.target) });
    done_report(&end);
    let r = report.unwrap();
    assert_eq!((r.totals.copied, r.totals.up_to_date, r.totals.bytes_copied), (0, 6, 0));
    assert_eq!(r.warnings.iter().map(|w| w.code).collect::<Vec<_>>(), [ExportWarningCode::ExistingXmlReplaced]);
    assert!(stray.exists());
    // A changed source file is copied again.
    std::fs::write(s.t.dir.path().join("music/bad.mp3"), audio_bytes(7, 6000)).unwrap();
    let (_, report) = run(&s, &ClubExport { render_edits: false, ..all(&s.target) });
    let r = report.unwrap();
    assert_eq!((r.totals.copied, r.totals.bytes_copied), (1, 6000));
    assert_eq!(std::fs::read(s.target.join(item(&r, "Live?").target_path.as_ref().unwrap())).unwrap(), audio_bytes(7, 6000));
}

#[test]
fn scopes_profiles_and_skip_unsupported() {
    let s = setup();
    let (_, report) = run(&s, &ClubExport { scope: ClubScope::Nodes(vec![s.crate_uid.clone()]), render_edits: false, ..all(&s.target) });
    let r = report.unwrap();
    assert_eq!(r.items.iter().map(|i| i.title.as_str()).collect::<Vec<_>>(), ["Glass Harbour", "Live?"]);
    let (_, report) = run(&s, &ClubExport { scope: ClubScope::Tracks(vec![s.bad.uid.clone()]), profile: ClubProfile::Any, ..all(&s.target) });
    assert_eq!(report.unwrap().items.len(), 1);
    let ogg = s.t.lib.tracks_query(&Query { text: Some("Vorbis".into()), ..query(5) }).unwrap().tracks.remove(0);
    let (_, report) = run(&s, &ClubExport { scope: ClubScope::Tracks(vec![ogg.uid.clone()]), skip_unsupported: true, ..all(&s.target) });
    let r = report.unwrap();
    assert_eq!((r.items[0].action, r.items[0].reason), (ExportItemAction::Skipped, Some(SkipReason::FormatUnsupportedCdj)));
    let (_, report) = run(&s, &ClubExport { scope: ClubScope::Tracks(vec![ogg.uid]), profile: ClubProfile::Any, skip_unsupported: true, ..all(&s.target) });
    let r = report.unwrap();
    // `any` checks no format: the file is copied, and only the player-analysis warnings remain.
    assert_eq!((r.items[0].action, r.items[0].warnings.clone()), (ExportItemAction::Copied, vec![ExportWarningCode::NoCues, ExportWarningCode::NoGrid]));
}

#[test]
fn bad_targets_are_refused_before_anything_starts() {
    let s = setup();
    let file = s.t.dir.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    for target in [s.t.dir.path().join("missing"), file, PathBuf::from("relative/usb")] {
        let e = s.t.lib.club_export(&all(&target)).unwrap_err();
        assert_eq!(e.code, ErrorCode::TargetInvalid, "{target:?}");
    }
    let e = s.t.lib.club_export(&ClubExport { scope: ClubScope::Tracks(vec![]), ..all(&s.target) }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let bad: serde_json::Result<ClubExport> = serde_json::from_value(serde_json::json!({"target": "/x", "scope": {"crates": []}}));
    assert!(bad.is_err());
}

#[test]
fn cancel_stops_after_the_current_file_and_still_writes_the_xml() {
    let s = setup();
    let slot = Arc::new(Mutex::new(None));
    *s.host.cancel.lock().unwrap() = Some((s.t.lib.clone(), slot.clone()));
    let (_sub, events) = record(&s.t.lib);
    let job = s.t.lib.club_export(&ClubExport { scope: ClubScope::Nodes(vec![s.crate_uid.clone()]), ..all(&s.target) }).unwrap().job;
    *slot.lock().unwrap() = Some(job.clone());
    let end = wait_job(&events, &job);
    let LibraryEvent::Job { state: JobState::Cancelled, report: Some(path), .. } = end else { panic!("{end:?}") };
    let r: ExportReport = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let actions: Vec<(ExportItemAction, Option<SkipReason>)> = r.items.iter().map(|i| (i.action, i.reason)).collect();
    // The render that saw the cancel finishes; the next track is not copied.
    assert_eq!(actions, [(ExportItemAction::Copied, None), (ExportItemAction::Rendered, None), (ExportItemAction::Skipped, Some(SkipReason::Cancelled))]);
    let xml = std::fs::read_to_string(s.target.join("MintStudio/rekordbox.xml")).unwrap();
    assert!(xml.contains("<COLLECTION Entries=\"2\">"));
    assert!(!s.target.join("MintStudio/Music/AC_DC_ Tribute").exists());
}
