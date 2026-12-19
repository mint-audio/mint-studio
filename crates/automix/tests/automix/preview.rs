//! Transition previews and cue-only compiling: the change between two tracks, heard on the cue output on allowed decks only.
use mint_studio_automix::*;
use crate::support::*;

const SEED: u64 = 17;

fn preview(lead_bars: u8, tail_bars: u8) -> Request {
    let mut request = request(2, SEED);
    request.preview = Some(Preview {
        from: request.tracks[0].track.clone(),
        to: request.tracks[1].track.clone(),
        kind: None,
        from_beat: None,
        to_beat: None,
        shift_semitones: None,
        master_bpm: None,
        lead_bars,
        tail_bars,
    });
    request
}

fn options(request: &mut Request) -> &mut Preview {
    request.preview.as_mut().unwrap()
}

/// What `suggest` says of the pair, as a preview without kind and shift must play it.
fn suggestion(request: &Request) -> Suggestion {
    let r = SuggestRequest {
        schema_version: SchemaVersion,
        current: vec![Current { facts: Facts::of(&request.tracks[0]), shift_semitones: 0, beat: None }],
        candidates: vec![Facts::of(&request.tracks[1])],
        options: SuggestOptions { limit: 1, direction: Direction::Any, bold: request.options.bold, max_shift_semitones: 2, require_stems: false, master_bpm: None },
    };
    suggest(&r).unwrap().suggestions.remove(0)
}

fn deck_of(command: &Command) -> u8 {
    match command {
        Command::Load { deck, .. }
        | Command::Keylock { deck, .. }
        | Command::Pitch { deck, .. }
        | Command::Tempo { deck, .. }
        | Command::Play { deck }
        | Command::Pause { deck }
        | Command::Eject { deck }
        | Command::StemGain { deck, .. }
        | Command::DeckGain { deck, .. }
        | Command::Fader { deck, .. }
        | Command::CueRoute { deck, .. } => *deck,
    }
}

fn codes(diagnostics: &[Diagnostic]) -> Vec<Code> {
    diagnostics.iter().map(|d| d.code).collect()
}

#[test]
fn a_preview_plays_the_suggested_change_from_the_outro() {
    let request = preview(4, 4);
    let a = plan(&request).unwrap();
    assert!(!a.has_errors(), "{:?}", a.diagnostics);
    assert_eq!((a.preview, a.revision, a.id.as_str(), a.songs.len(), a.transitions.len()), (true, 1, "preview-17", 2, 1));
    assert_valid(&validator("automix-arrangement"), &serde_json::to_value(&a).unwrap(), "preview");
    assert_valid(&validator("automix-request"), &serde_json::to_value(&request).unwrap(), "preview request");
    assert_eq!(serde_json::to_value(&a).unwrap()["preview"], true);

    let advice = suggestion(&request);
    let (from, to, change) = (&a.songs[0], &a.songs[1], &a.transitions[0]);
    assert_eq!((change.kind, to.shift_semitones), (advice.transition.kind, advice.shift_semitones));
    assert_eq!((from.track.clone(), to.track.clone()), (request.tracks[0].track.clone(), request.tracks[1].track.clone()));

    // The change starts on the bar of `from`'s outro, four bars after the song starts.
    let outro = request.tracks[0].sections.iter().find(|s| s.kind == SectionKind::Outro).unwrap();
    let outro_bar = (outro.start_beat / 4.0).round() * 4.0;
    assert_eq!((from.at_beat, from.start_beat, change.at_beat), (0.0, outro_bar - 16.0, 16.0));
    assert_eq!(from.track_beat(change.at_beat), outro_bar);
    // `to` lands on one of its bars when the change ends, then plays the four-bar tail.
    let landing = to.track_beat(change.at_beat + change.beats);
    let first = f64::from(request.tracks[1].downbeat_index % 4);
    assert_eq!((landing - first) % 4.0, 0.0, "{landing}");
    assert_eq!(a.total_beats, 16.0 + change.beats + 16.0);
    assert_eq!(to.end_beat(), a.total_beats);
    assert_eq!(a.tempo[0].bpm, request.tracks[0].bpm);
    assert_eq!(plan(&request).unwrap(), a);
}

#[test]
fn a_given_kind_start_shift_and_tempo_are_honoured() {
    let mut request = preview(2, 8);
    let p = options(&mut request);
    (p.kind, p.from_beat, p.shift_semitones, p.master_bpm) = (Some(TransitionKind::Drop), Some(129.0), Some(-2), Some(100.0));
    let a = plan(&request).unwrap();
    let (from, to, change) = (&a.songs[0], &a.songs[1], &a.transitions[0]);
    // 129 snaps to the bar at 128; the lead is two bars.
    assert_eq!((change.kind, change.beats, to.shift_semitones), (TransitionKind::Drop, 16.0, -2));
    assert_eq!((from.start_beat, change.at_beat, from.track_beat(change.at_beat)), (120.0, 8.0, 128.0));
    assert_eq!(a.tempo[0], TempoPoint { beat: 0.0, bpm: 100.0, ramp_beats: None });
    assert_eq!(a.total_beats, 8.0 + 16.0 + 32.0);

    let mut cut = preview(4, 2);
    options(&mut cut).kind = Some(TransitionKind::Cut);
    let a = plan(&cut).unwrap();
    assert_eq!((a.transitions[0].kind, a.songs[0].end_beat(), a.songs[1].at_beat, a.transitions[0].beats), (TransitionKind::Cut, 16.0, 16.0, 0.0));
    // A cut takes no beats, and the schema allows that.
    assert_valid(&validator("automix-arrangement"), &serde_json::to_value(&a).unwrap(), "cut preview");
}

#[test]
fn a_preview_breaking_its_rules_is_refused() {
    let mut swapped = preview(4, 4);
    swapped.tracks.reverse();
    assert!(matches!(plan(&swapped), Err(Error::Preview(_))));

    let mut three = preview(4, 4);
    three.tracks.push(library(3).remove(2));
    assert!(matches!(plan(&three), Err(Error::Preview(_))));

    let mut pending = preview(4, 4);
    pending.tracks[1].stems = Stems { state: StemState::Pending, model_id: None };
    assert!(matches!(plan(&pending), Err(Error::Preview(_))));

    let mut late = preview(4, 4);
    options(&mut late).from_beat = Some(100_000.0);
    assert!(matches!(plan(&late), Err(Error::Preview(_))));

    let mut long_lead = preview(4, 4);
    options(&mut long_lead).lead_bars = 17;
    assert!(matches!(plan(&long_lead), Err(Error::Request(_))));

    // A preview is never the base of a re-run.
    let mut rerun = request(2, SEED);
    rerun.base = Some(plan(&preview(4, 4)).unwrap());
    assert!(matches!(plan(&rerun), Err(Error::Base(_))));
}

#[test]
fn a_change_with_no_lead_before_it_is_refused() {
    // Without a lead `to` would start with `from`, with no time to load it: lead_bars is 1–16 by the schema.
    assert!(matches!(plan(&preview(0, 4)), Err(Error::Request(_))));
    let mut at_start = preview(4, 4);
    options(&mut at_start).from_beat = Some(0.0);
    assert!(matches!(plan(&at_start), Err(Error::Preview(_))));
}

fn cue_options(decks: Vec<DeckSlot>) -> CompileOptions {
    let mut o = CompileOptions::new(48_000, Playback::Live);
    (o.route, o.decks) = (Route::CueOnly, Some(decks));
    o
}

#[test]
fn cue_only_never_touches_a_deck_outside_the_allowlist_and_restores_each_deck() {
    let request = preview(4, 4);
    let a = plan(&request).unwrap();
    let slots = vec![
        DeckSlot { deck: 4, fader: 1.0, pfl: true, stem_gain: [1.0, 0.5, 1.2, 0.0] },
        DeckSlot { deck: 3, fader: 0.8, pfl: false, stem_gain: [1.0; 4] },
    ];
    let commands = compile(&a, &request.tracks, &cue_options(slots.clone())).unwrap();
    let schema = validator("engine-command");
    for (seq, c) in commands.iter().enumerate() {
        assert!([3, 4].contains(&deck_of(&c.command)), "command {seq} {:?}", c.command);
        if let Some(At::Beat { deck, .. }) = c.at {
            assert!([3, 4].contains(&deck), "command {seq} is timed against deck {deck}");
        }
        assert_valid(&schema, &serde_json::to_value(c.wire(seq as u64)).unwrap(), &format!("command {seq}"));
    }
    // Before anything else and without `at`: every deck silent on master and routed to cue.
    let opening: Vec<(Option<At>, Command)> = commands[..4].iter().map(|c| (c.at, c.command.clone())).collect();
    assert_eq!(
        opening,
        [
            (None, Command::Fader { deck: 3, value: 0.0 }),
            (None, Command::CueRoute { deck: 3, on: true }),
            (None, Command::Fader { deck: 4, value: 0.0 }),
            (None, Command::CueRoute { deck: 4, on: true }),
        ]
    );
    for slot in &slots {
        let last_pause = commands.iter().rposition(|c| c.command == Command::Pause { deck: slot.deck }).unwrap();
        let fader = commands.iter().rposition(|c| c.command == Command::Fader { deck: slot.deck, value: slot.fader }).unwrap();
        let cue = commands.iter().rposition(|c| c.command == Command::CueRoute { deck: slot.deck, on: slot.pfl }).unwrap();
        assert!(fader > last_pause && cue > last_pause, "deck {} is restored before its last pause", slot.deck);
        assert_eq!(commands[fader].at, commands[last_pause].at);
        // Nothing but the restore lifts the fader.
        assert_eq!(commands.iter().filter(|c| matches!(c.command, Command::Fader { deck, value } if deck == slot.deck && value > 0.0)).count(), usize::from(slot.fader > 0.0));
    }
    assert_eq!(commands.iter().filter(|c| matches!(c.command, Command::Play { .. })).count(), 2);

    // Played through in order, the run leaves each deck as the caller had it: the engine keeps stem gain, fader and pfl
    // on the mixer channel across eject and load, so the next track loaded there would otherwise be silent.
    for slot in &slots {
        let (mut fader, mut pfl, mut gains) = (None, None, [None; 4]);
        for c in &commands {
            match c.command {
                Command::Fader { deck, value } if deck == slot.deck => fader = Some(value),
                Command::CueRoute { deck, on } if deck == slot.deck => pfl = Some(on),
                Command::StemGain { deck, stem, gain } if deck == slot.deck => gains[Stem::ALL.iter().position(|s| *s == stem).unwrap()] = Some(gain),
                _ => {}
            }
        }
        assert_eq!((fader, pfl, gains), (Some(slot.fader), Some(slot.pfl), slot.stem_gain.map(Some)), "deck {}", slot.deck);
        let last_eject = commands.iter().rposition(|c| c.command == Command::Eject { deck: slot.deck }).unwrap();
        let restores = commands.iter().enumerate().filter(|(_, c)| matches!(c.command, Command::StemGain { deck, .. } if deck == slot.deck)).map(|(i, _)| i).rev().take(4);
        assert!(restores.into_iter().all(|i| i > last_eject && commands[i].at == commands[last_eject].at), "deck {}", slot.deck);
    }
}

#[test]
fn an_allowlist_keeps_a_whole_set_on_its_decks_and_master_routing_sends_no_mixer_command() {
    let request = request(6, 3);
    let a = plan(&request).unwrap();
    let mut o = CompileOptions::new(48_000, Playback::Export);
    o.decks = Some(vec![DeckSlot::new(3), DeckSlot::new(2)]);
    let commands = compile(&a, &request.tracks, &o).unwrap();
    assert!(commands.iter().all(|c| [2, 3].contains(&deck_of(&c.command))));
    assert!(!commands.iter().any(|c| matches!(c.command, Command::Fader { .. } | Command::CueRoute { .. })));
    assert_eq!(commands.iter().filter(|c| matches!(c.command, Command::Load { .. })).count(), a.songs.len());
}

#[test]
fn compile_options_that_break_their_rules_are_refused() {
    let request = preview(4, 4);
    let a = plan(&request).unwrap();
    let refused = |o: CompileOptions| matches!(compile(&a, &request.tracks, &o), Err(Error::Options(_)));
    let mut export = cue_options(vec![DeckSlot::new(1), DeckSlot::new(2)]);
    export.mode = Playback::Export;
    assert!(refused(export));
    assert!(refused(cue_options(Vec::new())));
    assert!(refused(cue_options(vec![DeckSlot::new(2), DeckSlot::new(2)])));
    assert!(refused(cue_options(vec![DeckSlot::new(1), DeckSlot::new(5)])));
    assert!(refused(cue_options(vec![DeckSlot { fader: 1.5, ..DeckSlot::new(1) }, DeckSlot::new(2)])));
    assert!(refused(cue_options(vec![DeckSlot { stem_gain: [1.0, 1.6, 1.0, 1.0], ..DeckSlot::new(1) }, DeckSlot::new(2)])));
    // Cue only without a deck list would fall back to decks 1 and 2, which may be live on master.
    let mut unlisted = CompileOptions::new(48_000, Playback::Live);
    unlisted.route = Route::CueOnly;
    assert!(refused(unlisted));

    // One free deck cannot hold a change between two songs: diagnosed before anything is sent.
    let one = cue_options(vec![DeckSlot::new(2)]);
    let found = codes(&validate(&a, &request.tracks, &one));
    assert!(found.iter().any(|c| matches!(c, Code::DecksExceeded | Code::LoadLeadShort)), "{found:?}");
    assert!(matches!(compile(&a, &request.tracks, &one), Err(Error::Unplayable(_))));
}

#[test]
fn a_lead_too_short_to_load_the_next_song_is_an_error() {
    // One bar at 96 bpm is 2.5 s, short of the default 3 s load lead and 1 s margin: `to` would not be ready to play.
    let request = preview(1, 4);
    let a = plan(&request).unwrap();
    let o = cue_options(vec![DeckSlot::new(3), DeckSlot::new(4)]);
    let found = validate(&a, &request.tracks, &o);
    assert!(found.iter().any(|d| d.code == Code::LoadLeadShort && d.severity == Severity::Error && d.reference.as_deref() == Some(a.songs[1].id.as_str())), "{found:?}");
    assert!(matches!(compile(&a, &request.tracks, &o), Err(Error::Unplayable(_))));
    // Two bars (5 s) leave enough.
    let request = preview(2, 4);
    let a = plan(&request).unwrap();
    assert!(!codes(&validate(&a, &request.tracks, &o)).contains(&Code::LoadLeadShort));
    assert!(compile(&a, &request.tracks, &o).is_ok());
}

// The same bytes on every platform: this constant is checked on WSL and on Windows.
#[test]
fn the_preview_bytes_do_not_depend_on_the_platform() {
    let request = preview(4, 4);
    let a = plan(&request).unwrap();
    let mut out = serde_json::to_vec(&a).unwrap();
    for (seq, c) in compile(&a, &request.tracks, &cue_options(vec![DeckSlot::new(3), DeckSlot::new(4)])).unwrap().iter().enumerate() {
        out.extend(serde_json::to_vec(&c.wire(seq as u64)).unwrap());
    }
    let hash = out.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    println!("preview determinism hash {hash:016x}");
    assert_eq!(hash, 0x2d57_6218_d7f4_beea);
}
