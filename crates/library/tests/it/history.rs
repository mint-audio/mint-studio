//! History sessions and plays.

use crate::support::*;
use mint_studio_library::*;

fn play(track: &str, deck: u8, at: &str, ms: u64, ended: bool) -> RecordPlay {
    RecordPlay { track: track.into(), deck, started_at: at.into(), played_ms: ms, ended, reached_end: false, edit_list: None }
}

#[test]
fn counted_plays_open_sessions_raise_play_counts_and_a_two_hour_gap_starts_a_new_session() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    let b = ensure(&t.lib, "b.flac", "Beta", "X");

    // A short preview is stored without a session and counts nothing.
    let r = t.lib.history_record_play(&play(&b.uid, 2, "2026-12-12T21:55:00Z", 12_000, true)).unwrap();
    assert!(!r.counted);
    assert!(t.lib.history_sessions(&SessionsQuery { limit: 10, before: None }).unwrap().sessions.is_empty());

    // A play reported at stop (20 s) and again at eject (5 min) is one play, counted once.
    let first = t.lib.history_record_play(&play(&a.uid, 1, "2026-12-12T22:00:00Z", 20_000, false)).unwrap();
    assert!(!first.counted);
    let again = t.lib.history_record_play(&play(&a.uid, 1, "2026-12-12T22:00:00Z", 300_000, true)).unwrap();
    assert_eq!(again.play, first.play);
    assert!(again.counted);
    assert_eq!(t.lib.history_record_play(&play(&a.uid, 1, "2026-12-12T22:00:00Z", 310_000, true)).unwrap_err().code, ErrorCode::InvalidArgument);
    let short = t.lib.history_record_play(&play(&b.uid, 2, "2026-12-12T22:06:00Z", 12_000, true)).unwrap();
    assert!(!short.counted);
    t.lib.history_record_play(&play(&b.uid, 2, "2026-12-12T22:10:00Z", 240_000, true)).unwrap();

    let a_now = t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!(a_now.stats.play_count, 1);
    assert_eq!(a_now.stats.last_played_at.as_deref(), Some("2026-12-12T22:00:00Z"));

    // More than 2 h after the last play ended: a new session.
    t.lib.history_record_play(&play(&a.uid, 1, "2026-12-13T02:00:00Z", 60_000, true)).unwrap();
    let sessions = t.lib.history_sessions(&SessionsQuery { limit: 10, before: None }).unwrap().sessions;
    assert_eq!(sessions.len(), 2);
    assert_eq!((sessions[0].started_at.as_str(), sessions[0].plays, sessions[0].ended_at.is_none()), ("2026-12-13T02:00:00Z", 1, true));
    assert_eq!((sessions[1].started_at.as_str(), sessions[1].plays), ("2026-12-12T22:00:00Z", 2));
    assert_eq!(sessions[1].ended_at.as_deref(), Some("2026-12-12T22:14:00Z"), "closed at the end of its last play");
    let older = t.lib.history_get(&UidArg { uid: sessions[1].uid.clone() }).unwrap();
    assert_schema("library-history", &older);
    assert_eq!(older.plays.len(), 3, "uncounted plays inside a session are kept");
    assert_eq!(older.plays.iter().filter(|p| p.counted).count(), 2);
    let paged = t.lib.history_sessions(&SessionsQuery { limit: 10, before: Some(sessions[0].uid.clone()) }).unwrap().sessions;
    assert_eq!(paged.len(), 1);

    // The history scope lists the session's counted tracks in play order.
    let page = t.lib.tracks_query(&Query { scope: Some(Scope::HistorySession { history_session: sessions[1].uid.clone() }), ..query(10) }).unwrap();
    assert_eq!(page.tracks.iter().map(|t| t.meta.title.as_str()).collect::<Vec<_>>(), ["Alpha", "Beta"]);

    t.lib.history_end_session().unwrap();
    assert!(t.lib.history_sessions(&SessionsQuery { limit: 1, before: None }).unwrap().sessions[0].ended_at.is_some());
    t.lib.history_rename(&HistoryRename { uid: sessions[1].uid.clone(), name: "Harbour Club".into() }).unwrap();
    assert_eq!(t.lib.history_get(&UidArg { uid: sessions[1].uid.clone() }).unwrap().name, "Harbour Club");
    t.lib.history_delete(&UidArg { uid: sessions[1].uid.clone() }).unwrap();
    assert_eq!(t.lib.history_get(&UidArg { uid: sessions[1].uid.clone() }).unwrap_err().code, ErrorCode::NotFound);
    assert_eq!(t.lib.history_record_play(&play(&a.uid, 5, "2026-12-13T03:00:00Z", 1, false)).unwrap_err().code, ErrorCode::InvalidArgument);
}

#[test]
fn the_first_counted_play_after_app_start_opens_a_new_session() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    t.lib.history_record_play(&play(&a.uid, 1, "2026-12-12T22:00:00Z", 60_000, true)).unwrap();
    drop(t.lib);
    // The app quit without ending the session; ten minutes later it starts again.
    let lib = Library::open(&OpenOptions { path: t.dir.path().join("library/library.db"), read_only: false }).unwrap();
    lib.history_record_play(&play(&a.uid, 1, "2026-12-12T22:11:00Z", 60_000, true)).unwrap();
    let sessions = lib.history_sessions(&SessionsQuery { limit: 10, before: None }).unwrap().sessions;
    assert_eq!(sessions.len(), 2);
    assert!(sessions[1].ended_at.is_some());
}

#[test]
fn a_play_that_reached_the_track_end_counts_however_short() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "X");
    let short = RecordPlay { reached_end: true, ..play(&a.uid, 1, "2026-12-12T22:00:00Z", 12_000, true) };
    assert!(t.lib.history_record_play(&short).unwrap().counted);
    assert_eq!(t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks[0].stats.play_count, 1);
}
