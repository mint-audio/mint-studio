//! What `plan`, `validate` and `compile` promise beyond the schemas: determinism, locks, diagnostics.
mod support;
use mint_studio_automix::*;
use support::*;

fn live() -> CompileOptions {
    CompileOptions::new(48_000, Playback::Live)
}

fn bytes(request: &Request) -> Vec<u8> {
    let arrangement = plan(request).unwrap();
    let mut out = serde_json::to_vec(&arrangement).unwrap();
    for mode in [Playback::Live, Playback::Export] {
        for (seq, command) in compile(&arrangement, &request.tracks, &CompileOptions::new(48_000, mode)).unwrap().iter().enumerate() {
            out.extend(serde_json::to_vec(&command.wire(seq as u64)).unwrap());
        }
    }
    out
}

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

#[test]
fn the_same_request_gives_the_same_bytes() {
    let request = request(9, 7);
    assert_eq!(bytes(&request), bytes(&request));
}

// The same bytes on every platform: this constant is checked on WSL and on Windows.
#[test]
fn the_bytes_do_not_depend_on_the_platform() {
    let hash = fnv(&bytes(&request(12, 2026)));
    println!("determinism hash {hash:016x}");
    assert_eq!(hash, 0xe140_90b5_6977_0c5d);
}

#[test]
fn another_seed_gives_another_set() {
    let (a, b) = (plan(&request(10, 1)).unwrap(), plan(&request(10, 2)).unwrap());
    assert_ne!(a.songs, b.songs);
}

#[test]
fn nothing_usable_is_an_error() {
    let mut request = request(3, 1);
    for t in &mut request.tracks {
        t.stems = Stems { state: StemState::Pending, model_id: None };
    }
    assert_eq!(plan(&request), Err(Error::NoUsableTrack));
    let mut one = support::request(3, 1);
    one.tracks[0].stems = Stems { state: StemState::Absent, model_id: None };
    let arrangement = plan(&one).unwrap();
    assert!(arrangement.diagnostics.iter().any(|d| d.code == Code::StemsMissing && d.track.as_ref() == Some(&one.tracks[0].track)));
    assert!(arrangement.songs.iter().all(|s| s.track != one.tracks[0].track));
}

#[test]
fn a_rerun_keeps_what_is_locked_and_adds_what_is_new() {
    let mut first = request(8, 5);
    first.options.size = Some(4);
    let before = plan(&first).unwrap();
    let mut base = before.clone();
    for song in base.songs.iter_mut().take(2) {
        song.locked = true;
    }
    base.excluded.push(first.tracks[7].track.clone());
    let mut again = first.clone();
    again.seed = 99;
    again.options.size = Some(5);
    again.base = Some(base.clone());
    let after = plan(&again).unwrap();

    assert_eq!((after.revision, after.parent_revision, after.id.as_str()), (before.revision + 1, Some(before.revision), before.id.as_str()));
    assert_eq!(&after.songs[..2], &base.songs[..2]);
    let kept: Vec<&str> = base.songs[..2].iter().map(|s| s.id.as_str()).collect();
    for lane in base.lanes.iter().filter(|l| kept.contains(&l.song.as_str())) {
        assert!(after.lanes.contains(lane));
    }
    for part in base.parts.iter().filter(|p| base.lanes.iter().any(|l| l.id == p.lane && kept.contains(&l.song.as_str()))) {
        assert!(after.parts.contains(part));
    }
    assert!(after.songs.len() > 2);
    assert!(after.songs.iter().all(|s| s.track != first.tracks[7].track || s.locked));
    assert_eq!(after.excluded, base.excluded);
    let ends = after.songs[1].end_beat();
    assert!(after.songs[2].at_beat >= ends - 1e-9);
    assert!(!after.has_errors(), "{:?}", after.diagnostics);
    compile(&after, &again.tracks, &live()).unwrap();
}

#[test]
fn a_locked_part_needs_its_song_locked() {
    let mut request = request(4, 3);
    let mut base = plan(&request).unwrap();
    base.parts[0].locked = true;
    request.base = Some(base);
    assert!(matches!(plan(&request), Err(Error::Base(_))));
}

#[test]
fn a_locked_song_without_ready_stems_is_an_error() {
    let mut request = request(4, 3);
    let mut base = plan(&request).unwrap();
    base.songs[0].locked = true;
    let track = base.songs[0].track.clone();
    request.base = Some(base);
    request.tracks.iter_mut().find(|t| t.track == track).unwrap().stems.state = StemState::Pending;
    assert!(matches!(plan(&request), Err(Error::LockedStemsNotReady(_))));
}

fn codes(diagnostics: &[Diagnostic]) -> Vec<Code> {
    diagnostics.iter().map(|d| d.code).collect()
}

#[test]
fn edits_that_cannot_play_are_diagnosed_and_refused() {
    let request = request(6, 11);
    let good = plan(&request).unwrap();
    assert!(validate(&good, &request.tracks, &live()).iter().all(|d| d.severity != Severity::Error));

    let mut outside = good.clone();
    outside.parts[0].at_beat = -8.0;
    assert!(codes(&validate(&outside, &request.tracks, &live())).contains(&Code::PartOutsideSong));
    assert!(codes(&validate(&outside, &request.tracks, &live())).contains(&Code::InvalidArrangement));
    assert!(matches!(compile(&outside, &request.tracks, &live()), Err(Error::Unplayable(_))));

    let mut fast = good.clone();
    let last = fast.tempo.last_mut().unwrap();
    (last.bpm, last.ramp_beats) = (900.0, None);
    assert!(codes(&validate(&fast, &request.tracks, &live())).contains(&Code::TempoOutOfRange));

    let mut broken = good.clone();
    broken.tempo[0].beat = 4.0;
    broken.lanes[0].song = "nowhere".into();
    broken.transitions.push(broken.transitions[0].clone());
    let found = codes(&validate(&broken, &request.tracks, &live()));
    assert!(found.iter().filter(|c| **c == Code::InvalidArrangement).count() >= 3);
    assert!(!found.contains(&Code::LockConflict));

    let mut one_deck = good.clone();
    one_deck.options.max_decks = 1;
    assert!(codes(&validate(&one_deck, &request.tracks, &live())).iter().any(|c| matches!(c, Code::LoadLeadShort | Code::DecksExceeded)));

    let mut slow_machine = live();
    slow_machine.load_lead_ms = 60_000.0;
    assert!(codes(&validate(&good, &request.tracks, &slow_machine)).contains(&Code::LoadLeadShort));

    let mut third = good.clone();
    third.songs[2].at_beat = third.songs[1].at_beat;
    third.options.max_decks = 2;
    assert!(codes(&validate(&third, &request.tracks, &live())).contains(&Code::DecksExceeded));

    let mut pending = request.clone();
    pending.tracks.iter_mut().find(|t| t.track == good.songs[0].track).unwrap().stems.state = StemState::Pending;
    assert!(codes(&validate(&good, &pending.tracks, &live())).contains(&Code::StemsMissing));
}

#[test]
fn compiled_commands_follow_the_contract() {
    let request = request(4, 21);
    let a = plan(&request).unwrap();
    let live = compile(&a, &request.tracks, &live()).unwrap();
    let export = compile(&a, &request.tracks, &CompileOptions::new(48_000, Playback::Export)).unwrap();
    assert_eq!(live.len(), export.len());
    assert!(export.iter().all(|c| matches!(c.at, Some(At::Frame { .. }))));
    let frames: Vec<u64> = export.iter().map(|c| if let Some(At::Frame { frame }) = c.at { frame } else { 0 }).collect();
    assert!(frames.windows(2).all(|w| w[0] <= w[1]));

    let loads = |cs: &[ScheduledCommand]| cs.iter().filter(|c| matches!(c.command, Command::Load { prepare: true, .. })).count();
    let count = |cs: &[ScheduledCommand], f: fn(&Command) -> bool| cs.iter().filter(|c| f(&c.command)).count();
    assert_eq!(loads(&live), a.songs.len());
    assert_eq!(count(&live, |c| matches!(c, Command::Play { .. })), a.songs.len());
    assert_eq!(count(&live, |c| matches!(c, Command::Eject { .. })), a.songs.len());
    // The first song needs no `at`; later ones are timed against the deck that is playing.
    assert!(matches!(live[0].command, Command::Load { .. }) && live[0].at.is_none());
    assert!(live.iter().filter(|c| c.at.is_some()).all(|c| matches!(c.at, Some(At::Beat { .. }))));
    let last_frame = *frames.last().unwrap();
    let clock = Clock::new(&a.tempo, 48_000);
    assert_eq!(last_frame, clock.frame(a.songs.last().unwrap().end_beat()));
}

#[test]
fn a_gap_between_songs_cannot_be_timed_live() {
    let request = request(3, 4);
    let mut a = plan(&request).unwrap();
    for song in a.songs.iter_mut().skip(1) {
        song.at_beat += 5000.0;
    }
    for part in &mut a.parts {
        if a.lanes.iter().any(|l| l.id == part.lane && !l.id.starts_with(&a.songs[0].id)) {
            part.at_beat += 5000.0;
        }
    }
    a.total_beats += 5000.0;
    assert!(validate(&a, &request.tracks, &live()).iter().any(|d| d.code == Code::NoFit));
    assert!(matches!(compile(&a, &request.tracks, &live()), Err(Error::Unplayable(_))));
    assert!(compile(&a, &request.tracks, &CompileOptions::new(48_000, Playback::Export)).is_ok());
}
