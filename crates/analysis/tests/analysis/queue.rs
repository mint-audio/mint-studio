//! The analysis queue: priorities and suspension, joins, cancel, shutdown, decode-once hand-off and its events.
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_analysis::types::{FallbackPart, ModelRef, Source};
use mint_studio_analysis::{AnalysisEvent, Analyzer, ErrorCode, Input, Job, Model, ModelSet, Options, Priority, Queue};
use mint_studio_stems::audio::DecodedTrack;

use crate::support::*;

/// An event and when it arrived.
type Seen = (Instant, AnalysisEvent);

/// Events until every one of `jobs` has its terminal event, each checked against the schema.
fn until_done(events: &Receiver<AnalysisEvent>, jobs: &[&str]) -> Vec<Seen> {
    let validator = validator("analysis-event");
    let mut seen = Vec::new();
    let mut open: Vec<&str> = jobs.to_vec();
    while !open.is_empty() {
        let event = events.recv_timeout(Duration::from_secs(60)).expect("an event within a minute");
        let value = serde_json::to_value(&event).unwrap();
        assert!(validator.is_valid(&value), "{value}");
        let round: AnalysisEvent = serde_json::from_value(value).unwrap();
        assert_eq!(round, event);
        if event.is_terminal() {
            open.retain(|j| *j != event.job_id());
        }
        seen.push((Instant::now(), event));
    }
    seen
}

fn of<'a>(seen: &'a [Seen], job: &str) -> Vec<&'a AnalysisEvent> {
    seen.iter().map(|s| &s.1).filter(|e| e.job_id() == job).collect()
}

/// Index of the first event matching.
fn at(seen: &[Seen], job: &str, pick: impl Fn(&AnalysisEvent) -> bool) -> usize {
    seen.iter().position(|(_, e)| e.job_id() == job && pick(e)).unwrap_or_else(|| panic!("no such event of {job}"))
}

fn started(e: &AnalysisEvent) -> bool {
    matches!(e, AnalysisEvent::Started { .. })
}

fn done(e: &AnalysisEvent) -> bool {
    matches!(e, AnalysisEvent::Done { .. })
}

fn job(id: &str, track: &Arc<DecodedTrack>, priority: Priority) -> Job {
    Job { job_id: id.into(), input: Input::Decoded(track.clone()), priority, options: Options::default(), on_decoded: None }
}

/// A queue whose beats network takes `delay` per chunk, so jobs last long enough to be overtaken.
fn slow_queue(workers: usize, delay: Duration) -> (tempfile::TempDir, Queue, Arc<OracleNet>) {
    let dir = tempfile::tempdir().unwrap();
    let net = Arc::new(OracleNet::deaf(delay));
    let analyzer = Arc::new(Analyzer::new(dir.path(), oracle_models(net.clone(), Arc::default())));
    (dir, Queue::start(analyzer, workers), net)
}

fn track(bpm: f64, seconds: f64) -> Arc<DecodedTrack> {
    decoded(drums(bpm, seconds, 0.3, RATE).0, RATE)
}

#[test]
fn a_job_reports_started_progress_waveform_and_done_and_a_cache_hit_is_instant() {
    let (_dir, queue, _) = slow_queue(2, Duration::ZERO);
    let events = queue.events();
    let one = track(120.0, 12.0);
    queue.submit(job("first", &one, Priority::Batch)).unwrap();
    let seen = until_done(&events, &["first"]);
    let first = of(&seen, "first");
    assert_eq!(first[0], &AnalysisEvent::Started { job_id: "first".into(), priority: Priority::Batch });
    let waveform = at(&seen, "first", |e| matches!(e, AnalysisEvent::Waveform { .. }));
    let fractions: Vec<f32> = first.iter().filter_map(|e| if let AnalysisEvent::Progress { fraction, .. } = e { Some(*fraction) } else { None }).collect();
    assert!(!fractions.is_empty() && fractions.windows(2).all(|w| w[1] > w[0]), "{fractions:?}");
    let progress: Vec<Instant> = seen.iter().filter(|(_, e)| matches!(e, AnalysisEvent::Progress { .. })).map(|s| s.0).collect();
    let span = progress.last().unwrap().duration_since(progress[0]).as_secs_f64();
    assert!(progress.len() as f64 <= 1.0 + span * 10.0 + 1.0, "{} progress events in {span:.2} s", progress.len());
    match first.last().unwrap() {
        AnalysisEvent::Done { track_hash, cached: false, seconds, fallback_from, .. } => {
            assert_eq!(track_hash, &one.track_hash);
            assert!(*seconds > 0.0 && fallback_from.is_empty());
        }
        other => panic!("{other:?}"),
    }
    assert!(waveform < seen.len() - 1);

    queue.submit(job("again", &one, Priority::Deck)).unwrap();
    let seen = until_done(&events, &["again"]);
    let again = of(&seen, "again");
    assert_eq!(again.len(), 2, "{again:?}");
    assert!(matches!(again[1], AnalysisEvent::Done { cached: true, .. }));
}

#[test]
fn a_deck_job_suspends_the_running_batch_job_which_resumes_before_queued_batch_work() {
    let (_dir, queue, _) = slow_queue(1, Duration::from_millis(400));
    let events = queue.events();
    let (a, b, c) = (track(110.0, 20.0), track(115.0, 20.0), track(125.0, 10.0));
    queue.submit(job("a", &a, Priority::Batch)).unwrap();
    // Once `a` is in its grid stage, a batch job and a deck load arrive.
    let mut seen: Vec<Seen> = Vec::new();
    loop {
        let event = events.recv_timeout(Duration::from_secs(60)).unwrap();
        let in_grid = matches!(&event, AnalysisEvent::Progress { stage: mint_studio_analysis::Stage::Grid, .. });
        seen.push((Instant::now(), event));
        if in_grid {
            break;
        }
    }
    queue.submit(job("b", &b, Priority::Batch)).unwrap();
    queue.submit(job("c", &c, Priority::Deck)).unwrap();
    seen.extend(until_done(&events, &["a", "b", "c"]));
    let order = [at(&seen, "a", started), at(&seen, "c", started), at(&seen, "c", done), at(&seen, "a", done), at(&seen, "b", started), at(&seen, "b", done)];
    assert!(order.windows(2).all(|w| w[0] < w[1]), "{:#?}", seen.iter().map(|s| &s.1).collect::<Vec<_>>());
    assert_eq!(of(&seen, "c")[0], &AnalysisEvent::Started { job_id: "c".into(), priority: Priority::Deck });
    // `a`'s seconds leave out the time it was suspended for `c`.
    let seconds = |job: &str| match of(&seen, job).last().unwrap() {
        AnalysisEvent::Done { seconds, .. } => *seconds,
        other => panic!("{other:?}"),
    };
    let wall = seen[at(&seen, "a", done)].0.duration_since(seen[at(&seen, "a", started)].0).as_secs_f64();
    assert!(seconds("a") < wall - 0.8 * seconds("c"), "a {} s of {wall} s wall, c {} s", seconds("a"), seconds("c"));
}

#[test]
fn jobs_of_the_same_track_join_and_each_gets_its_own_events() {
    let (_dir, queue, net) = slow_queue(1, Duration::from_millis(200));
    let events = queue.events();
    let (busy, shared) = (track(100.0, 10.0), track(140.0, 10.0));
    queue.submit(job("busy", &busy, Priority::Batch)).unwrap();
    queue.submit(job("batch", &shared, Priority::Batch)).unwrap();
    queue.submit(job("deck", &shared, Priority::Deck)).unwrap();
    assert_eq!(queue.submit(job("deck", &shared, Priority::Deck)).unwrap_err().code, ErrorCode::InvalidInput);
    let seen = until_done(&events, &["busy", "batch", "deck"]);
    // One analysis of the shared track, at the higher priority, reported to both jobs.
    assert_eq!(net.calls.load(Ordering::SeqCst), 2);
    for job in ["batch", "deck"] {
        let mine = of(&seen, job);
        assert_eq!(mine[0], &AnalysisEvent::Started { job_id: job.into(), priority: Priority::Deck });
        assert!(matches!(mine.last().unwrap(), AnalysisEvent::Done { cached: false, track_hash, .. } if *track_hash == shared.track_hash));
    }
}

#[test]
fn cancel_stops_queued_and_running_jobs_and_shutdown_closes_the_queue() {
    let (_dir, queue, _) = slow_queue(1, Duration::from_millis(500));
    let events = queue.events();
    let (a, b, c) = (track(100.0, 30.0), track(105.0, 10.0), track(130.0, 10.0));
    queue.submit(job("a", &a, Priority::Batch)).unwrap();
    queue.submit(job("b", &b, Priority::Batch)).unwrap();
    assert!(queue.cancel("b"));
    assert!(!queue.cancel("nobody"));
    let mut seen: Vec<Seen> = Vec::new();
    loop {
        let event = events.recv_timeout(Duration::from_secs(60)).unwrap();
        let in_grid = matches!(&event, AnalysisEvent::Progress { stage: mint_studio_analysis::Stage::Grid, .. });
        seen.push((Instant::now(), event));
        if in_grid {
            break;
        }
    }
    // A queued job is cancelled at once, without starting.
    assert_eq!(of(&seen, "b"), vec![&AnalysisEvent::Cancelled { job_id: "b".into() }]);
    assert!(queue.cancel("a"));
    seen.extend(until_done(&events, &["a"]));
    assert!(seen.iter().all(|(_, e)| !done(e)));
    assert!(matches!(of(&seen, "a").last().unwrap(), AnalysisEvent::Cancelled { .. }));

    queue.submit(job("c", &c, Priority::Batch)).unwrap();
    queue.shutdown();
    let rest: Vec<AnalysisEvent> = events.try_iter().collect();
    assert!(matches!(rest.last(), Some(AnalysisEvent::Cancelled { job_id }) if job_id == "c"), "{rest:?}");
    assert_eq!(queue.submit(job("d", &c, Priority::Deck)).unwrap_err().code, ErrorCode::QueueClosed);
}

#[test]
fn the_decoded_track_is_handed_on_once_even_when_the_result_is_cached() {
    let (dir, queue, _) = slow_queue(2, Duration::ZERO);
    let events = queue.events();
    let (sound, _) = drums(120.0, 9.0, 0.3, RATE);
    let path = dir.path().join("track.wav");
    write_wav(&path, &sound, RATE);
    let handed: Arc<Mutex<Vec<Arc<DecodedTrack>>>> = Arc::default();
    let hand = |into: &Arc<Mutex<Vec<Arc<DecodedTrack>>>>| {
        let into = into.clone();
        Some(Box::new(move |track: Arc<DecodedTrack>| into.lock().unwrap().push(track)) as mint_studio_analysis::OnDecoded)
    };
    let from_file = Job { job_id: "file".into(), input: Input::Path { path: path.clone(), track_hash: None }, priority: Priority::Deck, options: Options::default(), on_decoded: hand(&handed) };
    queue.submit(from_file).unwrap();
    let seen = until_done(&events, &["file"]);
    let hash = match of(&seen, "file").last().unwrap() {
        AnalysisEvent::Done { track_hash, .. } => track_hash.clone(),
        other => panic!("{other:?}"),
    };
    assert_eq!(handed.lock().unwrap()[0].track_hash, hash);

    // A cached track is still decoded for a caller that wants it; a decoded one is handed on as the same Arc.
    let cached = Job { job_id: "cached".into(), input: Input::Path { path, track_hash: Some(hash.clone()) }, priority: Priority::Batch, options: Options::default(), on_decoded: hand(&handed) };
    queue.submit(cached).unwrap();
    let given = handed.lock().unwrap()[0].clone();
    queue.submit(Job { on_decoded: hand(&handed), ..job("same", &given, Priority::Batch) }).unwrap();
    let seen = until_done(&events, &["cached", "same"]);
    assert!(seen.iter().filter(|(_, e)| done(e)).all(|(_, e)| matches!(e, AnalysisEvent::Done { cached: true, .. })));
    let handed = handed.lock().unwrap();
    assert_eq!(handed.len(), 3);
    assert!(handed.iter().all(|t| t.track_hash == hash));
    assert!(handed.iter().filter(|t| Arc::ptr_eq(t, &given)).count() >= 2);
}

#[test]
fn a_failing_model_is_reported_in_done_and_a_bad_file_fails_the_job() {
    let dir = tempfile::tempdir().unwrap();
    let opened = Arc::new(AtomicUsize::new(0));
    let count = opened.clone();
    let model = ModelRef { id: "beat-this-small0".into(), sha256: "07".repeat(32) };
    let models = ModelSet {
        beats: Some(Model::new(model, move || {
            count.fetch_add(1, Ordering::SeqCst);
            Err("provider_load_failed: no ONNX Runtime pack installed".into())
        })),
    };
    let analyzer = Arc::new(Analyzer::new(dir.path(), models));
    let queue = Queue::start(analyzer.clone(), 2);
    let events = queue.events();
    let (one, two) = (track(120.0, 10.0), track(126.0, 10.0));
    queue.submit(job("one", &one, Priority::Batch)).unwrap();
    queue.submit(job("two", &two, Priority::Batch)).unwrap();
    let broken = dir.path().join("broken.wav");
    std::fs::write(&broken, b"not audio").unwrap();
    queue.submit(Job { job_id: "bad".into(), input: Input::Path { path: broken, track_hash: None }, priority: Priority::Deck, options: Options::default(), on_decoded: None }).unwrap();
    let seen = until_done(&events, &["one", "two", "bad"]);
    for (job, track) in [("one", &one), ("two", &two)] {
        match of(&seen, job).last().unwrap() {
            AnalysisEvent::Done { fallback_from, .. } => {
                assert_eq!(fallback_from.len(), 1);
                assert_eq!((fallback_from[0].part, fallback_from[0].model_id.as_str()), (FallbackPart::Beats, "beat-this-small0"));
                assert!(fallback_from[0].reason.contains("no ONNX Runtime pack"));
            }
            other => panic!("{other:?}"),
        }
        let result = analyzer.cache().result(&track.track_hash, &Default::default()).unwrap().result;
        assert_eq!((result.grid.unwrap().source, result.models.beats), (Source::Dsp, None));
    }
    // The model is opened once for the process, and its failure remembered.
    assert_eq!(opened.load(Ordering::SeqCst), 1);
    assert!(matches!(of(&seen, "bad").last().unwrap(), AnalysisEvent::Failed { error_code: ErrorCode::DecodeFailed, .. }));
    let mut terminals: HashMap<&str, usize> = HashMap::new();
    for (_, e) in seen.iter().filter(|(_, e)| e.is_terminal()) {
        *terminals.entry(e.job_id()).or_default() += 1;
    }
    assert!(terminals.values().all(|n| *n == 1));
}

/// Events until `pick` matches one of `job`'s.
fn until(events: &Receiver<AnalysisEvent>, job: &str, pick: impl Fn(&AnalysisEvent) -> bool) -> Vec<Seen> {
    let mut seen = Vec::new();
    loop {
        let event = events.recv_timeout(Duration::from_secs(60)).expect("an event within a minute");
        let found = event.job_id() == job && pick(&event);
        seen.push((Instant::now(), event));
        if found {
            return seen;
        }
    }
}

fn waveform(e: &AnalysisEvent) -> bool {
    matches!(e, AnalysisEvent::Waveform { .. })
}

#[test]
fn a_deck_job_that_cannot_join_takes_the_entry_from_the_suspended_batch_job() {
    // The batch job holds the entry lock when the deck job arrives; a forced deck job does not join it, so the batch job
    // must give the lock up while it is suspended.
    let (_dir, queue, _) = slow_queue(1, Duration::from_millis(300));
    let events = queue.events();
    let shared = track(120.0, 40.0);
    queue.submit(job("batch", &shared, Priority::Batch)).unwrap();
    let mut seen = until(&events, "batch", waveform);
    let forced = Options { force: true, ..Options::default() };
    queue.submit(Job { options: forced, ..job("deck", &shared, Priority::Deck) }).unwrap();
    seen.extend(until_done(&events, &["batch", "deck"]));
    assert!(at(&seen, "deck", started) > at(&seen, "batch", started));
    assert!(at(&seen, "deck", done) < at(&seen, "batch", done), "{:#?}", seen.iter().map(|s| &s.1).collect::<Vec<_>>());
    // The deck job's fresh result is the batch job's when it resumes.
    assert!(matches!(of(&seen, "deck").last().unwrap(), AnalysisEvent::Done { cached: false, .. }));
    assert!(matches!(of(&seen, "batch").last().unwrap(), AnalysisEvent::Done { cached: true, track_hash, .. } if *track_hash == shared.track_hash));
}

#[test]
fn jobs_join_only_with_the_same_voice_and_force() {
    let (_dir, queue, _) = slow_queue(1, Duration::from_millis(150));
    let events = queue.events();
    let shared = track(126.0, 20.0);
    queue.submit(job("first", &shared, Priority::Batch)).unwrap();
    let mut seen = until(&events, "first", started);
    let voiced = Options { voice: Some(mint_studio_analysis::StemsRef { model_id: "htdemucs".into() }), ..Options::default() };
    queue.submit(Job { options: Options { target_lufs: -14.0, ..Options::default() }, ..job("louder", &shared, Priority::Batch) }).unwrap();
    queue.submit(Job { options: Options { force: true, ..Options::default() }, ..job("forced", &shared, Priority::Batch) }).unwrap();
    queue.submit(Job { options: voiced, ..job("voiced", &shared, Priority::Batch) }).unwrap();
    seen.extend(until_done(&events, &["first", "louder", "forced", "voiced"]));
    let first_done = at(&seen, "first", done);
    // Another target joins: it starts at once and ends with the first job.
    assert!(at(&seen, "louder", started) < first_done);
    let seconds = |job: &str| match of(&seen, job).last().unwrap() {
        AnalysisEvent::Done { seconds, cached, .. } => (*seconds, *cached),
        other => panic!("{other:?}"),
    };
    assert_eq!(seconds("louder"), seconds("first"));
    // A forced job and one with another voice entry run on their own, after it; the forced one analyses again.
    assert!(at(&seen, "forced", started) > first_done && at(&seen, "voiced", started) > first_done);
    assert!(!seconds("forced").1);
}

#[test]
fn a_decoded_job_is_joined_by_its_real_hash_and_not_by_a_wrong_one() {
    let (dir, queue, _) = slow_queue(1, Duration::from_millis(300));
    let events = queue.events();
    let (sound, _) = drums(118.0, 30.0, 0.3, RATE);
    let path = dir.path().join("track.wav");
    write_wav(&path, &sound, RATE);
    let other = track(132.0, 8.0);
    // The caller gives the hash of another track.
    let wrong = Job { job_id: "file".into(), input: Input::Path { path: path.clone(), track_hash: Some(other.track_hash.clone()) }, priority: Priority::Batch, options: Options::default(), on_decoded: None };
    queue.submit(wrong).unwrap();
    let mut seen = until(&events, "file", waveform);
    let real = match seen.last().unwrap() {
        (_, AnalysisEvent::Waveform { track_hash, .. }) => track_hash.clone(),
        other => panic!("{other:?}"),
    };
    assert_ne!(real, other.track_hash);
    // A deck load that also splits joins by the real hash and gets the running job's decoded track.
    let handed: Arc<Mutex<Vec<Arc<DecodedTrack>>>> = Arc::default();
    let into = handed.clone();
    let deck = Job {
        job_id: "deck".into(),
        input: Input::Path { path, track_hash: Some(real.clone()) },
        priority: Priority::Deck,
        options: Options::default(),
        on_decoded: Some(Box::new(move |track: Arc<DecodedTrack>| into.lock().unwrap().push(track))),
    };
    queue.submit(deck).unwrap();
    assert_eq!(handed.lock().unwrap().iter().map(|t| t.track_hash.clone()).collect::<Vec<_>>(), vec![real.clone()]);
    // The other track does not join the job that claimed its hash.
    queue.submit(job("other", &other, Priority::Batch)).unwrap();
    seen.extend(until_done(&events, &["file", "deck", "other"]));
    let finished = |job: &str| match of(&seen, job).last().unwrap() {
        AnalysisEvent::Done { track_hash, seconds, .. } => (track_hash.clone(), *seconds),
        other => panic!("{other:?}"),
    };
    assert_eq!(finished("file"), finished("deck"));
    assert_eq!(finished("file").0, real);
    assert_eq!(finished("other").0, other.track_hash);
    assert!(at(&seen, "other", started) > at(&seen, "file", done));
}
