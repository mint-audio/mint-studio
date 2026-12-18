//! A 50 MB rekordbox XML file is imported streaming: memory stays far below the file size.
//! Its own test binary, so nothing else runs in the process while peak memory is measured.

use mint_studio_library::*;
use std::io::{BufWriter, Write};
use std::sync::{Arc, Mutex};

/// Peak resident memory of this process (Linux `VmHWM`), in bytes.
fn peak_rss() -> Option<u64> {
    let status = std::fs::read_to_string("/proc/self/status").ok()?;
    let line = status.lines().find(|l| l.starts_with("VmHWM:"))?;
    let kb: u64 = line.split_whitespace().nth(1)?.parse().ok()?;
    Some(kb * 1024)
}

#[test]
fn a_50_mb_file_is_streamed() {
    let dir = tempfile::tempdir().unwrap();
    let lib = Library::open(&OpenOptions { path: dir.path().join("library").join("library.db"), read_only: false }).unwrap();
    let xml = dir.path().join("big.xml");
    const TRACKS: usize = 2000;
    const PLAYLISTS: usize = 50;
    const ENTRIES: usize = 56_000;
    {
        let mut out = BufWriter::new(std::fs::File::create(&xml).unwrap());
        writeln!(out, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<DJ_PLAYLISTS Version=\"1.0.0\">\n<COLLECTION Entries=\"{TRACKS}\">").unwrap();
        for i in 1..=TRACKS {
            writeln!(
                out,
                "<TRACK TrackID=\"{i}\" Name=\"Generated {i}\" Artist=\"Fictional Artist {}\" Location=\"file://localhost/nowhere/gen-{i}.mp3\" Rating=\"102\"><TEMPO Inizio=\"0.100\" Bpm=\"124.00\" Metro=\"4/4\" Battito=\"1\"/><POSITION_MARK Name=\"A\" Type=\"0\" Start=\"0.100\" Num=\"0\"/></TRACK>",
                i % 37
            )
            .unwrap();
        }
        writeln!(out, "</COLLECTION>\n<PLAYLISTS><NODE Type=\"0\" Name=\"ROOT\">").unwrap();
        for p in 0..PLAYLISTS {
            writeln!(out, "<NODE Type=\"1\" Name=\"Playlist {p}\" KeyType=\"0\" Entries=\"{ENTRIES}\">").unwrap();
            for e in 0..ENTRIES {
                writeln!(out, "<TRACK Key=\"{}\"/>", (e * 7 + p) % TRACKS + 1).unwrap();
            }
            writeln!(out, "</NODE>").unwrap();
        }
        writeln!(out, "</NODE></PLAYLISTS>\n</DJ_PLAYLISTS>").unwrap();
    }
    let size = std::fs::metadata(&xml).unwrap().len();
    assert!(size >= 50 << 20, "the file is only {size} bytes");

    let events = Arc::new(Mutex::new(Vec::new()));
    let sink = events.clone();
    let _sub = lib.subscribe(move |e| sink.lock().unwrap().push(e.clone()));
    let before = peak_rss();
    let started = std::time::Instant::now();
    let input = RekordboxImport { path: xml.to_string_lossy().into_owned(), on_conflict: OnConflict::Merge, path_map: None, offset_ms: None, grids: GridsMode::Import, into_folder: None };
    let job = lib.rekordbox_import(&input).unwrap().job;
    let report = loop {
        let done = events.lock().unwrap().iter().find_map(|e| match e {
            LibraryEvent::Job { job: j, state, report, error, .. } if *j == job && *state != JobState::Running => Some((*state, report.clone(), error.clone())),
            _ => None,
        });
        if let Some((state, report, error)) = done {
            assert_eq!(state, JobState::Done, "{error:?}");
            break report.unwrap();
        }
        assert!(started.elapsed().as_secs() < 300, "the import did not finish");
        std::thread::sleep(std::time::Duration::from_millis(20));
    };
    let elapsed = started.elapsed();
    let report: RekordboxReport = serde_json::from_str(&std::fs::read_to_string(report).unwrap()).unwrap();
    assert_eq!(report.counts.tracks_created, TRACKS as u64);
    assert_eq!(report.counts.playlists, PLAYLISTS as u64);
    // Duplicates in a playlist keep the first: every playlist holds each track once.
    assert_eq!(report.counts.playlist_entries, (PLAYLISTS * TRACKS) as u64);
    let tree = lib.crates_tree().unwrap();
    assert!(tree.nodes.iter().filter(|n| n.kind == NodeKind::Crate).all(|n| n.count == TRACKS as u64));
    if let (Some(before), Some(after)) = (before, peak_rss()) {
        let grown = after.saturating_sub(before);
        println!("50 MB import: {} bytes, {:.1} s, peak memory grew {:.1} MiB", size, elapsed.as_secs_f64(), grown as f64 / (1 << 20) as f64);
        // Holding the file would take its 52 MiB alone; what grows is SQLite's page cache (up to
        // 31 MiB per connection) and the id maps.
        assert!(grown < 40 << 20 && grown < size * 3 / 4, "peak memory grew {grown} bytes while importing a {size}-byte file");
    }
}
