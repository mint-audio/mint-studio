//! Opening, migrations, backups, corruption recovery, read-only handles, transactions and events.

use crate::support::*;
use mint_studio_library::*;
use std::time::{Duration, Instant};

fn backups(dir: &tempfile::TempDir) -> Vec<String> {
    let mut names: Vec<String> =
        std::fs::read_dir(dir.path().join("library/backups")).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

fn reopen(db: &std::path::Path, read_only: bool) -> Result<Library> {
    Library::open(&OpenOptions { path: db.to_path_buf(), read_only })
}

#[test]
fn a_new_library_has_its_layout_journal_and_default_tag_categories() {
    let t = open();
    let base = t.dir.path().join("library");
    for dir in ["clips", "clips/.incoming", "backups", "reports"] {
        assert!(base.join(dir).is_dir(), "{dir} missing");
    }
    let conn = rusqlite::Connection::open(&t.db).unwrap();
    let mode: String = conn.query_row("PRAGMA journal_mode", [], |r| r.get(0)).unwrap();
    assert_eq!(mode, "wal");
    let version: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version, 3);
    let catalog = t.lib.tags_catalog().unwrap();
    let names: Vec<&str> = catalog.categories.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["Genre", "Components", "Situation"]);
    assert!(catalog.categories.iter().all(|c| c.tags.is_empty()));
    assert_schema("library-tags", &catalog);
    // A brand-new library has nothing to back up.
    assert!(backups(&t.dir).is_empty());
}

#[test]
fn reopening_takes_a_daily_backup_and_cleans_incoming_captures() {
    let t = open();
    ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    let stray = t.dir.path().join("library/clips/.incoming/01JF8Z3K7Q0000000000000999.wav");
    std::fs::write(&stray, b"partial").unwrap();
    let an_hour_ago = std::time::SystemTime::now() - Duration::from_secs(3700);
    std::fs::File::options().write(true).open(&stray).unwrap().set_modified(an_hour_ago).unwrap();
    // A capture another process is writing right now.
    let live = t.dir.path().join("library/clips/.incoming/01JF8Z3K7Q0000000000000998.wav");
    std::fs::write(&live, b"recording").unwrap();
    drop(t.lib);
    let lib = reopen(&t.db, false).unwrap();
    let names = backups(&t.dir);
    assert_eq!(names.len(), 1, "{names:?}");
    assert!(names[0].starts_with("library-2") && names[0].ends_with(".db"));
    assert!(!stray.exists());
    assert_eq!(std::fs::read(&live).unwrap(), b"recording");
    // A second open within 24 h takes no second backup.
    drop(lib);
    let lib = reopen(&t.db, false).unwrap();
    assert_eq!(backups(&t.dir).len(), 1);
    drop(lib);
}

#[test]
fn a_version_1_library_is_backed_up_and_migrated_keeping_its_tracks() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    drop(t.lib);
    {
        // The file as schema 1 left it.
        let conn = rusqlite::Connection::open(&t.db).unwrap();
        conn.execute_batch("ALTER TABLE tracks DROP COLUMN artwork_embedded; ALTER TABLE tracks DROP COLUMN key_confidence; PRAGMA user_version = 1;").unwrap();
    }
    let lib = reopen(&t.db, false).unwrap();
    assert!(backups(&t.dir).iter().any(|n| n.starts_with("library-pre-migration-v1-")), "{:?}", backups(&t.dir));
    let version: u32 = rusqlite::Connection::open(&t.db).unwrap().query_row("PRAGMA user_version", [], |r| r.get(0)).unwrap();
    assert_eq!(version, 3);
    let kept = lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!((kept.meta.title.as_str(), kept.meta.artwork_embedded), ("Alpha", false));
    let mut s = source("a.flac", "Alpha", "Fictional Artist");
    s.artwork_embedded = Some(true);
    assert!(lib.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: s, file: None }).unwrap().meta.artwork_embedded);
}

#[test]
fn a_newer_schema_is_refused_and_left_untouched() {
    let t = open();
    drop(t.lib);
    {
        let conn = rusqlite::Connection::open(&t.db).unwrap();
        conn.pragma_update(None, "user_version", 99).unwrap();
    }
    let before = std::fs::read(&t.db).unwrap();
    for read_only in [false, true] {
        let e = reopen(&t.db, read_only).err().unwrap();
        assert_eq!(e.code, ErrorCode::SchemaTooNew);
    }
    assert_eq!(std::fs::read(&t.db).unwrap(), before);
}

#[test]
fn a_newer_rollback_journal_schema_is_refused_before_anything_changes() {
    let t = open();
    let capture = t.dir.path().join("library/clips/.incoming/01JF8Z3K7Q0000000000000997.wav");
    std::fs::write(&capture, b"capture").unwrap();
    std::fs::File::options().write(true).open(&capture).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(7200)).unwrap();
    drop(t.lib);
    {
        let conn = rusqlite::Connection::open(&t.db).unwrap();
        let mode: String = conn.query_row("PRAGMA journal_mode = DELETE", [], |r| r.get(0)).unwrap();
        assert_eq!(mode, "delete");
        conn.pragma_update(None, "user_version", 99).unwrap();
    }
    let before = std::fs::read(&t.db).unwrap();
    assert_eq!(&before[18..20], [1, 1], "a rollback-journal file");
    for read_only in [false, true] {
        assert_eq!(reopen(&t.db, read_only).err().unwrap().code, ErrorCode::SchemaTooNew);
    }
    assert_eq!(std::fs::read(&t.db).unwrap(), before);
    assert!(!t.dir.path().join("library/library.db-wal").exists());
    assert_eq!(std::fs::read(&capture).unwrap(), b"capture", "even a stale capture is left alone");
}

#[test]
fn a_write_adding_a_thousand_tracks_commits_its_statistics_and_announces_itself() {
    let t = open();
    let (_sub, events) = record(&t.lib);
    t.lib
        .transaction(|tx| {
            for i in 0..1000 {
                tx.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: source(&format!("bulk/{i:04}.flac"), &format!("Bulk {i}"), "Fictional Artist"), file: None })?;
            }
            Ok(())
        })
        .unwrap();
    let changed: Vec<u64> = events.lock().unwrap().iter().filter_map(|e| match e { LibraryEvent::Changed { revision, .. } => Some(*revision), _ => None }).collect();
    assert_eq!(changed.len(), 1, "the committed write is announced");
    let conn = rusqlite::Connection::open(&t.db).unwrap();
    let stats: i64 = conn.query_row("SELECT count(*) FROM sqlite_stat1 WHERE tbl = 'tracks'", [], |r| r.get(0)).unwrap();
    assert!(stats > 0, "statistics were refreshed in the same commit");
}

#[test]
fn a_corrupt_file_is_moved_aside_and_the_newest_good_backup_restored() {
    let t = open();
    let a = ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    drop(t.lib);
    // Reopen: the daily backup now holds track A.
    let lib = reopen(&t.db, false).unwrap();
    ensure(&lib, "b.flac", "Beta", "Fictional Artist");
    drop(lib);
    // Wreck the database header.
    let mut bytes = std::fs::read(&t.db).unwrap();
    bytes[..16].copy_from_slice(b"not a database!!");
    std::fs::write(&t.db, &bytes).unwrap();
    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{side}", t.db.display()));
    }

    let lib = reopen(&t.db, false).unwrap();
    let (_sub, events) = record(&lib);
    let events = events.lock().unwrap().clone();
    assert_eq!(events.len(), 1, "{events:?}");
    match &events[0] {
        LibraryEvent::Recovered { corrupt_copy, restored_from: Some(r) } => {
            assert!(t.dir.path().join("library").join(corrupt_copy).exists());
            assert!(r.file.starts_with("library-"));
            assert_schema("library-event", &events[0]);
        }
        other => panic!("{other:?}"),
    }
    let page = lib.tracks_query(&query(10)).unwrap();
    let titles: Vec<&str> = page.tracks.iter().map(|t| t.meta.title.as_str()).collect();
    assert_eq!(titles, ["Alpha"], "the backup predates Beta");
    assert_eq!(page.tracks[0].uid, a.uid);
}

#[test]
fn corruption_without_a_good_backup_starts_empty_and_keeps_clip_files() {
    let t = open();
    ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    drop(t.lib);
    let clip = t.dir.path().join("library/clips/01JF8Z3K7Q0000000000000777.wav");
    let spec = hound::WavSpec { channels: 2, sample_rate: 48000, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(&clip, spec).unwrap();
    // One second of a 220 Hz tone: two beats at the 120 BPM assumed for re-registered clips.
    for i in 0..48000 {
        let s = ((i as f32 / 48000.0 * 220.0 * std::f32::consts::TAU).sin() * 9000.0) as i16;
        w.write_sample(s).unwrap();
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
    std::fs::write(&t.db, b"garbage garbage garbage garbage garbage").unwrap();
    for side in ["-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{side}", t.db.display()));
    }

    let lib = reopen(&t.db, false).unwrap();
    let (_sub, events) = record(&lib);
    assert!(matches!(&events.lock().unwrap()[0], LibraryEvent::Recovered { restored_from: None, .. }));
    assert_eq!(lib.tracks_query(&query(10)).unwrap().total, 0);
    let clips = lib.clips_list().unwrap().clips;
    assert_eq!(clips.len(), 1);
    let c = &clips[0];
    assert_eq!((c.uid.as_str(), c.origin, c.frames, c.sample_rate, c.channels), ("01JF8Z3K7Q0000000000000777", ClipOrigin::Imported, 48000, 48000, 2));
    assert!(clip.exists());
    assert_schema("library-clip", c);

    // The file carries no tempo: it stays unknown, and the engine cannot get the clip, until
    // the DJ sets one; the length in beats then follows from the audio (1 s at 120 BPM).
    assert_eq!((c.bpm, c.beats), (None, None));
    assert_eq!(lib.clip_ref(c).unwrap_err().code, ErrorCode::InvalidArgument);
    let gain_only = lib.clips_update(&ClipUpdate { uid: c.uid.clone(), gain_db: Some(-3.0), ..ClipUpdate::default() }).unwrap();
    assert_eq!((gain_only.bpm, gain_only.beats), (None, None));
    let timed = lib.clips_update(&ClipUpdate { uid: c.uid.clone(), bpm: Some(120.0), ..ClipUpdate::default() }).unwrap();
    assert_eq!((timed.bpm, timed.beats), (Some(120.0), Some(2.0)));
    assert_schema("library-clip", &timed);
    assert_eq!(lib.clip_ref(&timed).unwrap().beats, 2.0);
}

#[test]
fn read_only_handles_refuse_writes_and_see_other_writers() {
    let t = open();
    ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    let ro = reopen(&t.db, true).unwrap();
    assert_eq!(ro.tracks_query(&query(10)).unwrap().total, 1);
    let e = ro.crates_create(&CrateCreate { parent: None, kind: NodeKind::Crate, name: "x".into(), position: None, smart: None }).unwrap_err();
    assert_eq!(e.code, ErrorCode::ReadOnly);
    let e = ro.transaction(|tx| tx.history_end_session()).unwrap_err();
    assert_eq!(e.code, ErrorCode::ReadOnly);
    let missing = Library::open(&OpenOptions { path: t.dir.path().join("nowhere/library.db"), read_only: true }).err().unwrap();
    assert_eq!(missing.code, ErrorCode::NotFound);

    // Another handle's write reaches the read-only handle as an external change.
    let (_sub, events) = record(&ro);
    std::thread::sleep(Duration::from_millis(300));
    let other = reopen(&t.db, false).unwrap();
    ensure(&other, "b.flac", "Beta", "Fictional Artist");
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let seen = events.lock().unwrap().iter().any(|e| matches!(e, LibraryEvent::Changed { external: true, tracks: None, .. }));
        if seen {
            break;
        }
        assert!(Instant::now() < deadline, "no external change event: {:?}", events.lock().unwrap());
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_schema("library-event", &events.lock().unwrap()[0]);
    assert_eq!(ro.tracks_query(&query(10)).unwrap().total, 2);
}

#[test]
fn local_writes_emit_one_change_with_the_revision_and_no_external_echo() {
    let t = open();
    let (_sub, events) = record(&t.lib);
    let a = ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    std::thread::sleep(Duration::from_millis(700));
    let events = events.lock().unwrap().clone();
    assert_eq!(events.len(), 1, "{events:?}");
    match &events[0] {
        LibraryEvent::Changed { revision, external: false, tracks: Some(tracks), .. } => {
            assert_eq!(*revision, 1);
            assert_eq!(tracks.added, [a.uid.clone()]);
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(t.lib.crates_tree().unwrap().revision, 1);
}

#[test]
fn transactions_commit_once_roll_back_on_error_and_nest_as_savepoints() {
    let t = open();
    let (_sub, events) = record(&t.lib);
    let crate_input = |name: &str| CrateCreate { parent: None, kind: NodeKind::Crate, name: name.into(), position: None, smart: None };

    let (a, b) = t
        .lib
        .transaction(|tx| {
            let a = tx.tracks_ensure(&EnsureTrack { plugin_id: LOCAL.into(), track: source("a.flac", "Alpha", "X"), file: None })?;
            let c = tx.crates_create(&crate_input("Gig"))?;
            tx.crates_add(&CratesAdd { crate_: c.uid.clone(), tracks: vec![a.uid.clone()], position: None })?;
            // The inner failure rolls back only the inner calls.
            let inner = tx.transaction(|tx| {
                tx.crates_create(&crate_input("Doomed"))?;
                tx.crates_create(&crate_input("gig"))
            });
            assert_eq!(inner.unwrap_err().code, ErrorCode::DuplicateName);
            // Calling the library itself from inside its transaction fails fast.
            assert_eq!(t.lib.crates_tree().unwrap_err().code, ErrorCode::Busy);
            Ok((a, c))
        })
        .unwrap();
    let tree = t.lib.crates_tree().unwrap();
    assert_eq!(tree.nodes.iter().map(|n| n.name.as_str()).collect::<Vec<_>>(), ["Gig"]);
    assert_eq!(tree.nodes[0].count, 1);
    {
        let events = events.lock().unwrap();
        assert_eq!(events.len(), 1);
        match &events[0] {
            LibraryEvent::Changed { revision: 1, tracks: Some(tracks), areas: Some(areas), .. } => {
                assert_eq!(tracks.added, [a.uid.clone()]);
                assert_eq!(areas, &[Area::Crates]);
            }
            other => panic!("{other:?}"),
        }
    }

    // An error rolls the whole transaction back and emits nothing.
    let e = t
        .lib
        .transaction(|tx| {
            tx.crates_delete(&UidArg { uid: b.uid.clone() })?;
            tx.tracks_get(&Uids { uids: vec!["x".repeat(26); 501] })
        })
        .unwrap_err();
    assert_eq!(e.code, ErrorCode::InvalidArgument);
    assert_eq!(t.lib.crates_tree().unwrap().nodes.len(), 1);
    assert_eq!(events.lock().unwrap().len(), 1);

    // A panic rolls back too.
    let lib = t.lib.clone();
    let uid = b.uid.clone();
    let panicked = std::thread::spawn(move || {
        let _ = lib.transaction::<()>(|tx| {
            tx.crates_delete(&UidArg { uid: uid.clone() })?;
            panic!("boom")
        });
    })
    .join();
    assert!(panicked.is_err());
    assert_eq!(t.lib.crates_tree().unwrap().nodes.len(), 1);
}

#[test]
fn a_writer_waiting_on_another_process_lock_fails_busy_after_five_seconds() {
    let t = open();
    let conn = rusqlite::Connection::open(&t.db).unwrap();
    conn.execute_batch("BEGIN IMMEDIATE").unwrap();
    let started = Instant::now();
    let e = t.lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Folder, name: "x".into(), position: None, smart: None }).unwrap_err();
    let waited = started.elapsed();
    assert_eq!(e.code, ErrorCode::Busy);
    assert!(waited >= Duration::from_millis(4900) && waited < Duration::from_secs(8), "waited {waited:?}");
    conn.execute_batch("ROLLBACK").unwrap();
    assert!(t.lib.crates_create(&CrateCreate { parent: None, kind: NodeKind::Folder, name: "x".into(), position: None, smart: None }).is_ok());
}

#[test]
fn corruption_found_while_open_is_recovered_and_the_call_answered_from_the_backup() {
    let t = open();
    ensure(&t.lib, "a.flac", "Alpha", "Fictional Artist");
    drop(t.lib);
    let lib = reopen(&t.db, false).unwrap();
    // Checkpoint so the file holds everything, then wreck every page while the handle is open.
    {
        let conn = rusqlite::Connection::open(&t.db).unwrap();
        conn.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)").unwrap();
    }
    let len = std::fs::metadata(&t.db).unwrap().len() as usize;
    std::fs::write(&t.db, vec![0x5a; len]).unwrap();
    let (_sub, events) = record(&lib);
    let page = lib.tracks_query(&query(10)).unwrap();
    assert_eq!(page.total, 1);
    let events = events.lock().unwrap();
    assert!(matches!(events.last(), Some(LibraryEvent::Recovered { restored_from: Some(_), .. })), "{events:?}");
}
