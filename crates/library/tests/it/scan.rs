//! Source scans driven page by page, the hash job with moved-file re-linking, source
//! availability, cancel and measured throughput.

use crate::support::*;
use mint_studio_library::*;
use std::time::Instant;

fn item(id: &str, token: &str, size: u64) -> ScanItem {
    let mut track = source(id, &format!("Title {id}"), "Fictional Artist");
    track.content_change_token = Some(token.into());
    ScanItem { track, file: Some(FileFacts { path: format!("/music/{id}"), size_bytes: size }) }
}

fn page(job: &str, tracks: Vec<ScanItem>, last: Option<&str>) -> ScanPage {
    ScanPage {
        job: job.into(),
        tracks,
        removed: Vec::new(),
        reset: false,
        next: last.is_none().then(|| "cursor".into()),
        watermark: last.map(str::to_owned),
        total: None,
    }
}

fn located(lib: &Library, id: &str) -> Track {
    lib.tracks_lookup(&LookupTrack::Location { plugin_id: LOCAL.into(), track_id: id.into() }).unwrap()
}

fn status(lib: &Library, id: &str) -> LocationStatus {
    located(lib, id).locations.iter().find(|l| l.track_id == id).unwrap().status
}

fn counts(c: &JobCounts) -> [u64; 5] {
    [c.seen.unwrap(), c.added.unwrap(), c.updated.unwrap(), c.unchanged.unwrap(), c.missing.unwrap()]
}

#[test]
fn full_then_incremental_scans_follow_change_tokens() {
    let t = open();
    let (_sub, events) = record(&t.lib);
    let started = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    assert_eq!(started.since, None);
    // Busy while it runs.
    assert_eq!(t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: true }).unwrap_err().code, ErrorCode::Busy);
    let p1 = t.lib.scan_page(&page(&started.job, vec![item("a.mp3", "1-100", 100), item("b.mp3", "1-200", 200)], None)).unwrap();
    assert_eq!((p1.state, counts(&p1.counts)), (JobState::Running, [2, 2, 0, 0, 0]));
    let p2 = t.lib.scan_page(&page(&started.job, vec![item("c.mp3", "1-300", 300)], Some("w1"))).unwrap();
    assert_eq!((p2.state, counts(&p2.counts)), (JobState::Done, [3, 3, 0, 0, 0]));
    assert_eq!(t.lib.scan_page(&page(&started.job, vec![], Some("w1"))).unwrap_err().code, ErrorCode::NotFound);
    let end = wait_job(&events, &started.job);
    let LibraryEvent::Job { state: JobState::Done, kind: JobKind::Scan, source: Some(src), counts: Some(c), done: 3, .. } = &end else { panic!("{end:?}") };
    assert_eq!((src.as_str(), counts(c)), (LOCAL, [3, 3, 0, 0, 0]));
    let json = serde_json::to_value(&end).unwrap();
    assert_schema("library-event", &json);

    // b gets a hash; then the source reports b changed, a unchanged, c removed.
    let b = located(&t.lib, "b.mp3");
    t.lib.tracks_set_content_hash(&SetContentHash { uid: b.uid.clone(), content_hash: hash(2) }).unwrap();
    let again = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    assert_eq!(again.since.as_deref(), Some("w1"));
    let mut last = page(&again.job, vec![item("a.mp3", "1-100", 100), item("b.mp3", "2-210", 210)], Some("w2"));
    last.removed = vec!["c.mp3".into(), "never-seen.mp3".into()];
    last.total = Some(2);
    let p = t.lib.scan_page(&last).unwrap();
    assert_eq!(counts(&p.counts), [2, 0, 1, 1, 1]);
    assert_eq!(located(&t.lib, "b.mp3").identity, Identity::Stale);
    assert_eq!(status(&t.lib, "c.mp3"), LocationStatus::Missing);
    assert_eq!(status(&t.lib, "a.mp3"), LocationStatus::Ok);
    // Scans never delete tracks.
    assert_eq!(t.lib.tracks_query(&query(10)).unwrap().total, 3);
    // c comes back in a later scan.
    let back = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    let p = t.lib.scan_page(&page(&back.job, vec![item("c.mp3", "1-300", 300)], Some("w3"))).unwrap();
    assert_eq!(counts(&p.counts), [1, 0, 1, 0, 0]);
    assert_eq!(status(&t.lib, "c.mp3"), LocationStatus::Ok);
}

#[test]
fn full_and_reset_scans_mark_unlisted_missing_but_failed_scans_mark_nothing() {
    let t = open();
    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    t.lib.scan_page(&page(&s.job, vec![item("a.mp3", "1", 1), item("b.mp3", "1", 2), item("c.mp3", "1", 3)], Some("w1"))).unwrap();

    // A failed scan that did not list b: b stays ok and the watermark stays.
    let (_sub, events) = record(&t.lib);
    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: true }).unwrap();
    assert_eq!(s.since, None);
    t.lib.scan_page(&page(&s.job, vec![item("a.mp3", "1", 1)], None)).unwrap();
    t.lib.scan_fail(&ScanFail { job: s.job.clone(), error: EventError { code: ErrorCode::SourceUnavailable, message: "the source went offline".into() } }).unwrap();
    let end = wait_job(&events, &s.job);
    assert!(matches!(&end, LibraryEvent::Job { state: JobState::Failed, error: Some(e), .. } if e.code == ErrorCode::SourceUnavailable), "{end:?}");
    assert_eq!(status(&t.lib, "b.mp3"), LocationStatus::Ok);
    assert_eq!(t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).map(|s| { t.lib.job_cancel(&JobArg { job: s.job.clone() }).unwrap(); t.lib.scan_page(&page(&s.job, vec![], Some("x"))).unwrap(); s.since }).unwrap().as_deref(), Some("w1"));

    // An incremental scan the source answers with reset: what it does not list is gone.
    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    let mut first = page(&s.job, vec![item("a.mp3", "1", 1)], None);
    first.reset = true;
    t.lib.scan_page(&first).unwrap();
    let mut second = page(&s.job, vec![item("c.mp3", "1", 3)], Some("w2"));
    assert_eq!(t.lib.scan_page(&ScanPage { reset: true, ..second.clone() }).unwrap_err().code, ErrorCode::InvalidArgument);
    second.total = Some(2);
    let p = t.lib.scan_page(&second).unwrap();
    assert_eq!(counts(&p.counts), [2, 0, 0, 2, 1]);
    assert_eq!([status(&t.lib, "a.mp3"), status(&t.lib, "b.mp3"), status(&t.lib, "c.mp3")], [LocationStatus::Ok, LocationStatus::Missing, LocationStatus::Ok]);
}

#[test]
fn cancel_stops_at_the_next_page_and_applies_nothing() {
    let t = open();
    let (_sub, events) = record(&t.lib);
    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    t.lib.scan_page(&page(&s.job, vec![item("a.mp3", "1", 1)], None)).unwrap();
    t.lib.job_cancel(&JobArg { job: s.job.clone() }).unwrap();
    let p = t.lib.scan_page(&page(&s.job, vec![item("b.mp3", "1", 2)], Some("w1"))).unwrap();
    assert_eq!(p.state, JobState::Cancelled);
    assert!(matches!(wait_job(&events, &s.job), LibraryEvent::Job { state: JobState::Cancelled, .. }));
    assert_eq!(t.lib.tracks_query(&query(10)).unwrap().total, 1);
    // Not stored: the next scan has no since.
    assert_eq!(t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap().since, None);
    // Malformed pages are refused without ending the job.
    let s2 = t.lib.scan_start(&ScanStart { plugin_id: REMOTE.into(), full: false }).unwrap();
    let both = ScanPage { next: Some("c".into()), ..page(&s2.job, vec![], Some("w")) };
    assert_eq!(t.lib.scan_page(&both).unwrap_err().code, ErrorCode::InvalidArgument);
    let neither = ScanPage { next: None, ..page(&s2.job, vec![], None) };
    assert_eq!(t.lib.scan_page(&neither).unwrap_err().code, ErrorCode::InvalidArgument);
    let big = page(&s2.job, (0..501).map(|i| item(&format!("{i}"), "1", 1)).collect(), None);
    assert_eq!(t.lib.scan_page(&big).unwrap_err().code, ErrorCode::InvalidArgument);
    assert_eq!(t.lib.scan_page(&page(&s2.job, vec![], Some("w"))).unwrap().state, JobState::Done);
    assert_eq!(t.lib.scan_start(&ScanStart { plugin_id: FILE_PLUGIN.into(), full: false }).unwrap_err().code, ErrorCode::InvalidArgument);
}

#[test]
fn a_moved_file_is_relinked_by_hash() {
    let t = open();
    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    t.lib.scan_page(&page(&s.job, vec![item("old/a.mp3", "1", 4321), item("b.mp3", "1", 999), item("c.mp3", "1", 555)], Some("w1"))).unwrap();
    let a = located(&t.lib, "old/a.mp3");
    t.lib.tracks_set_content_hash(&SetContentHash { uid: a.uid.clone(), content_hash: hash(1) }).unwrap();
    t.lib.tracks_set_analysis(&SetAnalysis { content_hash: hash(1), summary: summary(Some(124.0), None, 0.5) }).unwrap();
    t.lib.tracks_update(&TrackUpdate { uid: a.uid.clone(), rating: Some(5), ..TrackUpdate::default() }).unwrap();
    let b = located(&t.lib, "b.mp3");
    t.lib.tracks_set_content_hash(&SetContentHash { uid: b.uid.clone(), content_hash: hash(2) }).unwrap();

    // The DJ moves a.mp3 and edits b's tags; the full scan sees both.
    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: true }).unwrap();
    let p = t.lib.scan_page(&page(&s.job, vec![item("new/a.mp3", "2", 4321), item("b.mp3", "2", 1000), item("c.mp3", "1", 555)], Some("w2"))).unwrap();
    assert_eq!(counts(&p.counts), [3, 1, 1, 1, 1]);
    assert_eq!(t.lib.tracks_query(&query(10)).unwrap().total, 4);

    let (_sub, events) = record(&t.lib);
    let job = t.lib.hash_start(&HashStart::default()).unwrap().job;
    assert_eq!(t.lib.hash_start(&HashStart::default()).unwrap_err().code, ErrorCode::Busy);
    let first = t.lib.hash_next(&HashNext { job: job.clone(), limit: 1 }).unwrap();
    assert_eq!(first.items.len(), 1);
    assert_eq!((first.items[0].track_id.as_str(), first.items[0].relink), ("new/a.mp3", true));
    let moved = first.items[0].track.clone();
    let r = t.lib.hash_result(&HashResult { job: job.clone(), track: moved.clone(), content_hash: Some(hash(1)), error: None }).unwrap();
    assert_eq!(r, HashResultOut { uid: a.uid.clone(), merged_from: vec![moved.clone()], relinked: true });
    let relinked = t.lib.tracks_get(&Uids { uids: vec![a.uid.clone()] }).unwrap().tracks.remove(0);
    assert_eq!(relinked.user.rating, 5);
    assert_eq!(relinked.meta.bpm, Some(124.0));
    let locs: Vec<(&str, LocationStatus, bool)> = relinked.locations.iter().map(|l| (l.track_id.as_str(), l.status, l.primary)).collect();
    assert_eq!(locs, [("new/a.mp3", LocationStatus::Ok, true)]);
    assert_eq!(t.lib.tracks_query(&query(10)).unwrap().total, 3);

    let second = t.lib.hash_next(&HashNext { job: job.clone(), limit: 10 }).unwrap();
    let ids: Vec<(&str, bool)> = second.items.iter().map(|i| (i.track_id.as_str(), i.relink)).collect();
    assert_eq!(ids, [("b.mp3", false)]);
    assert_eq!(t.lib.hash_result(&HashResult { job: job.clone(), track: a.uid.clone(), content_hash: Some(hash(1)), error: None }).unwrap_err().code, ErrorCode::InvalidArgument);
    t.lib.hash_result(&HashResult { job: job.clone(), track: b.uid.clone(), content_hash: None, error: Some(EventError { code: ErrorCode::IoFailed, message: "unreadable".into() }) }).unwrap();
    // A failed item is not handed out again.
    let last = t.lib.hash_next(&HashNext { job: job.clone(), limit: 10 }).unwrap();
    assert_eq!((last.items.len(), last.done), (0, true));
    let end = wait_job(&events, &job);
    let LibraryEvent::Job { state: JobState::Done, kind: JobKind::Hash, counts: Some(c), .. } = &end else { panic!("{end:?}") };
    assert_eq!((c.updated, c.relinked, c.failed), (Some(0), Some(1), Some(1)));
    assert_schema("library-event", &end);
}

#[test]
fn a_source_size_without_a_path_still_relinks_a_moved_file() {
    let t = open();
    let bare = |id: &str, token: &str, size: u64| {
        let mut track = source(id, &format!("Title {id}"), "Fictional Artist");
        track.content_change_token = Some(token.into());
        track.file_size = Some(size);
        ScanItem { track, file: None }
    };
    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: false }).unwrap();
    t.lib.scan_page(&page(&s.job, vec![bare("old/a.mp3", "1-4321", 4321)], Some("w1"))).unwrap();
    let a = located(&t.lib, "old/a.mp3");
    assert!(a.locations[0].file.is_none(), "no path, no file facts reported");
    t.lib.tracks_set_content_hash(&SetContentHash { uid: a.uid.clone(), content_hash: hash(1) }).unwrap();

    let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full: true }).unwrap();
    t.lib.scan_page(&page(&s.job, vec![bare("new/a.mp3", "2-4321", 4321)], Some("w2"))).unwrap();
    let job = t.lib.hash_start(&HashStart::default()).unwrap().job;
    let next = t.lib.hash_next(&HashNext { job: job.clone(), limit: 10 }).unwrap();
    let items: Vec<(&str, Option<&str>, bool)> = next.items.iter().map(|i| (i.track_id.as_str(), i.path.as_deref(), i.relink)).collect();
    assert_eq!(items, [("new/a.mp3", None, true)]);
    let r = t.lib.hash_result(&HashResult { job, track: next.items[0].track.clone(), content_hash: Some(hash(1)), error: None }).unwrap();
    assert_eq!((r.uid.as_str(), r.relinked), (a.uid.as_str(), true));
    let ids: Vec<String> = located(&t.lib, "new/a.mp3").locations.into_iter().map(|l| l.track_id).collect();
    assert_eq!(ids, ["new/a.mp3"]);
}

#[test]
fn an_offline_source_marks_its_locations_unavailable() {
    let t = open();
    let remote = t.lib.tracks_ensure(&EnsureTrack { plugin_id: REMOTE.into(), track: source("r1", "Cloud", "Band"), file: None }).unwrap();
    let local = ensure(&t.lib, "x.mp3", "Local", "Band");
    let n = t.lib.source_availability(&SourceAvailability { plugin_id: REMOTE.into(), available: false }).unwrap();
    assert_eq!(n.updated, 1);
    let get = |uid: &str| t.lib.tracks_get(&Uids { uids: vec![uid.into()] }).unwrap().tracks.remove(0).locations[0].status;
    assert_eq!((get(&remote.uid), get(&local.uid)), (LocationStatus::Unavailable, LocationStatus::Ok));
    t.lib.source_availability(&SourceAvailability { plugin_id: REMOTE.into(), available: true }).unwrap();
    assert_eq!(get(&remote.uid), LocationStatus::Ok);
}

#[test]
fn scanning_ten_thousand_tracks_is_measured() {
    let t = open();
    let tracks: Vec<ScanItem> = (0..10_000).map(|i| item(&format!("dir{}/track-{i:05}.mp3", i % 50), &format!("{i}-1"), 1_000_000 + i)).collect();
    let run = |full: bool| {
        let s = t.lib.scan_start(&ScanStart { plugin_id: LOCAL.into(), full }).unwrap();
        let started = Instant::now();
        let pages: Vec<&[ScanItem]> = tracks.chunks(500).collect();
        let mut last = None;
        for (n, chunk) in pages.iter().enumerate() {
            let watermark = (n + 1 == pages.len()).then_some("w");
            last = Some(t.lib.scan_page(&page(&s.job, chunk.to_vec(), watermark)).unwrap());
        }
        (started.elapsed(), last.unwrap())
    };
    let (first, p) = run(false);
    assert_eq!(counts(&p.counts), [10_000, 10_000, 0, 0, 0]);
    let (again, p) = run(true);
    assert_eq!(counts(&p.counts), [10_000, 0, 0, 10_000, 0]);
    println!("scan of 10 000 tracks: first {:.0} ms, unchanged re-scan {:.0} ms", first.as_secs_f64() * 1000.0, again.as_secs_f64() * 1000.0);
    assert!(first.as_secs() < 60 && again.as_secs() < 30);
}
