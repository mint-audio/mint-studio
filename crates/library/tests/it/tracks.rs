//! Track identity, locations, user fields, tags, content-hash upgrade and merge.

use crate::support::*;
use mint_studio_library::*;

#[test]
fn ensure_adds_a_provisional_track_once_and_refreshes_the_source_snapshot() {
    let t = open();
    let mut s = source("music/Glass Harbour.flac", "Glass Harbour", "Nova Field");
    s.genre = Some("Deep House".into());
    s.year = Some(2024);
    s.duration_sec = Some(372.0);
    s.remixer = Some("Example Remixer".into());
    s.bpm = Some(121.9);
    let file = FileFacts { path: "/home/dj/Music/Glass Harbour.flac".into(), size_bytes: 31_457_280 };
    let input = EnsureTrack { plugin_id: LOCAL.into(), track: s.clone(), file: Some(file.clone()) };
    let a = t.lib.tracks_ensure(&input).unwrap();
    assert_schema("library-track", &a);
    assert_eq!(a.identity, Identity::Provisional);
    assert_eq!(a.meta.genre.as_deref(), Some("Deep House"));
    assert_eq!(a.meta.duration_ms, Some(372_000));
    assert_eq!(a.meta.bpm, None, "a source bpm is only a hint");
    assert_eq!(a.meta.bpm_hint, Some(121.9));
    assert_eq!(a.meta.extra.as_ref().and_then(|e| e.remixer.as_deref()), Some("Example Remixer"));
    assert_eq!(a.locations[0].file.as_ref(), Some(&file));
    assert!(a.locations[0].primary);
    assert!(!a.flags.missing);

    let again = t.lib.tracks_ensure(&input).unwrap();
    assert_eq!(again.uid, a.uid);
    assert_eq!(t.lib.tracks_query(&query(10)).unwrap().total, 1);

    s.title = "Glass Harbour (Edit)".into();
    let renamed = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: Some(file) }).unwrap();
    assert_eq!(renamed.uid, a.uid);
    assert_eq!(renamed.meta.title, "Glass Harbour (Edit)");

    let by_location = t.lib.tracks_lookup(&LookupTrack::Location { plugin_id: LOCAL.into(), track_id: "music/Glass Harbour.flac".into() }).unwrap();
    assert_eq!(by_location.uid, a.uid);
    let e = t.lib.tracks_lookup(&LookupTrack::Hash { content_hash: hash(9) }).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    let e = t.lib.tracks_ensure(&EnsureTrack { plugin_id: "local".into(), track: source("x", "x", "y"), file: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
}

#[test]
fn embedded_artwork_is_kept_as_a_flag_that_follows_the_source() {
    let t = open();
    let mut s = source("music/Tide.flac", "Tide", "Nova Field");
    s.artwork_embedded = Some(true);
    let a = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s.clone(), file: None }).unwrap();
    assert!(a.meta.artwork_embedded);
    assert_eq!(a.meta.artwork, None);
    assert_schema("library-track", &a);
    assert_eq!(serde_json::to_value(&a).unwrap()["meta"]["artwork_embedded"], true);
    let read = t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks.remove(0);
    assert!(read.meta.artwork_embedded);

    // Both at once is refused; a loose cover file replaces the embedded one.
    let mut both = s.clone();
    both.artwork = Some("file:///home/dj/Music/cover.jpg".into());
    let e = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: both, file: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    s.artwork_embedded = None;
    s.artwork = Some("file:///home/dj/Music/cover.jpg".into());
    let b = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None }).unwrap();
    assert_eq!((b.uid.as_str(), b.meta.artwork_embedded, b.meta.artwork.as_deref()), (a.uid.as_str(), false, Some("file:///home/dj/Music/cover.jpg")));
    assert!(serde_json::to_value(&b).unwrap()["meta"].get("artwork_embedded").is_none());
    assert_schema("library-track", &b);
}

#[test]
fn a_file_known_outside_every_source_is_taken_over_by_the_source_that_lists_it() {
    let t = open();
    let path = "/home/dj/Music/Imported.mp3";
    let outside = t
        .lib
        .tracks_ensure(&EnsureTrack { plugin_id: FILE_PLUGIN.into(), track: source(path, "Imported", "Someone"), file: Some(FileFacts { path: path.into(), size_bytes: 5 }) })
        .unwrap();
    let listed = t
        .lib
        .tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: source("Imported.mp3", "Imported", "Someone"), file: Some(FileFacts { path: path.into(), size_bytes: 5 }) })
        .unwrap();
    assert_eq!(listed.uid, outside.uid);
    assert_eq!(listed.locations.len(), 1);
    assert_eq!(listed.locations[0].plugin_id, LOCAL);
}

#[test]
fn updates_set_and_clear_overrides_and_user_fields() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    analyse(&t.lib, &a.uid, 1, 124.0, key(9, true), 0.5);
    let up = t
        .lib
        .tracks_update(&TrackUpdate {
            uid: a.uid.clone(),
            rating: Some(4),
            colour: Some(Some(Colour::Aqua)),
            comment: Some("Warm-up opener".into()),
            overrides: Some(OverridesUpdate { genre: Some(Some("Deep House".into())), key: Some(Some(key(0, false))), ..OverridesUpdate::default() }),
        })
        .unwrap();
    assert_schema("library-track", &up);
    assert_eq!((up.user.rating, up.user.colour, up.user.comment.as_str()), (4, Some(Colour::Aqua), "Warm-up opener"));
    assert_eq!(up.overrides, [OverrideField::Genre, OverrideField::Key]);
    assert_eq!(up.meta.genre.as_deref(), Some("Deep House"));
    assert_eq!(up.meta.key, Some(key(0, false)), "the key override wins over analysis");
    assert_eq!(up.analysis.as_ref().unwrap().key, Some(key(9, true)));

    // JSON null clears; absent keeps.
    let clear: TrackUpdate = serde_json::from_value(serde_json::json!({"uid": a.uid, "colour": null, "overrides": {"key": null}})).unwrap();
    let up = t.lib.tracks_update(&clear).unwrap();
    assert_eq!(up.user.colour, None);
    assert_eq!(up.user.rating, 4);
    assert_eq!(up.overrides, [OverrideField::Genre]);
    assert_eq!(up.meta.key, Some(key(9, true)));

    let e = t.lib.tracks_update(&TrackUpdate { uid: a.uid.clone(), rating: Some(6), ..TrackUpdate::default() }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let e = t.lib.tracks_update(&TrackUpdate { uid: "01JF8Z3K7Q0000000000000000".into(), ..TrackUpdate::default() }).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
}

#[test]
fn tags_are_assigned_counted_searched_and_removed_with_their_category() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    let b = ensure(&t.lib, "b.flac", "Beta", "X");
    let genre = t.lib.tags_catalog().unwrap().categories[0].uid.clone();
    let deep = t.lib.tags_create(&TagCreate { category: genre.clone(), name: "Deep".into(), position: None }).unwrap();
    let e = t.lib.tags_create(&TagCreate { category: genre.clone(), name: "deep".into(), position: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::DuplicateName);
    let vocal = t.lib.tags_create(&TagCreate { category: genre.clone(), name: "Vocal".into(), position: Some(0) }).unwrap();
    assert_eq!(vocal.position, 0);

    let n = t.lib.tracks_tag(&TagTracks { uids: vec![a.uid.clone(), b.uid.clone()], add: vec![deep.uid.clone()], remove: vec![] }).unwrap();
    assert_eq!(n.updated, 2);
    let n = t.lib.tracks_tag(&TagTracks { uids: vec![a.uid.clone()], add: vec![deep.uid.clone()], remove: vec![] }).unwrap();
    assert_eq!(n.updated, 0);
    let catalog = t.lib.tags_catalog().unwrap();
    assert_schema("library-tags", &catalog);
    let tags = &catalog.categories[0].tags;
    assert_eq!(tags.iter().map(|t| (t.name.as_str(), t.position, t.count)).collect::<Vec<_>>(), [("Vocal", 0, 0), ("Deep", 1, 2)]);

    // Tag names are searchable, and a rename re-indexes.
    let found = t.lib.tracks_query(&Query { text: Some("deep".into()), ..query(10) }).unwrap();
    assert_eq!(found.total, 2);
    t.lib.tags_update(&TagUpdate { uid: deep.uid.clone(), name: Some("Hypnotic".into()), ..TagUpdate::default() }).unwrap();
    assert_eq!(t.lib.tracks_query(&Query { text: Some("deep".into()), ..query(10) }).unwrap().total, 0);
    assert_eq!(t.lib.tracks_query(&Query { text: Some("hypno".into()), ..query(10) }).unwrap().total, 2);

    let deleted = t.lib.tags_delete(&UidArg { uid: genre }).unwrap();
    assert_eq!(deleted.deleted, 3);
    let a = t.lib.tracks_get(&Uids { uids: vec![a.uid] }).unwrap().tracks.remove(0);
    assert!(a.user.tags.is_empty());
    assert_eq!(t.lib.tags_catalog().unwrap().categories.iter().map(|c| c.position).collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn a_content_hash_upgrades_identity_and_a_second_track_with_it_merges_into_the_older() {
    let t = open();
    let older = ensure(&t.lib, "a.flac", "Alpha", "X");
    std::thread::sleep(std::time::Duration::from_millis(5));
    let newer = t
        .lib
        .tracks_ensure(&EnsureTrack { plugin_id: REMOTE.into(), track: SourceTrack { id: "trk_1".into(), title: "Alpha".into(), artist: "X".into(), ..SourceTrack::default() }, file: None })
        .unwrap();
    // User data on both sides.
    t.lib.tracks_update(&TrackUpdate { uid: newer.uid.clone(), rating: Some(5), comment: Some("from the remote copy".into()), ..TrackUpdate::default() }).unwrap();
    t.lib.tracks_update(&TrackUpdate { uid: older.uid.clone(), colour: Some(Some(Colour::Red)), ..TrackUpdate::default() }).unwrap();
    let gig = t.lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Crate, name: "Gig".into(), position: None, smart: None }).unwrap();
    t.lib.crates_add(&CratesAdd { crate_: gig.uid.clone(), tracks: vec![newer.uid.clone(), older.uid.clone()], position: None }).unwrap();
    let cue = |uid: &str, kind: CueKind, index: Option<u8>, ms: f64, name: &str| Cue {
        uid: uid.into(),
        kind,
        index,
        name: name.into(),
        colour: None,
        position_ms: ms,
        position_beats: None,
        loop_: None,
        active_loop: false,
    };
    t.lib
        .cues_put(&Cues {
            track: older.uid.clone(),
            cues: vec![cue("01JF8Z3K7Q0000000000000301", CueKind::Hot, Some(1), 500.0, "older 1"), cue("01JF8Z3K7Q0000000000000302", CueKind::Memory, None, 9000.0, "")],
        })
        .unwrap();
    t.lib
        .cues_put(&Cues {
            track: newer.uid.clone(),
            cues: vec![
                cue("01JF8Z3K7Q0000000000000311", CueKind::Hot, Some(1), 700.0, "newer 1"),
                cue("01JF8Z3K7Q0000000000000312", CueKind::Hot, Some(2), 800.0, "newer 2"),
                cue("01JF8Z3K7Q0000000000000313", CueKind::Memory, None, 9000.4, "dup"),
            ],
        })
        .unwrap();
    t.lib.history_record_play(&RecordPlay { track: newer.uid.clone(), deck: 1, started_at: "2026-12-17T20:00:00Z".into(), played_ms: 60_000, ended: true, reached_end: false, edit_list: None }).unwrap();

    let first = t.lib.tracks_set_content_hash(&SetContentHash { uid: older.uid.clone(), content_hash: hash(7) }).unwrap();
    assert_eq!(first, SetContentHashResult { uid: older.uid.clone(), merged_from: vec![] });
    let (_sub, events) = record(&t.lib);
    let merged = t.lib.tracks_set_content_hash(&SetContentHash { uid: newer.uid.clone(), content_hash: hash(7) }).unwrap();
    assert_eq!(merged, SetContentHashResult { uid: older.uid.clone(), merged_from: vec![newer.uid.clone()] });

    let ev = events.lock().unwrap().clone();
    assert_schema("library-event", &ev[0]);
    match &ev[0] {
        LibraryEvent::Changed { merged: Some(m), tracks: Some(tr), .. } => {
            assert_eq!(m, &[Merged { from: newer.uid.clone(), into: older.uid.clone() }]);
            assert_eq!(tr.removed, [newer.uid.clone()]);
        }
        other => panic!("{other:?}"),
    }
    // The loser's uid still resolves.
    let s = t.lib.tracks_get(&Uids { uids: vec![newer.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!(s.uid, older.uid);
    assert_eq!(s.identity, Identity::Content);
    assert_eq!(s.locations.len(), 2);
    assert_eq!(s.locations.iter().filter(|l| l.primary).count(), 1);
    assert_eq!(s.locations[0].plugin_id, LOCAL, "the survivor's primary stays");
    assert_eq!((s.user.rating, s.user.colour, s.user.comment.as_str()), (5, Some(Colour::Red), "from the remote copy"));
    assert_eq!(s.stats.play_count, 1);
    assert_schema("library-track", &s);
    let entries = t.lib.tracks_query(&Query { scope: Some(Scope::Crate { crate_: gig.uid.clone() }), ..query(10) }).unwrap();
    assert_eq!(entries.total, 1);
    assert_eq!(t.lib.crates_tree().unwrap().nodes[0].count, 1);
    let cues = t.lib.cues_get(&TrackArg { track: newer.uid.clone() }).unwrap();
    let names: Vec<(&str, Option<u8>)> = cues.cues.iter().map(|c| (c.name.as_str(), c.index)).collect();
    assert_eq!(names, [("older 1", Some(1)), ("newer 2", Some(2)), ("", None)]);

    // Replaced audio: a different hash on a hashed track clears the analysis but keeps cues.
    t.lib.tracks_set_analysis(&SetAnalysis { content_hash: hash(7), summary: summary(Some(124.0), Some(key(9, true)), 0.5) }).unwrap();
    let r = t.lib.tracks_set_content_hash(&SetContentHash { uid: older.uid.clone(), content_hash: hash(8) }).unwrap();
    assert_eq!(r.uid, older.uid);
    let s = t.lib.tracks_get(&Uids { uids: vec![older.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!((s.analysis.is_none(), s.meta.bpm, s.content_hash.as_deref()), (true, None, Some(hash(8).as_str())));
    assert_eq!(t.lib.cues_get(&TrackArg { track: older.uid }).unwrap().cues.len(), 3);
}

#[test]
fn analysis_and_stems_apply_by_hash_and_relocating_marks_the_track_stale() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    let e = t.lib.tracks_set_analysis(&SetAnalysis { content_hash: hash(3), summary: summary(Some(120.0), None, 0.4) }).unwrap_err();
    assert_eq!(e.code, ErrorCode::NotFound);
    t.lib.tracks_set_content_hash(&SetContentHash { uid: a.uid.clone(), content_hash: hash(3) }).unwrap();
    let out = t.lib.tracks_set_analysis(&SetAnalysis { content_hash: hash(3), summary: summary(None, Some(key(2, false)), 0.4) }).unwrap();
    assert_eq!(out.uid, a.uid);
    t.lib.tracks_set_stems(&SetStems { content_hash: hash(3), has_stems: true }).unwrap();
    let s = t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks.remove(0);
    assert_schema("library-track", &s);
    assert!(s.flags.has_stems);
    assert_eq!(s.analysis.as_ref().unwrap().beats_per_bar, None, "no grid: no bpm and no beats per bar");
    assert_eq!(s.meta.key, Some(key(2, false)));
    assert_eq!(s.analysis.as_ref().unwrap().key_confidence, Some(0.62), "the key's confidence is kept with it");
    let bad = SetAnalysis { content_hash: hash(3), summary: AnalysisSummary { energy: Some(1.5), ..summary(None, None, 0.0) } };
    assert_eq!(t.lib.tracks_set_analysis(&bad).unwrap_err().code, ErrorCode::InvalidArgument);
    for key_confidence in [None, Some(1.5)] {
        let bad = SetAnalysis { content_hash: hash(3), summary: AnalysisSummary { key_confidence, ..summary(None, Some(key(2, false)), 0.4) } };
        assert_eq!(t.lib.tracks_set_analysis(&bad).unwrap_err().code, ErrorCode::InvalidArgument, "{key_confidence:?}");
    }

    let moved = t
        .lib
        .tracks_relocate(&Relocate { uid: a.uid.clone(), plugin_id: LOCAL.into(), track_id: "moved/a.flac".into(), file: Some(FileFacts { path: "/music/moved/a.flac".into(), size_bytes: 1000 }) })
        .unwrap();
    assert_eq!(moved.identity, Identity::Stale);
    assert_eq!(moved.locations.len(), 1);
    assert_eq!(moved.locations[0].track_id, "moved/a.flac");
    // Re-hashing with the same hash confirms the file.
    t.lib.tracks_set_content_hash(&SetContentHash { uid: a.uid.clone(), content_hash: hash(3) }).unwrap();
    assert_eq!(t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks[0].identity, Identity::Content);

    let b = ensure(&t.lib, "b.flac", "Beta", "X");
    let e = t.lib.tracks_relocate(&Relocate { uid: a.uid.clone(), plugin_id: LOCAL.into(), track_id: "b.flac".into(), file: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    let removed = t.lib.tracks_remove(&Uids { uids: vec![b.uid.clone(), "01JF8Z3K7Q0000000000000000".into()] }).unwrap();
    assert_eq!(removed.removed, 1);
    assert!(t.lib.tracks_get(&Uids { uids: vec![b.uid] }).unwrap().tracks.is_empty());
}

#[test]
fn a_changed_token_makes_a_hashed_track_stale() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    t.lib.tracks_set_content_hash(&SetContentHash { uid: a.uid.clone(), content_hash: hash(5) }).unwrap();
    let mut s = source("a.flac", "Alpha", "X");
    s.content_change_token = Some("200-1000".into());
    let after = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None }).unwrap();
    assert_eq!(after.identity, Identity::Stale);
    assert_eq!(after.locations[0].change_token.as_deref(), Some("200-1000"));
}
