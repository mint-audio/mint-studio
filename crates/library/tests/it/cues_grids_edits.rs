//! Saved cues and loops, beat grid overrides, the analysis override and edit lists.

use crate::support::*;
use mint_studio_library::*;

const ENGINE: &str = "https://mint-studio.dev/schemas/engine-command.schema.json#/$defs";

fn cue(uid: &str, kind: CueKind, index: Option<u8>, ms: f64) -> Cue {
    Cue { uid: uid.into(), kind, index, name: String::new(), colour: None, position_ms: ms, position_beats: None, loop_: None, active_loop: false }
}

fn uid(n: u32) -> String {
    format!("01JF8Z3K7Q00000000000{n:05}")
}

/// A 120 BPM beats-form grid: beat i at 0.5 + 0.5 i seconds, downbeat at index 0.
fn grid_120(beats: usize) -> BeatGrid {
    BeatGrid { beats: (0..beats).map(|i| 0.5 + 0.5 * i as f64).collect(), bpm: 120.0, downbeat_index: 0, beats_per_bar: Some(4) }
}

#[test]
fn cues_are_validated_ordered_and_sent_to_decks_in_the_engine_shapes() {
    let t = open();
    let mut s = source("a.flac", "Alpha", "X");
    s.duration_sec = Some(300.0);
    let a = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None }).unwrap();
    let mut memory = cue(&uid(4), CueKind::Memory, None, 60_000.0);
    memory.colour = Some("#ff0000".into());
    let mut lp = cue(&uid(3), CueKind::Loop, Some(1), 90_000.0);
    lp.loop_ = Some(CueLoop { length_ms: 8000.0, length_beats: Some(16.0) });
    lp.active_loop = true;
    let mut hot = cue(&uid(2), CueKind::Hot, Some(9), 120_000.0);
    hot.name = "Outro".into();
    let cues = Cues { track: a.uid.clone(), cues: vec![memory, lp, hot, cue(&uid(1), CueKind::Cue, None, 512.5), cue(&uid(5), CueKind::Hot, Some(1), 512.5)] };
    let stored = t.lib.cues_put(&cues).unwrap();
    assert_schema("library-cues", &stored);
    let order: Vec<(CueKind, Option<u8>)> = stored.cues.iter().map(|c| (c.kind, c.index)).collect();
    assert_eq!(order, [(CueKind::Cue, None), (CueKind::Hot, Some(1)), (CueKind::Hot, Some(9)), (CueKind::Loop, Some(1)), (CueKind::Memory, None)]);
    assert!(t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks[0].flags.has_cues);

    let deck = t.lib.cues_for_deck(&TrackArg { track: a.uid.clone() }).unwrap();
    assert_eq!(deck.cue_point, Some(MsPosition { ms: 512.5 }));
    assert_eq!(deck.hot_cues.iter().map(|h| h.index).collect::<Vec<_>>(), [1, 9]);
    assert_eq!(deck.saved_loops, [DeckLoadSavedLoop { index: 1, start: MsPosition { ms: 90_000.0 }, beats: 16.0 }]);
    assert_ref(&format!("{ENGINE}/position"), deck.cue_point.as_ref().unwrap());
    for h in &deck.hot_cues {
        assert_ref(&format!("{ENGINE}/savedCue"), h);
    }
    assert_ref(&format!("{ENGINE}/savedLoopSlot"), &deck.saved_loops[0]);

    let refuse = |cues: Vec<Cue>| t.lib.cues_put(&Cues { track: a.uid.clone(), cues }).unwrap_err().code;
    assert_eq!(refuse(vec![cue(&uid(1), CueKind::Hot, Some(1), 400_000.0)]), ErrorCode::InvalidArgument, "beyond the track");
    assert_eq!(refuse(vec![cue(&uid(1), CueKind::Cue, None, 1.0), cue(&uid(2), CueKind::Cue, None, 2.0)]), ErrorCode::InvalidArgument);
    assert_eq!(refuse(vec![cue(&uid(1), CueKind::Hot, Some(2), 1.0), cue(&uid(2), CueKind::Hot, Some(2), 2.0)]), ErrorCode::InvalidArgument);
    let mut a1 = cue(&uid(1), CueKind::Memory, None, 1.0);
    a1.loop_ = Some(CueLoop { length_ms: 100.0, length_beats: None });
    a1.active_loop = true;
    let mut a2 = a1.clone();
    a2.uid = uid(2);
    assert_eq!(refuse(vec![a1, a2]), ErrorCode::InvalidArgument, "two active loops");
    assert_eq!(t.lib.cues_get(&TrackArg { track: a.uid }).unwrap().cues.len(), 5, "refused puts change nothing");
}

#[test]
fn saving_from_a_deck_merges_positions_by_kind_and_index() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    let mut intro = cue(&uid(10), CueKind::Hot, Some(1), 500.0);
    intro.name = "Intro".into();
    intro.colour = Some("#28e214".into());
    let mut lp = cue(&uid(12), CueKind::Loop, Some(2), 4500.0);
    lp.loop_ = Some(CueLoop { length_ms: 2000.0, length_beats: Some(4.0) });
    lp.active_loop = true;
    t.lib.cues_put(&Cues { track: a.uid.clone(), cues: vec![intro, cue(&uid(11), CueKind::Hot, Some(2), 1000.0), lp, cue(&uid(13), CueKind::Memory, None, 7000.0)] }).unwrap();

    // The engine's event exactly as it arrives, envelope included.
    let changed: DeckCuesChanged = serde_json::from_value(serde_json::json!({
        "v": 1, "frame": 96000, "event": "deck.cues.changed", "deck": 1,
        "cue_point": {"beat": 0.0, "ms": 0.0},
        "hot_cues": [{"index": 1, "beat": 1.0, "ms": 1000.0}, {"index": 3, "beat": 3.0, "ms": 2000.0}],
        "saved_loops": [{"index": 2, "start_beat": 8.0, "start_ms": 4500.0, "beats": 8.0}]
    }))
    .expect("the whole engine event is accepted");
    let out = t.lib.cues_save_deck(&CuesSaveDeck { track: a.uid.clone(), cues_changed: changed, beat_grid: Some(grid_120(64)) }).unwrap();
    assert_schema("library-cues", &out);
    let view: Vec<(CueKind, Option<u8>, &str, f64)> = out.cues.iter().map(|c| (c.kind, c.index, c.name.as_str(), c.position_ms)).collect();
    assert_eq!(
        view,
        [(CueKind::Hot, Some(1), "Intro", 1000.0), (CueKind::Hot, Some(3), "", 2000.0), (CueKind::Loop, Some(2), "", 4500.0), (CueKind::Memory, None, "", 7000.0)],
        "no cue point at 0 ms, hot 2 deleted, hot 1 keeps its name"
    );
    assert_eq!(out.cues[0].uid, uid(10));
    assert_eq!(out.cues[0].colour.as_deref(), Some("#28e214"));
    let saved = &out.cues[2];
    assert!(saved.active_loop, "the active loop survives with its index");
    assert_eq!(saved.loop_, Some(CueLoop { length_ms: 4000.0, length_beats: Some(8.0) }));

    // Saved loops need the grid to get their length.
    let gridless = DeckCuesChanged {
        v: None,
        frame: None,
        event: None,
        deck: 1,
        cue_point: DeckMark { beat: None, ms: 250.0 },
        hot_cues: vec![],
        saved_loops: vec![DeckSavedLoop { index: 1, start_beat: 0.0, start_ms: 0.0, beats: 4.0 }],
    };
    let e = t.lib.cues_save_deck(&CuesSaveDeck { track: a.uid.clone(), cues_changed: gridless, beat_grid: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
}

#[test]
fn grid_overrides_drive_bpm_cue_beats_locking_and_the_analysis_override() {
    let t = open();
    let mut s = source("a.flac", "Alpha", "X");
    s.duration_sec = Some(4.0);
    let a = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None }).unwrap();
    analyse(&t.lib, &a.uid, 1, 122.0, key(9, true), 0.5);
    let mut hot = cue(&uid(1), CueKind::Hot, Some(1), 1250.0);
    hot.position_beats = Some(99.0);
    t.lib.cues_put(&Cues { track: a.uid.clone(), cues: vec![hot] }).unwrap();
    assert_eq!(t.lib.cues_get(&TrackArg { track: a.uid.clone() }).unwrap().cues[0].position_beats, Some(99.0), "no override: kept as given");
    assert_eq!(t.lib.tracks_analysis_override(&UidArg { uid: a.uid.clone() }).unwrap(), None);

    // One 120 BPM marker at -250 ms on beat 4: the first downbeat at or after 0 is 250 ms.
    let markers = GridInput {
        track: a.uid.clone(),
        beats_per_bar: 4,
        markers: Some(vec![GridMarker { position_ms: -250.0, bpm: 120.0, beat_in_bar: 4 }]),
        locked: false,
        origin: GridOrigin::User,
        beats: None,
        bpm: None,
        downbeat_index: None,
    };
    let g = t.lib.grid_put(&markers).unwrap();
    assert_schema("library-grid", &g);
    let track = t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!(track.meta.bpm, Some(120.0), "the grid override's bpm wins over analysis");
    // Beats from the first non-negative beat (250 ms): 1250 ms is beat 2.
    assert_eq!(t.lib.cues_get(&TrackArg { track: a.uid.clone() }).unwrap().cues[0].position_beats, Some(2.0));
    let o = t.lib.tracks_analysis_override(&UidArg { uid: a.uid.clone() }).unwrap().unwrap();
    assert_ref("https://mint-studio.dev/schemas/analysis-override.schema.json", &o);
    assert_eq!(o.grid, Some(OverrideGrid::Steady { bpm: 120.0, anchor_seconds: 0.25, beats_per_bar: 4 }));
    assert_eq!(o.key, None);

    // Two segments become explicit beats up to the track's duration.
    let two = GridInput {
        markers: Some(vec![GridMarker { position_ms: 500.0, bpm: 120.0, beat_in_bar: 1 }, GridMarker { position_ms: 2500.0, bpm: 150.0, beat_in_bar: 1 }]),
        ..markers.clone()
    };
    t.lib.grid_put(&two).unwrap();
    t.lib.tracks_update(&TrackUpdate { uid: a.uid.clone(), overrides: Some(OverridesUpdate { key: Some(Some(key(0, false))), ..OverridesUpdate::default() }), ..TrackUpdate::default() }).unwrap();
    let o = t.lib.tracks_analysis_override(&UidArg { uid: a.uid.clone() }).unwrap().unwrap();
    assert_ref("https://mint-studio.dev/schemas/analysis-override.schema.json", &o);
    match o.grid {
        Some(OverrideGrid::Beats { beats, downbeat_index: 0, beats_per_bar: 4 }) => {
            let ms: Vec<i64> = beats.iter().map(|b| (b * 1000.0).round() as i64).collect();
            assert_eq!(&ms[..6], [500, 1000, 1500, 2000, 2500, 2900]);
            assert!(*ms.last().unwrap() >= 4000);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(o.key, Some(Some(key(0, false))));

    // Locking freezes it.
    let locked = t.lib.grid_lock(&GridLock { track: a.uid.clone(), locked: true, beat_grid: None }).unwrap();
    assert!(locked.locked);
    assert!(t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks[0].flags.grid_locked);
    assert_eq!(t.lib.grid_put(&markers).unwrap_err().code, ErrorCode::GridLocked);
    assert_eq!(t.lib.grid_clear(&GridClear { track: a.uid.clone(), beat_grid: None }).unwrap_err().code, ErrorCode::GridLocked);
    assert_eq!(t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: Some(grid_120(8)) }).unwrap_err().code, ErrorCode::GridLocked);
    t.lib.grid_lock(&GridLock { track: a.uid.clone(), locked: false, beat_grid: None }).unwrap();

    // A deck's edit is stored verbatim in beats form and returned to analysis unchanged.
    let deck_grid = BeatGrid { beats: vec![0.5125, 1.0045, 1.4965, 1.9885], bpm: 121.95, downbeat_index: 1, beats_per_bar: None };
    let saved = t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: Some(deck_grid.clone()) }).unwrap().unwrap();
    assert_schema("library-grid", &saved);
    assert_eq!((saved.beats.as_deref(), saved.bpm, saved.downbeat_index, saved.beats_per_bar, saved.origin), (Some(&deck_grid.beats[..]), Some(121.95), Some(1), 4, GridOrigin::User));
    let o = t.lib.tracks_analysis_override(&UidArg { uid: a.uid.clone() }).unwrap().unwrap();
    assert_eq!(o.grid, Some(OverrideGrid::Beats { beats: deck_grid.beats.clone(), downbeat_index: 1, beats_per_bar: 4 }));

    t.lib.grid_clear(&GridClear { track: a.uid.clone(), beat_grid: None }).unwrap();
    assert_eq!(t.lib.grid_get(&TrackArg { track: a.uid.clone() }).unwrap(), None);
    assert_eq!(t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks[0].meta.bpm, Some(122.0));

    // Locking without an override freezes the effective grid the caller passes.
    assert_eq!(t.lib.grid_lock(&GridLock { track: a.uid.clone(), locked: true, beat_grid: None }).unwrap_err().code, ErrorCode::InvalidArgument);
    let frozen = t.lib.grid_lock(&GridLock { track: a.uid.clone(), locked: true, beat_grid: Some(grid_120(8)) }).unwrap();
    assert_eq!((frozen.origin, frozen.locked), (GridOrigin::Analysis, true));
    let one = GridInput { beats_per_bar: 1, ..markers };
    t.lib.grid_lock(&GridLock { track: a.uid.clone(), locked: false, beat_grid: None }).unwrap();
    assert_eq!(t.lib.grid_put(&one).unwrap_err().code, ErrorCode::InvalidArgument);
}

#[test]
fn edit_lists_snap_to_bars_keep_their_order_and_flag_the_track() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    let edit = |n: u32, name: &str, position: u32, regions: Vec<Region>| EditList {
        uid: uid(n),
        track: a.uid.clone(),
        name: name.into(),
        position,
        beats_per_bar: 4,
        regions,
        created_at: "2026-12-17T10:00:00Z".into(),
        updated_at: "2026-12-17T10:00:00Z".into(),
    };
    let intro = vec![Region { source_beat: 0, beats: 32 }, Region { source_beat: 0, beats: 32 }, Region { source_beat: 32, beats: 192 }];
    assert_eq!(t.lib.edits_put(&edit(1, "Extended intro", 0, intro.clone())).unwrap_err().code, ErrorCode::InvalidArgument, "no grid yet");

    // Downbeat at index 2: bars start at beats 2, 6, 10, …
    t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: Some(BeatGrid { downbeat_index: 2, ..grid_120(512) }) }).unwrap();
    assert_eq!(t.lib.edits_put(&edit(1, "Extended intro", 0, intro)).unwrap_err().code, ErrorCode::InvalidArgument, "beat 0 is not a downbeat");
    let good = vec![Region { source_beat: 2, beats: 32 }, Region { source_beat: 2, beats: 32 }, Region { source_beat: 34, beats: 192 }];
    let e1 = t.lib.edits_put(&edit(1, "Extended intro", 0, good.clone())).unwrap();
    assert_schema("library-edit-list", &e1);
    assert_ref("https://mint-studio.dev/schemas/engine-command.schema.json#/$defs/editList", &e1.regions);
    assert_eq!(t.lib.edits_put(&edit(2, "Short", 0, vec![Region { source_beat: 2, beats: 6 }])).unwrap_err().code, ErrorCode::InvalidArgument, "not whole bars");
    t.lib.edits_put(&edit(2, "Short", 0, vec![Region { source_beat: 6, beats: 16 }])).unwrap();
    let list = t.lib.edits_list(&TrackArg { track: a.uid.clone() }).unwrap().edit_lists;
    assert_eq!(list.iter().map(|e| (e.name.as_str(), e.position)).collect::<Vec<_>>(), [("Short", 0), ("Extended intro", 1)]);
    assert!(t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks[0].flags.has_edits);

    // Renaming keeps created_at; deleting renumbers.
    let renamed = t.lib.edits_put(&edit(1, "Long intro", 0, good)).unwrap();
    assert_eq!(renamed.created_at, e1.created_at);
    t.lib.edits_delete(&UidArg { uid: uid(2) }).unwrap();
    let list = t.lib.edits_list(&TrackArg { track: a.uid.clone() }).unwrap().edit_lists;
    assert_eq!(list.iter().map(|e| (e.name.as_str(), e.position)).collect::<Vec<_>>(), [("Long intro", 0)]);
    t.lib.edits_delete(&UidArg { uid: uid(1) }).unwrap();
    assert!(!t.lib.tracks_get(&Uids { uids: vec![a.uid] }).unwrap().tracks[0].flags.has_edits);
}

#[test]
fn clearing_a_grid_recomputes_cue_beats_on_the_effective_grid_and_a_gridless_reset_removes_the_override() {
    let t = open();
    let mut s = source("a.flac", "Alpha", "X");
    s.duration_sec = Some(60.0);
    let a = t.lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None }).unwrap();
    let hot = cue(&uid(1), CueKind::Hot, Some(1), 1500.0);
    let mut lp = cue(&uid(2), CueKind::Loop, Some(1), 1000.0);
    lp.loop_ = Some(CueLoop { length_ms: 2000.0, length_beats: Some(4.0) });
    let mut memory = cue(&uid(3), CueKind::Memory, None, 3000.0);
    memory.loop_ = Some(CueLoop { length_ms: 1000.0, length_beats: None });
    t.lib.cues_put(&Cues { track: a.uid.clone(), cues: vec![hot, lp, memory] }).unwrap();
    let beats = |lib: &Library| -> Vec<(Option<f64>, Option<f64>)> {
        lib.cues_get(&TrackArg { track: a.uid.clone() }).unwrap().cues.iter().map(|c| (c.position_beats, c.loop_.and_then(|l| l.length_beats))).collect()
    };

    // The user's 120 BPM grid from 0.5 s.
    t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: Some(grid_120(64)) }).unwrap();
    assert_eq!(beats(&t.lib), [(Some(2.0), None), (Some(1.0), Some(4.0)), (Some(5.0), Some(2.0))]);

    // Cleared back to the analysis grid, 60 BPM from 0 s: the cues' beats follow it.
    let analysis = BeatGrid { beats: (0..60).map(f64::from).collect(), bpm: 60.0, downbeat_index: 0, beats_per_bar: Some(4) };
    t.lib.grid_clear(&GridClear { track: a.uid.clone(), beat_grid: Some(analysis) }).unwrap();
    assert_eq!(t.lib.grid_get(&TrackArg { track: a.uid.clone() }).unwrap(), None);
    assert_eq!(beats(&t.lib), [(Some(1.5), None), (Some(1.0), Some(2.0)), (Some(3.0), Some(1.0))]);
    let bad = BeatGrid { beats: vec![1.0, 0.5], bpm: 60.0, downbeat_index: 0, beats_per_bar: None };
    t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: Some(grid_120(64)) }).unwrap();
    assert_eq!(t.lib.grid_clear(&GridClear { track: a.uid.clone(), beat_grid: Some(bad) }).unwrap_err().code, ErrorCode::InvalidArgument);

    // A deck loaded gridless and reset after a tap grid: the override goes, nothing has beats,
    // and the saved loop keeps the length the engine plays it at.
    assert_eq!(t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: None }).unwrap(), None);
    assert_eq!(t.lib.grid_get(&TrackArg { track: a.uid.clone() }).unwrap(), None);
    assert_eq!(beats(&t.lib), [(None, None), (None, Some(4.0)), (None, None)]);
    assert_schema("library-cues", &t.lib.cues_get(&TrackArg { track: a.uid.clone() }).unwrap());
    assert_eq!(t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: None }).unwrap(), None, "nothing to remove");

    // A locked grid refuses the reset.
    t.lib.grid_lock(&GridLock { track: a.uid.clone(), locked: true, beat_grid: Some(grid_120(8)) }).unwrap();
    assert_eq!(t.lib.grid_save_deck(&GridSaveDeck { track: a.uid.clone(), beat_grid: None }).unwrap_err().code, ErrorCode::GridLocked);
}

#[test]
fn edit_lists_start_on_the_analysis_grids_downbeats_without_an_override() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    t.lib.tracks_set_content_hash(&SetContentHash { uid: a.uid.clone(), content_hash: hash(1) }).unwrap();
    let no_downbeat = AnalysisSummary { downbeat_index: None, ..summary(Some(120.0), None, 0.5) };
    assert_eq!(t.lib.tracks_set_analysis(&SetAnalysis { content_hash: hash(1), summary: no_downbeat }).unwrap_err().code, ErrorCode::InvalidArgument);
    t.lib.tracks_set_analysis(&SetAnalysis { content_hash: hash(1), summary: AnalysisSummary { downbeat_index: Some(1), ..summary(Some(120.0), None, 0.5) } }).unwrap();
    let track = t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!(track.analysis.as_ref().and_then(|s| s.downbeat_index), Some(1));
    assert_schema("library-track", &track);

    let edit = |source_beat: u64| EditList {
        uid: uid(1),
        track: a.uid.clone(),
        name: "Intro".into(),
        position: 0,
        beats_per_bar: 4,
        regions: vec![Region { source_beat, beats: 16 }],
        created_at: "2026-12-17T10:00:00Z".into(),
        updated_at: "2026-12-17T10:00:00Z".into(),
    };
    // Bars start at beats 1, 5, 9, …: beat 0 is a pickup.
    assert_eq!(t.lib.edits_put(&edit(0)).unwrap_err().code, ErrorCode::InvalidArgument);
    assert_eq!(t.lib.edits_put(&edit(3)).unwrap_err().code, ErrorCode::InvalidArgument);
    t.lib.edits_put(&edit(1)).unwrap();
    t.lib.edits_put(&edit(5)).unwrap();
}
