//! rekordbox XML import and export against the contract fixture, round trips and hostile input.

use crate::support::*;
use mint_studio_library::*;
use serde_json::Value;
use std::path::{Path, PathBuf};

const FIXTURE: &str = "schemas/fixtures/rekordbox-xml/collection.xml";

fn import(t: &TestLibrary, input: RekordboxImport) -> (RekordboxReport, Value) {
    let (_sub, events) = record(&t.lib);
    let job = t.lib.rekordbox_import(&input).unwrap().job;
    let path = done_report(&wait_job(&events, &job));
    let json: Value = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    assert_schema("rekordbox-report", &json);
    (serde_json::from_value(json.clone()).unwrap(), json)
}

fn import_input(path: &Path) -> RekordboxImport {
    RekordboxImport { path: path.to_string_lossy().into_owned(), on_conflict: OnConflict::Merge, path_map: None, offset_ms: None, grids: GridsMode::Import, into_folder: None }
}

/// The fixture with only track 1's file present (mapped from /home/dj/Music to a temporary folder).
fn import_fixture(t: &TestLibrary) -> (RekordboxReport, Value, PathBuf) {
    let music = t.dir.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let file = music.join("Nova Field - Glass Harbour.flac");
    std::fs::write(&file, audio_bytes(1, 4096)).unwrap();
    let input = RekordboxImport {
        path_map: Some(vec![PathMap { from: "/home/dj/Music".into(), to: music.to_string_lossy().into_owned() }]),
        ..import_input(&root().join(FIXTURE))
    };
    let (report, json) = import(t, input);
    (report, json, file)
}

fn by_title(lib: &Library, title: &str) -> Track {
    let page = lib.tracks_query(&Query { text: Some(format!("\"{title}\"")), ..query(10) }).unwrap();
    page.tracks.into_iter().find(|t| t.meta.title == title).unwrap_or_else(|| panic!("no track {title}"))
}

#[test]
fn the_fixture_imports_to_the_expected_report() {
    let t = open();
    let (report, mut json, file) = import_fixture(&t);
    let mut expected = read("schemas/fixtures/rekordbox-report/valid/import-from-file.json");
    // Fields that depend on the run: where, when and the uids given.
    for v in [&mut json, &mut expected] {
        v["file"] = Value::Null;
        v["started_at"] = Value::Null;
        v["finished_at"] = Value::Null;
        v["into_folder"] = Value::Null;
        for w in v["warnings"].as_array_mut().unwrap() {
            w["track"] = Value::Null;
        }
    }
    assert_eq!(json, expected);
    assert_eq!(report.file, root().join(FIXTURE).to_string_lossy());

    let glass = by_title(&t.lib, "Glass Harbour");
    assert_eq!(glass.meta.artist, "Nova Field");
    assert_eq!(glass.meta.album.as_deref(), Some("Tidal Lines"));
    assert_eq!(glass.meta.genre.as_deref(), Some("Deep House"));
    assert_eq!(glass.meta.year, Some(2024));
    assert_eq!(glass.meta.label.as_deref(), Some("Fictional Records"));
    assert_eq!(glass.meta.key, Some(key(9, true)));
    assert_eq!(glass.meta.bpm, Some(122.0));
    assert_eq!(glass.meta.bpm_hint, Some(122.0));
    let extra = glass.meta.extra.clone().unwrap();
    assert_eq!(extra.remixer.as_deref(), Some("Example Remixer"));
    assert_eq!(extra.track_number, Some(3));
    assert_eq!(extra.composer, None);
    assert_eq!(glass.user.rating, 4);
    assert_eq!(glass.user.colour, Some(Colour::Aqua));
    assert_eq!(glass.user.comment, "Warm-up opener");
    assert_eq!(glass.stats.play_count, 7);
    assert!(glass.added_at.starts_with("2026-1"), "{}", glass.added_at);
    let loc = &glass.locations[0];
    assert_eq!(loc.plugin_id, "app.mint.studio.file");
    assert_eq!(loc.track_id, file.to_string_lossy());
    assert_eq!(loc.status, LocationStatus::Ok);
    assert_eq!(loc.file.as_ref().unwrap().size_bytes, 4096);
    assert!(!glass.flags.missing);
    assert_schema("library-track", &glass);

    let grid = t.lib.grid_get(&TrackArg { track: glass.uid.clone() }).unwrap().unwrap();
    assert_eq!(grid.origin, GridOrigin::Rekordbox);
    assert_eq!(grid.beats_per_bar, 4);
    let markers = grid.markers.unwrap();
    assert_eq!(markers.len(), 2);
    assert!((markers[0].position_ms - 513.0).abs() < 1e-6 && markers[0].bpm == 122.0);
    assert!((markers[1].position_ms - 189_209.0).abs() < 1e-6 && markers[1].bpm == 124.0);

    let cues = t.lib.cues_get(&TrackArg { track: glass.uid.clone() }).unwrap();
    assert_schema("library-cues", &cues);
    let kinds: Vec<(CueKind, Option<u8>, i64)> = cues.cues.iter().map(|c| (c.kind, c.index, c.position_ms.round() as i64)).collect();
    assert_eq!(kinds, [(CueKind::Cue, None, 513), (CueKind::Hot, Some(1), 513), (CueKind::Loop, Some(2), 94_898), (CueKind::Memory, None, 63_426)]);
    let hot = &cues.cues[1];
    assert_eq!((hot.name.as_str(), hot.colour.as_deref()), ("Intro", Some("#28e214")));
    assert_eq!(hot.position_beats, Some(0.0));
    let lp = cues.cues[2].loop_.unwrap();
    assert!((lp.length_ms - 7869.0).abs() < 1e-6);
    assert!((lp.length_beats.unwrap() - 16.0).abs() < 0.01, "{lp:?}");
    assert_eq!(cues.cues[2].colour.as_deref(), Some("#ff8c00"));

    let cafe = by_title(&t.lib, "Café Lumière");
    assert_eq!(cafe.locations[0].status, LocationStatus::Missing);
    assert!(cafe.flags.missing);
    assert_eq!(cafe.meta.key, Some(key(1, false)));
    assert_eq!(cafe.user.colour, Some(Colour::Pink));
    assert_eq!(cafe.user.rating, 0);
    let night = by_title(&t.lib, "Night Signal");
    assert_eq!(night.locations[0].track_id, "C:/Music/Example Artist - Night Signal.mp3");
    assert_eq!(night.meta.key, None);
    assert_eq!(night.meta.bpm_hint, None);
    assert_eq!(night.user.rating, 2);
    assert_eq!(night.user.colour, None);

    // PLAYLISTS under a new top-level folder.
    let tree = t.lib.crates_tree().unwrap();
    let names: Vec<(&str, NodeKind, u64)> = tree.nodes.iter().map(|n| (n.name.as_str(), n.kind, n.count)).collect();
    assert_eq!(names.len(), 4);
    assert!(names[0].0.starts_with("rekordbox 20"), "{names:?}");
    assert_eq!(&names[1..], [("Gigs", NodeKind::Folder, 3), ("Harbour Club", NodeKind::Crate, 3), ("Openers", NodeKind::Crate, 1)]);
    assert_eq!(report.into_folder.as_deref(), Some(tree.nodes[0].uid.as_str()));
    let club = &tree.nodes[2];
    let page = t.lib.tracks_query(&Query { scope: Some(Scope::Crate { crate_: club.uid.clone() }), ..query(10) }).unwrap();
    let order: Vec<&str> = page.tracks.iter().map(|t| t.meta.title.as_str()).collect();
    assert_eq!(order, ["Glass Harbour", "Café Lumière", "Night Signal"]);
}

#[test]
fn reimporting_matches_every_track_and_changes_nothing() {
    let t = open();
    import_fixture(&t);
    let before: Vec<Cues> = t.lib.tracks_query(&query(10)).unwrap().tracks.iter().map(|tr| t.lib.cues_get(&TrackArg { track: tr.uid.clone() }).unwrap()).collect();
    let (report, _, _) = import_fixture(&t);
    assert_eq!(report.counts.tracks_created, 0);
    assert_eq!(report.counts.tracks_matched, 3);
    // Every memory mark now repeats a library cue.
    assert_eq!(report.counts.memory_cues, 0);
    assert_eq!(report.counts.memory_cues_deduplicated, 2);
    // The second top-level folder may land in the same minute as the first.
    assert!(report.warnings.iter().all(|w| matches!(w.code, WarningCode::FileMissing | WarningCode::DuplicateNameRenamed)), "{:?}", report.warnings);
    let after: Vec<Cues> = t.lib.tracks_query(&query(10)).unwrap().tracks.iter().map(|tr| t.lib.cues_get(&TrackArg { track: tr.uid.clone() }).unwrap()).collect();
    assert_eq!(before, after);
    assert_eq!(t.lib.tracks_query(&query(10)).unwrap().total, 3);
}

fn export(t: &TestLibrary, path: &Path, scope: ExportScope) -> RekordboxReport {
    let (_sub, events) = record(&t.lib);
    let job = t.lib.rekordbox_export(&RekordboxExport { path: path.to_string_lossy().into_owned(), scope, tags_to_comment: None }).unwrap().job;
    let report = done_report(&wait_job(&events, &job));
    let json: Value = serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_schema("rekordbox-report", &json);
    serde_json::from_value(json).unwrap()
}

/// A local-files track whose generated file exists in `dir`.
fn local_track(lib: &Library, dir: &Path, name: &str, title: &str, artist: &str) -> Track {
    let path = dir.join(name);
    std::fs::write(&path, audio_bytes(name.len() as u8, 2048)).unwrap();
    let file = FileFacts { path: path.to_string_lossy().into_owned(), size_bytes: 2048 };
    let mut source = source(name, title, artist);
    source.comment = Some(format!("{title} from the source"));
    lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: source, file: Some(file) }).unwrap()
}

fn cue(kind: CueKind, index: Option<u8>, ms: f64, name: &str, colour: Option<&str>, loop_ms: Option<f64>) -> Cue {
    Cue {
        uid: ulid_like(ms as u64 * 100 + index.unwrap_or(0) as u64 + kind as u64),
        kind,
        index,
        name: name.into(),
        colour: colour.map(str::to_owned),
        position_ms: ms,
        position_beats: None,
        loop_: loop_ms.map(|l| CueLoop { length_ms: l, length_beats: Some(1.0) }),
        active_loop: false,
    }
}

fn ulid_like(n: u64) -> String {
    format!("01JF8Z3K7Q{:016}", n % 10_000_000_000_000_000)
}

/// A library with grids in both forms, every cue kind, tags, crates and a smart crate.
fn prepared_library(t: &TestLibrary) -> Vec<Track> {
    let music = t.dir.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let lib = &t.lib;
    let a = local_track(lib, &music, "Glass Harbour.flac", "Glass Harbour", "Nova Field");
    let b = local_track(lib, &music, "Café Lumière & Co.mp3", "Café Lumière", "Example Artist");
    let c = local_track(lib, &music, "Night Signal.wav", "Night Signal", "Example Artist");
    let d = local_track(lib, &music, "Waltz.aiff", "Waltz", "Three Steps");
    // A remote track cannot be exported.
    lib.tracks_ensure(&EnsureTrack { plugin_id: REMOTE.into(), track: source("remote-1", "Far Away", "Cloud Band"), file: None }).unwrap();

    lib.tracks_update(&TrackUpdate {
        uid: a.uid.clone(),
        rating: Some(4),
        colour: Some(Some(Colour::Aqua)),
        comment: Some("Warm-up opener".into()),
        overrides: Some(OverridesUpdate { key: Some(Some(key(9, true))), year: Some(Some(2024)), ..OverridesUpdate::default() }),
    })
    .unwrap();
    lib.tracks_update(&TrackUpdate { uid: b.uid.clone(), rating: Some(1), colour: Some(Some(Colour::Pink)), overrides: Some(OverridesUpdate { key: Some(Some(key(1, false))), ..OverridesUpdate::default() }), ..TrackUpdate::default() }).unwrap();
    let marker = |position_ms: f64, bpm: f64, beat_in_bar: u8| GridMarker { position_ms, bpm, beat_in_bar };
    let markers = |track: &str, bpb: u8, m: Vec<GridMarker>| GridInput { track: track.into(), beats_per_bar: bpb, markers: Some(m), locked: false, origin: GridOrigin::User, beats: None, bpm: None, downbeat_index: None };
    lib.grid_put(&markers(&a.uid, 4, vec![marker(120.0, 124.0, 1), marker(60_120.0, 126.0, 1)])).unwrap();
    let beats: Vec<f64> = (0..400).map(|i| 0.25 + i as f64 * 0.46875).collect();
    lib.grid_save_deck(&GridSaveDeck { track: b.uid.clone(), beat_grid: Some(BeatGrid { beats, bpm: 128.0, downbeat_index: 0, beats_per_bar: None }) }).unwrap();
    lib.grid_put(&markers(&d.uid, 3, vec![marker(400.0, 90.0, 2)])).unwrap();
    lib.cues_put(&Cues {
        track: a.uid.clone(),
        cues: vec![
            cue(CueKind::Cue, None, 120.0, "", None, None),
            cue(CueKind::Hot, Some(1), 120.0, "Intro", Some("#28e214"), None),
            cue(CueKind::Hot, Some(2), 30_120.0, "", None, None),
            cue(CueKind::Hot, Some(10), 45_120.0, "Deep", Some("#0000ff"), None),
            cue(CueKind::Loop, Some(3), 60_120.0, "Break loop", Some("#ff8c00"), Some(8.0 * 60_000.0 / 126.0)),
            cue(CueKind::Memory, None, 90_000.0, "Breakdown", None, None),
            cue(CueKind::Memory, None, 100_000.0, "", None, Some(2000.0)),
        ],
    })
    .unwrap();
    lib.cues_put(&Cues { track: b.uid.clone(), cues: vec![cue(CueKind::Hot, Some(1), 250.0, "Drop", Some("#e62828"), None), cue(CueKind::Memory, None, 10_000.0, "", None, None)] }).unwrap();
    let category = lib.tags_catalog().unwrap().categories[0].uid.clone();
    let tag = lib.tags_create(&TagCreate { category, name: "Peak".into(), position: None }).unwrap();
    lib.tracks_tag(&TagTracks { uids: vec![a.uid.clone(), c.uid.clone()], add: vec![tag.uid], remove: vec![] }).unwrap();

    let folder = lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Folder, name: "Gigs".into(), position: None, smart: None }).unwrap();
    let opening = lib.crates_create(&CrateCreate { parent: Some(folder.uid.clone()), kind: NodeKind::Crate, name: "Opening".into(), position: None, smart: None }).unwrap();
    lib.crates_add(&CratesAdd { crate_: opening.uid.clone(), tracks: vec![a.uid.clone(), b.uid.clone()], position: None }).unwrap();
    let later = lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Crate, name: "Later & Louder".into(), position: None, smart: None }).unwrap();
    lib.crates_add(&CratesAdd { crate_: later.uid.clone(), tracks: vec![c.uid.clone(), a.uid.clone()], position: None }).unwrap();
    let rules: RuleGroup = serde_json::from_value(serde_json::json!({"match": "all", "rules": [{"field": "bpm", "op": "gte", "value": 125}]})).unwrap();
    lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Smart, name: "Fast".into(), position: None, smart: Some(Smart { rules, limit: None }) }).unwrap();
    lib.tracks_get(&Uids { uids: vec![a.uid, b.uid, c.uid, d.uid] }).unwrap().tracks
}

fn section<'a>(xml: &'a str, from: &str, to: &str) -> &'a str {
    let start = xml.find(from).unwrap_or_else(|| panic!("no {from}"));
    let end = xml.find(to).unwrap_or_else(|| panic!("no {to}"));
    &xml[start..end]
}

#[test]
fn export_then_import_then_export_gives_the_same_xml() {
    let a = open();
    let tracks = prepared_library(&a);
    let out = a.dir.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let first = out.join("first.xml");
    let report = export(&a, &first, ExportScope::All);
    assert_eq!(report.direction, ReportDirection::Export);
    let c = &report.counts;
    assert_eq!((c.tracks, c.tracks_created, c.tracks_matched, c.tracks_file_missing), (4, 0, 0, 0));
    assert_eq!((c.folders, c.playlists, c.playlist_entries), (1, 3, 5));
    // Hot cues 1, 2 and the other track's 1; memory: hot cue 10, two memory cues and the load
    // mark's companion; loops: the saved loop and the memory loop.
    assert_eq!((c.hot_cues, c.memory_cues, c.loops, c.grids), (3, 4, 2, 3));
    let lost: Vec<(LostWhat, u64)> = report.lost.iter().map(|l| (l.what, l.count)).collect();
    for want in [(LostWhat::Tags, 2), (LostWhat::SmartCrateRules, 1), (LostWhat::HotCuesOver8, 1), (LostWhat::RemoteTracks, 1)] {
        assert!(lost.contains(&want), "{want:?} not in {lost:?}");
    }
    assert!(report.warnings.iter().any(|w| w.code == WarningCode::HotCueDemoted && w.track.as_deref() == Some(tracks[0].uid.as_str())));
    let xml1 = std::fs::read_to_string(&first).unwrap();
    assert!(xml1.contains("Location=\"file://localhost/"), "{xml1}");
    assert!(xml1.contains("Caf%C3%A9%20Lumi%C3%A8re%20%26%20Co.mp3"));
    assert!(xml1.contains("Name=\"Later &amp; Louder\""));
    assert!(xml1.contains("<TEMPO Inizio=\"0.120\" Bpm=\"124.00\" Metro=\"4/4\" Battito=\"1\"/>"), "{xml1}");
    assert!(xml1.contains("<TEMPO Inizio=\"0.250\" Bpm=\"128.00\" Metro=\"4/4\" Battito=\"1\"/>"));
    assert!(xml1.contains("<TEMPO Inizio=\"0.400\" Bpm=\"90.00\" Metro=\"3/4\" Battito=\"2\"/>"));
    assert!(xml1.contains("<POSITION_MARK Name=\"Break loop\" Type=\"4\" Start=\"60.120\" End=\"63.930\" Num=\"2\" Red=\"255\" Green=\"140\" Blue=\"0\"/>"), "{xml1}");
    assert!(xml1.contains("<POSITION_MARK Name=\"\" Type=\"3\" Start=\"0.120\" Num=\"-1\"/>"));
    assert!(xml1.contains("<POSITION_MARK Name=\"Deep\" Type=\"0\" Start=\"45.120\" Num=\"-1\" Red=\"0\" Green=\"0\" Blue=\"255\"/>"));
    assert!(xml1.contains("Tonality=\"Am\""));
    assert!(xml1.contains("Colour=\"0x25FDE9\""));
    assert!(xml1.contains("Rating=\"204\""));
    assert!(!xml1.contains("Far Away"));

    // A second library reads it back and writes the same thing.
    let b = open();
    let (imported, _) = import(&b, import_input(&first));
    assert_eq!((imported.counts.tracks, imported.counts.tracks_created, imported.counts.tracks_file_missing), (4, 4, 0));
    assert_eq!(imported.counts.memory_cues_deduplicated, 1, "the load mark's companion");
    assert!(imported.warnings.is_empty(), "{:?}", imported.warnings);
    let second = out.join("second.xml");
    export(&b, &second, ExportScope::All);
    let xml2 = std::fs::read_to_string(&second).unwrap();
    assert_eq!(section(&xml1, "<COLLECTION", "</COLLECTION>"), section(&xml2, "<COLLECTION", "</COLLECTION>"));
    // The second library holds the tree under its import folder: one level deeper.
    let tree1: Vec<&str> = section(&xml1, "<PLAYLISTS>", "</PLAYLISTS>").lines().collect();
    let tree2: Vec<String> = section(&xml2, "<PLAYLISTS>", "</PLAYLISTS>").lines().map(|l| l.strip_prefix("  ").unwrap_or(l).to_owned()).collect();
    assert_eq!(tree1[2..tree1.len() - 1], tree2[3..tree2.len() - 2]);

    // The cue lists agree position for position.
    for original in &tracks {
        let copy = b.lib.tracks_lookup(&LookupTrack::Location { plugin_id: "app.mint.studio.file".into(), track_id: original.locations[0].file.as_ref().unwrap().path.clone() }).unwrap();
        assert_eq!(copy.meta.title, original.meta.title);
        let x = a.lib.cues_get(&TrackArg { track: original.uid.clone() }).unwrap().cues;
        let y = b.lib.cues_get(&TrackArg { track: copy.uid.clone() }).unwrap().cues;
        let shape = |c: &Cue| (c.kind, c.index, (c.position_ms).round() as i64, c.name.clone(), c.colour.clone(), c.loop_.map(|l| l.length_ms.round() as i64));
        let mut xs: Vec<_> = x.iter().map(shape).collect();
        let mut ys: Vec<_> = y.iter().map(shape).collect();
        // Hot cues past 8 come back as memory cues.
        for s in xs.iter_mut().filter(|s| s.0 == CueKind::Hot && s.1 > Some(8)) {
            s.0 = CueKind::Memory;
            s.1 = None;
        }
        xs.sort_by_key(|s| (s.0, s.2));
        ys.sort_by_key(|s| (s.0, s.2));
        assert_eq!(xs, ys, "{}", original.meta.title);
    }
}

/// Starts an import that must fail `xml_invalid` and leave the library untouched.
fn refused(xml: &str) {
    let t = open();
    let path = t.dir.path().join("hostile.xml");
    std::fs::write(&path, xml).unwrap();
    let (_sub, events) = record(&t.lib);
    let started = std::time::Instant::now();
    let job = t.lib.rekordbox_import(&import_input(&path)).unwrap().job;
    match wait_job(&events, &job) {
        LibraryEvent::Job { state: JobState::Failed, error: Some(e), .. } => assert_eq!(e.code, ErrorCode::XmlInvalid, "{}", e.message),
        other => panic!("not refused: {other:?}"),
    }
    assert!(started.elapsed() < std::time::Duration::from_secs(5));
    assert_eq!(t.lib.tracks_query(&query(10)).unwrap().total, 0);
    assert!(t.lib.crates_tree().unwrap().nodes.is_empty());
}

#[test]
fn hostile_or_broken_files_import_nothing() {
    let fixture = std::fs::read_to_string(root().join(FIXTURE)).unwrap();
    // Truncated after the collection: the tracks before the break are not imported either.
    refused(&fixture[..fixture.find("<PLAYLISTS>").unwrap() + 40]);
    // Mismatched end tag.
    refused(&fixture.replace("</COLLECTION>", "</COLLECTIONS>"));
    // Billion laughs: the DTD is refused before any entity could be expanded.
    let mut laughs = String::from("<?xml version=\"1.0\"?>\n<!DOCTYPE DJ_PLAYLISTS [\n <!ENTITY lol \"lol\">\n");
    for i in 1..10 {
        let prev = if i == 1 { "lol".to_owned() } else { format!("lol{}", i - 1) };
        laughs.push_str(&format!(" <!ENTITY lol{i} \"{}\">\n", format!("&{prev};").repeat(10)));
    }
    laughs.push_str("]>\n<DJ_PLAYLISTS Version=\"1.0.0\"><COLLECTION Entries=\"1\"><TRACK TrackID=\"1\" Name=\"&lol9;\" Location=\"file://localhost/a.mp3\"/></COLLECTION></DJ_PLAYLISTS>\n");
    refused(&laughs);
    // An entity nobody declared.
    refused("<DJ_PLAYLISTS Version=\"1.0.0\"><COLLECTION><TRACK TrackID=\"1\" Name=\"&lol;\" Location=\"file://localhost/a.mp3\"/></COLLECTION></DJ_PLAYLISTS>");
    // An external entity reference through a DTD.
    refused("<!DOCTYPE x [<!ENTITY e SYSTEM \"file:///etc/passwd\">]><DJ_PLAYLISTS><COLLECTION><TRACK Name=\"&e;\"/></COLLECTION></DJ_PLAYLISTS>");
    // Not a DJ_PLAYLISTS document, two roots, text outside the root, other encodings, binary.
    refused("<playlist><track/></playlist>");
    refused("<DJ_PLAYLISTS/><DJ_PLAYLISTS/>");
    refused("<DJ_PLAYLISTS/>trailing");
    refused("<?xml version=\"1.0\" encoding=\"UTF-16\"?><DJ_PLAYLISTS/>");
    refused("\u{1}\u{2}binary");
    refused("");
    // Deep nesting.
    refused(&format!("<DJ_PLAYLISTS>{}{}</DJ_PLAYLISTS>", "<NODE>".repeat(200), "</NODE>".repeat(200)));
}

#[test]
fn a_bom_and_odd_values_are_read_with_warnings() {
    let t = open();
    let music = t.dir.path().join("m");
    std::fs::create_dir_all(&music).unwrap();
    let m = music.to_string_lossy();
    let xml = format!(
        "\u{feff}<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<DJ_PLAYLISTS Version=\"1.0.0\"><COLLECTION Entries=\"4\">\
         <TRACK TrackID=\"7\" Name=\"Odd\" Artist=\"A\" Location=\"file://localhost{m}/odd.mp3\" Rating=\"100\" Colour=\"0xFE0102\" Tonality=\"H#\" PlayCount=\"3\">\
           <TEMPO Inizio=\"30.0\" Bpm=\"130\" Metro=\"7/8\" Battito=\"9\"/><TEMPO Inizio=\"0.5\" Bpm=\"128\" Metro=\"7/8\" Battito=\"1\"/><TEMPO Inizio=\"60.0\" Bpm=\"128\" Metro=\"4/4\" Battito=\"1\"/>\
           <POSITION_MARK Type=\"3\" Start=\"1.0\" Num=\"-1\"/><POSITION_MARK Type=\"3\" Start=\"2.0\" Num=\"-1\"/>\
           <POSITION_MARK Type=\"1\" Start=\"0.0\" Num=\"-1\"/><POSITION_MARK Name=\"{long}\" Type=\"0\" Start=\"5.0\" Num=\"7\"/>\
         </TRACK>\
         <TRACK TrackID=\"8\" Name=\"Twin\" Location=\"file:///{m_rel}/odd.mp3\"><POSITION_MARK Name=\"Second\" Type=\"0\" Start=\"9.0\" Num=\"1\"/></TRACK>\
         <TRACK TrackID=\"9\" Name=\"Broken\" Location=\"file://localhost/bad%FFname.mp3\"/>\
         <TRACK TrackID=\"10\" Name=\"Nowhere\"/>\
         </COLLECTION><PLAYLISTS><NODE Type=\"0\" Name=\"ROOT\"><NODE Type=\"1\" Name=\"Set\" KeyType=\"0\"><TRACK Key=\"8\"/><TRACK Key=\"7\"/><TRACK Key=\"99\"/></NODE>\
         <NODE Type=\"1\" Name=\"Set\" KeyType=\"0\"/></NODE></PLAYLISTS></DJ_PLAYLISTS>",
        long = "x".repeat(80),
        m_rel = m.trim_start_matches('/'),
    );
    let path = t.dir.path().join("odd.xml");
    std::fs::write(&path, xml).unwrap();
    let (report, _) = import(&t, import_input(&path));
    let codes: Vec<WarningCode> = report.warnings.iter().map(|w| w.code).collect();
    for want in [
        WarningCode::FileMissing,
        WarningCode::RatingNonstandard,
        WarningCode::ColourNonstandard,
        WarningCode::KeyUnparsable,
        WarningCode::TempoUnordered,
        WarningCode::DuplicateLocation,
        WarningCode::LocationUnparsable,
        WarningCode::PlaylistEntryUnknown,
        WarningCode::DuplicateNameRenamed,
    ] {
        assert!(codes.contains(&want), "{want:?} missing from {codes:?}");
    }
    assert_eq!(codes.iter().filter(|c| **c == WarningCode::LocationUnparsable).count(), 2);
    let lost: Vec<(LostWhat, u64)> = report.lost.iter().map(|l| (l.what, l.count)).collect();
    assert_eq!(lost, [(LostWhat::FadeMarks, 1), (LostWhat::LoadMarks, 1), (LostWhat::Non44Meter, 1), (LostWhat::UnresolvedPlaylistEntries, 1)]);
    assert_eq!((report.counts.tracks, report.counts.tracks_created, report.counts.playlists, report.counts.playlist_entries), (4, 1, 2, 1));

    let odd = by_title(&t.lib, "Odd");
    assert_eq!(odd.user.rating, 2);
    assert_eq!(odd.user.colour, Some(Colour::Red));
    assert_eq!(odd.meta.key, None);
    assert_eq!(odd.stats.play_count, 3);
    let grid = t.lib.grid_get(&TrackArg { track: odd.uid.clone() }).unwrap().unwrap();
    assert_eq!(grid.beats_per_bar, 7);
    let markers = grid.markers.unwrap();
    assert_eq!(markers.iter().map(|m| (m.position_ms.round() as i64, m.beat_in_bar)).collect::<Vec<_>>(), [(500, 1), (30_000, 2), (60_000, 1)]);
    let cues = t.lib.cues_get(&TrackArg { track: odd.uid.clone() }).unwrap().cues;
    let shape: Vec<(CueKind, Option<u8>, i64, usize)> = cues.iter().map(|c| (c.kind, c.index, c.position_ms.round() as i64, c.name.chars().count())).collect();
    // The second TRACK with the same file joined the first: its hot cue 2 is there too.
    assert_eq!(shape, [(CueKind::Cue, None, 1000, 0), (CueKind::Hot, Some(2), 9000, 6), (CueKind::Hot, Some(8), 5000, 64)]);
}

#[test]
fn conflicts_follow_on_conflict_and_offsets_shift_everything() {
    let t = open();
    let (_, _, file) = import_fixture(&t);
    let glass = by_title(&t.lib, "Glass Harbour");
    // The DJ moves the cue point and hot cue 1, renames the track and locks nothing.
    let mut cues = t.lib.cues_get(&TrackArg { track: glass.uid.clone() }).unwrap();
    cues.cues[0].position_ms = 2000.0;
    cues.cues[1].position_ms = 3000.0;
    t.lib.cues_put(&cues).unwrap();
    t.lib.tracks_update(&TrackUpdate { uid: glass.uid.clone(), rating: Some(1), overrides: Some(OverridesUpdate { title: Some(Some("My Title".into())), ..Default::default() }), ..TrackUpdate::default() }).unwrap();
    let mapped = |on_conflict| RekordboxImport {
        on_conflict,
        path_map: Some(vec![PathMap { from: "/home/dj/Music".into(), to: file.parent().unwrap().to_string_lossy().into_owned() }]),
        ..import_input(&root().join(FIXTURE))
    };
    let (merge, _) = import(&t, mapped(OnConflict::Merge));
    let codes: Vec<WarningCode> = merge.warnings.iter().filter(|w| w.track.as_deref() == Some(glass.uid.as_str())).map(|w| w.code).collect();
    assert_eq!(codes, [WarningCode::HotCueIndexConflict, WarningCode::CuePointConflict]);
    let kept = t.lib.tracks_get(&Uids { uids: vec![glass.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!((kept.meta.title.as_str(), kept.user.rating), ("My Title", 1));
    let positions = |lib: &Library| lib.cues_get(&TrackArg { track: glass.uid.clone() }).unwrap().cues.iter().map(|c| c.position_ms.round() as i64).collect::<Vec<_>>();
    assert_eq!(positions(&t.lib)[..2], [2000, 3000]);

    let (prefer, _) = import(&t, mapped(OnConflict::PreferXml));
    assert!(prefer.warnings.iter().all(|w| !matches!(w.code, WarningCode::CuePointConflict | WarningCode::HotCueIndexConflict)));
    let taken = t.lib.tracks_get(&Uids { uids: vec![glass.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!((taken.meta.title.as_str(), taken.user.rating), ("Glass Harbour", 4));
    assert_eq!(positions(&t.lib)[..2], [513, 513]);

    // An offset moves cues and grid together; keep_analysis leaves the grid alone.
    let other = open();
    let (_, _, file) = import_fixture(&other);
    let shifted = RekordboxImport {
        offset_ms: Some(-13.0),
        grids: GridsMode::KeepAnalysis,
        path_map: Some(vec![PathMap { from: "/home/dj/Music".into(), to: file.parent().unwrap().to_string_lossy().into_owned() }]),
        ..import_input(&root().join(FIXTURE))
    };
    let lib2 = open();
    let (r, _) = import(&lib2, shifted);
    assert_eq!(r.counts.grids, 0);
    let g = by_title(&lib2.lib, "Glass Harbour");
    assert!(lib2.lib.grid_get(&TrackArg { track: g.uid.clone() }).unwrap().is_none());
    let c = lib2.lib.cues_get(&TrackArg { track: g.uid.clone() }).unwrap().cues;
    assert_eq!(c.iter().map(|c| c.position_ms.round() as i64).collect::<Vec<_>>(), [500, 500, 63_413, 94_885]);
    // Without a grid the saved loop is kept as a memory loop.
    let kept_loop = &c[3];
    assert_eq!((kept_loop.kind, kept_loop.loop_.map(|l| (l.length_ms.round() as i64, l.length_beats))), (CueKind::Memory, Some((7869, None))));
}

#[test]
fn a_source_track_without_a_path_exports_through_its_file_location() {
    // Local files listed the track without a path; the same audio added as a plain file merged
    // into it, so the primary location has no path and the file location holds it.
    let t = open();
    let music = t.dir.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let path = music.join("kick120_Amin.wav");
    std::fs::write(&path, audio_bytes(7, 2048)).unwrap();
    let listed = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: source("1889b21721/kick120_Amin.wav", "Kick 120", "Example Artist"), file: None }).unwrap();
    let file = FileFacts { path: path.to_string_lossy().into_owned(), size_bytes: 2048 };
    let added = t.lib.tracks_ensure(&EnsureTrack { plugin_id: FILE_PLUGIN.into(), track: source(&file.path, "Kick 120", "Example Artist"), file: Some(file) }).unwrap();
    t.lib.tracks_set_content_hash(&SetContentHash { uid: listed.uid.clone(), content_hash: hash(7) }).unwrap();
    let survivor = t.lib.tracks_set_content_hash(&SetContentHash { uid: added.uid.clone(), content_hash: hash(7) }).unwrap().uid;
    let track = t.lib.tracks_get(&Uids { uids: vec![survivor.clone()] }).unwrap().tracks.remove(0);
    let primary = track.locations.iter().find(|l| l.primary).unwrap();
    assert_eq!((primary.plugin_id.as_str(), primary.file.is_none()), (LOCAL, true), "{track:?}");
    assert!(track.locations.iter().any(|l| l.plugin_id == FILE_PLUGIN && !l.primary));

    let friday = t.lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Crate, name: "Friday".into(), position: None, smart: None }).unwrap();
    t.lib.crates_add(&CratesAdd { crate_: friday.uid, tracks: vec![survivor], position: None }).unwrap();
    let out = t.dir.path().join("out.xml");
    let report = export(&t, &out, ExportScope::All);
    assert_eq!((report.counts.tracks, report.counts.tracks_file_missing, report.counts.playlist_entries), (1, 0, 1));
    assert!(!report.lost.iter().any(|l| l.what == LostWhat::RemoteTracks), "{:?}", report.lost);
    let xml = std::fs::read_to_string(&out).unwrap();
    assert!(xml.contains("<COLLECTION Entries=\"1\">"), "{xml}");
    assert!(xml.contains("kick120_Amin.wav"), "{xml}");
    assert!(xml.contains("Name=\"Friday\" Type=\"1\" KeyType=\"0\" Entries=\"1\""), "{xml}");
}

#[test]
fn an_empty_artist_exports_as_the_placeholder_and_imports_back_as_empty() {
    let t = open();
    let music = t.dir.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let track = local_track(&t.lib, &music, "untitled.wav", "Untagged", "");
    let out = t.dir.path().join("out.xml");
    export(&t, &out, ExportScope::All);
    let xml = std::fs::read_to_string(&out).unwrap();
    assert!(xml.contains(&format!("Artist=\"{UNKNOWN_ARTIST}\"")), "{xml}");
    let input = RekordboxImport { on_conflict: OnConflict::PreferXml, ..import_input(&out) };
    let (report, _) = import(&t, input);
    assert_eq!(report.counts.tracks_matched, 1);
    let after = t.lib.tracks_get(&Uids { uids: vec![track.uid] }).unwrap().tracks.remove(0);
    assert_eq!(after.meta.artist, "", "the placeholder is not stored as an artist");
    assert!(!after.overrides.contains(&OverrideField::Artist), "{:?}", after.overrides);
}

#[test]
fn a_saved_set_exports_as_one_playlist_in_song_order_and_tracks_export_without_one() {
    let t = open();
    let music = t.dir.path().join("music");
    std::fs::create_dir_all(&music).unwrap();
    let a = local_track(&t.lib, &music, "a.wav", "Alpha", "Example Artist");
    let b = local_track(&t.lib, &music, "b.wav", "Beta", "Example Artist");
    let mut set: LibrarySet = serde_json::from_value(read("schemas/fixtures/library-set/valid/saved-arrangement.json")).unwrap();
    let first = set.arrangement["songs"][0].clone();
    let song = |id: &str, track_id: &str, at: f64| {
        let mut s = first.clone();
        s["id"] = id.into();
        s["track"] = serde_json::json!({ "plugin_id": LOCAL, "track_id": track_id });
        s["at_beat"] = at.into();
        s
    };
    set.arrangement["songs"] = serde_json::json!([song(first["id"].as_str().unwrap(), "b.wav", 0.0), song("s-two", "a.wav", 64.0), song("s-three", "b.wav", 128.0)]);
    t.lib.sets_put(&set).unwrap();

    let out = t.dir.path().join("set.xml");
    let report = export(&t, &out, ExportScope::Set(set.uid.clone()));
    assert_eq!((report.counts.tracks, report.counts.playlists, report.counts.playlist_entries), (2, 1, 3));
    let xml = std::fs::read_to_string(&out).unwrap();
    let from = xml.find("Name=\"Friday warm-up\"").expect("the set's playlist");
    let playlist = &xml[from..from + xml[from..].find("</NODE>").unwrap()];
    let keys: Vec<&str> = playlist.match_indices("<TRACK Key=\"").map(|(at, _)| &playlist[at + 12..at + 13]).collect();
    assert_eq!(keys, ["1", "2", "1"], "{playlist}");
    let first = xml.find("<TRACK TrackID=\"1\"").unwrap();
    assert!(xml[first..first + xml[first..].find('>').unwrap()].contains("Beta"), "{xml}");

    let only = t.dir.path().join("tracks.xml");
    let report = export(&t, &only, ExportScope::Tracks(vec![a.uid.clone()]));
    assert_eq!((report.counts.tracks, report.counts.playlists), (1, 0));
    assert!(!std::fs::read_to_string(&only).unwrap().contains("Beta"));

    set.arrangement["songs"][1]["track"]["track_id"] = "not-in-the-library.wav".into();
    set.arrangement["songs"][1]["track_hash"] = "f".repeat(64).into();
    t.lib.sets_put(&set).unwrap();
    let refused = t.lib.rekordbox_export(&RekordboxExport { path: t.dir.path().join("gap.xml").to_string_lossy().into_owned(), scope: ExportScope::Set(set.uid.clone()), tags_to_comment: None });
    assert_eq!(refused.unwrap_err().code, ErrorCode::NotFound);
    assert!(b.uid != a.uid);
}
