//! What `suggest` promises: ranking by the contract's parts on a fictional set, skipping, determinism and readable reasons.
mod support;
use mint_studio_automix::*;
use support::*;

fn key(tonic: u8, mode: Mode) -> Option<Key> {
    Some(Key { tonic, mode })
}

/// A fictional track: 128 bars of 4/4, an unsung intro and outro around a sung chorus, ready stems.
fn facts(id: &str, bpm: f64, key: Option<Key>, energy: f64) -> Facts {
    let beats = 128.0 * 4.0;
    Facts {
        track: TrackRef { plugin_id: "org.mint.source.local".into(), track_id: id.into() },
        title: Some(format!("Fictional {id}")),
        artist: Some(format!("Artist {id}")),
        track_hash: format!("{:0>64}", id.bytes().map(|b| format!("{b:02x}")).collect::<String>()),
        duration_seconds: (beats + 0.5) * 60.0 / bpm,
        bpm,
        downbeat_index: 0,
        beats_per_bar: 4,
        key,
        energy,
        stems: Stems { state: StemState::Ready, model_id: Some("htdemucs".into()) },
        sections: vec![
            Section { start_beat: 0.0, end_beat: 64.0, kind: SectionKind::Intro, energy: Some(0.4), has_voice: Some(false) },
            Section { start_beat: 64.0, end_beat: 448.0, kind: SectionKind::Chorus, energy: Some(0.8), has_voice: Some(true) },
            Section { start_beat: 448.0, end_beat: beats, kind: SectionKind::Outro, energy: Some(0.4), has_voice: Some(false) },
        ],
    }
}

fn options() -> SuggestOptions {
    SuggestOptions { limit: 10, direction: Direction::Any, bold: Bold::Club, max_shift_semitones: 2, require_stems: false, master_bpm: None }
}

fn request(outgoing: Facts, candidates: Vec<Facts>) -> SuggestRequest {
    SuggestRequest { schema_version: SchemaVersion, current: vec![Current { facts: outgoing, shift_semitones: 0, beat: Some(384.0) }], candidates, options: options() }
}

fn outgoing() -> Facts {
    facts("out", 124.0, key(9, Mode::Minor), 0.6)
}

fn found<'a>(s: &'a Suggestions, id: &str) -> &'a Suggestion {
    s.suggestions.iter().find(|x| x.track.track_id == id).unwrap_or_else(|| panic!("{id} is not suggested"))
}

#[test]
fn the_same_key_and_tempo_outranks_a_tritone_nine_percent_faster() {
    let same = facts("same", 124.0, key(9, Mode::Minor), 0.6);
    // A minor's tritone is D# minor, and 124 × 1.09 is 135.16 bpm.
    let tritone = facts("tritone", 135.16, key(3, Mode::Minor), 0.6);
    let relative = facts("relative", 125.0, key(0, Mode::Major), 0.62);
    let result = suggest(&request(outgoing(), vec![tritone, relative, same])).unwrap();
    let order: Vec<&str> = result.suggestions.iter().map(|s| s.track.track_id.as_str()).collect();
    assert_eq!(order, ["same", "relative", "tritone"], "{result:#?}");

    let same = found(&result, "same");
    assert_eq!((same.parts.tempo, same.parts.key, same.key.relation, same.shift_semitones), (0.0, 0.0, Relation::Same, 0));
    assert_eq!((same.key.from_camelot.as_deref(), same.key.to_camelot.as_deref(), same.key.steps), (Some("8A"), Some("8A"), Some(0)));
    assert_eq!(same.tempo.change_percent, 0.0);
    // Half of what is left of the outgoing track is sung, the candidate opens without a singer: no clash.
    assert_eq!((same.vocal.outgoing_sung, same.vocal.incoming_sung, same.parts.vocal), (0.5, 0.0, 0.0));
    assert_eq!(same.score, 1.0);

    let tritone = found(&result, "tritone");
    // ln(124 / 135.16) = −0.0862: (0.0862 − 0.02) / 0.16 = 0.414.
    assert_eq!((tritone.parts.tempo, tritone.tempo.change_percent), (0.414, -8.3));
    // Pitched −1 the tritone becomes D minor, one step down the wheel from A minor; the shift costs 0.06.
    assert_eq!((tritone.shift_semitones, tritone.key.relation, tritone.key.steps), (-1, Relation::Adjacent, Some(-1)));
    assert!(tritone.transition.reason.contains("one step down the wheel pitched \u{2212}1, 8.3% slower"), "{}", tritone.transition.reason);
    assert!(tritone.score < same.score);
}

#[test]
fn two_singers_clash_and_clashing_keys_clash_more() {
    let sung_from_the_start = |id: &str, key: Option<Key>| {
        let mut f = facts(id, 124.0, key, 0.6);
        f.sections[0].has_voice = Some(true);
        f
    };
    let result = suggest(&request(outgoing(), vec![sung_from_the_start("in-key", key(9, Mode::Minor)), sung_from_the_start("tritone", key(3, Mode::Minor))])).unwrap();
    // Same key: 1 × 1 × (0.5 + 0.5 × 0) = 0.5, and the score loses 0.15 × 0.5.
    let in_key = found(&result, "in-key");
    assert_eq!((in_key.vocal.incoming_sung, in_key.parts.vocal, in_key.score), (1.0, 0.5, 0.925));
    // Tritone pitched −1: fit 2/3 − 0.06, so 0.5 + 0.5 × 0.3933 = 0.697.
    assert_eq!(found(&result, "tritone").parts.vocal, 0.697);
}

#[test]
fn a_track_counted_half_time_fits_its_double() {
    let half = facts("half", 62.0, key(9, Mode::Minor), 0.6);
    let result = suggest(&request(outgoing(), vec![half])).unwrap();
    let half = &result.suggestions[0];
    assert_eq!((half.counting, half.tempo.change_percent, half.parts.tempo), (Counting::Half, 0.0, 0.2));
    assert!(half.transition.reason.contains("same tempo, counted half-time"), "{}", half.transition.reason);
    // It plays at the master tempo with the same energy: no energy gap, so the 0.2 counting cost is all it pays, and it
    // outranks a full-tempo track two steps away on the wheel.
    assert_eq!(half.parts.energy, 0.0);
    let near = facts("near", 118.0, key(2, Mode::Minor), 0.6);
    let both = suggest(&request(outgoing(), vec![near, facts("half", 62.0, key(9, Mode::Minor), 0.6)])).unwrap();
    assert_eq!(both.suggestions[0].track.track_id, "half", "{both:#?}");
}

#[test]
fn direction_and_artist_steer_the_ranking() {
    let up = facts("up", 124.0, key(9, Mode::Minor), 0.8);
    let down = facts("down", 124.0, key(9, Mode::Minor), 0.4);
    let mut r = request(outgoing(), vec![down.clone(), up.clone()]);
    r.options.direction = Direction::Up;
    let result = suggest(&r).unwrap();
    assert_eq!(result.suggestions[0].track.track_id, "up");
    assert_eq!((found(&result, "up").parts.energy, found(&result, "up").energy.delta), (0.0, 0.2));
    assert_eq!(found(&result, "down").parts.energy, 1.0);
    r.options.direction = Direction::Down;
    assert_eq!(suggest(&r).unwrap().suggestions[0].track.track_id, "down");

    // Same artist as a track already played: 0.1 off, and the other twin wins.
    let mut twin = facts("twin", 124.0, key(9, Mode::Minor), 0.6);
    twin.artist = Some("Artist earlier".into());
    let other = facts("other", 124.0, key(9, Mode::Minor), 0.6);
    let mut earlier = facts("earlier", 120.0, None, 0.5);
    earlier.artist = Some("Artist earlier".into());
    let mut r = request(outgoing(), vec![twin, other]);
    r.current.insert(0, Current { facts: earlier, shift_semitones: 0, beat: None });
    let result = suggest(&r).unwrap();
    assert_eq!((result.suggestions[0].track.track_id.as_str(), found(&result, "twin").parts.artist), ("other", 1));
    assert_eq!(result.from.track_id, "out");
}

#[test]
fn an_energy_boost_counts_as_a_good_key_when_going_up() {
    // A minor (8A) to B minor (10A) is a whole tone up the wheel.
    let boost = facts("boost", 124.0, key(11, Mode::Minor), 0.75);
    let mut r = request(outgoing(), vec![boost]);
    r.options.max_shift_semitones = 0;
    let plain = suggest(&r).unwrap().suggestions[0].clone();
    assert_eq!((plain.key.relation, plain.key.steps), (Relation::EnergyBoost, Some(2)));
    r.options.direction = Direction::Up;
    let up = suggest(&r).unwrap().suggestions[0].clone();
    assert!(plain.parts.key > 0.2 && up.parts.key == 0.2, "{} {}", plain.parts.key, up.parts.key);
    assert!(up.transition.reason.contains("energy boost +2"), "{}", up.transition.reason);
}

#[test]
fn skipped_tracks_keep_input_order_and_codes() {
    let out = outgoing();
    let mut again = out.clone();
    again.track.track_id = "same-audio".into();
    let first = facts("first", 124.0, None, 0.5);
    let mut copy = first.clone();
    copy.track.track_id = "copy".into();
    let mut pending = facts("pending", 124.0, None, 0.5);
    pending.stems = Stems { state: StemState::Pending, model_id: None };
    let mut r = request(out, vec![again, first, copy, pending]);
    r.options.require_stems = true;
    let result = suggest(&r).unwrap();
    let skipped: Vec<(&str, SkipCode)> = result.skipped.iter().map(|s| (s.track.track_id.as_str(), s.code)).collect();
    assert_eq!(skipped, [("same-audio", SkipCode::Current), ("copy", SkipCode::Duplicate), ("pending", SkipCode::StemsMissing)]);
    assert_eq!(result.suggestions.len(), 1);
}

#[test]
fn transition_kinds_follow_stems_keys_and_tempo() {
    // Too far in tempo to blend: a cut on the downbeat.
    let far = facts("far", 170.0, key(9, Mode::Minor), 0.6);
    // No stems on the candidate: only a plain fade.
    let mut plain = facts("plain", 124.0, key(9, Mode::Minor), 0.6);
    plain.stems = Stems { state: StemState::Absent, model_id: None };
    // A sung outgoing stretch and a key that fits: its band goes under the singer, or its own singer teases in.
    let close = facts("close", 124.0, key(9, Mode::Minor), 0.6);
    let result = suggest(&request(outgoing(), vec![far, plain, close])).unwrap();
    let far = found(&result, "far");
    assert_eq!((far.parts.tempo, far.transition.kind, far.transition.bars), (1.0, TransitionKind::Cut, 0));
    assert!(far.transition.reason.starts_with("Cut on the downbeat: too far apart in tempo;"), "{}", far.transition.reason);
    let plain = found(&result, "plain");
    assert_eq!((plain.transition.kind, plain.transition.bars), (TransitionKind::Fade, 8));
    assert!(plain.transition.reason.starts_with("Fade over 8 bars: stems not split; same key, same tempo, energy level."), "{}", plain.transition.reason);
    let close = found(&result, "close");
    // fit 1, far 0: tease 1.25 beats swap 1 and drop 0.35.
    assert_eq!(close.transition.kind, TransitionKind::Tease);
    let mut subtle = request(outgoing(), vec![facts("close", 124.0, key(9, Mode::Minor), 0.6)]);
    subtle.options.bold = Bold::Subtle;
    assert_eq!(suggest(&subtle).unwrap().suggestions[0].transition.kind, TransitionKind::Swap);
    for s in &result.suggestions {
        assert!(s.transition.reason.chars().count() <= 120);
    }
}

#[test]
fn unknown_keys_and_sections_without_voice_facts() {
    let mut vague = facts("vague", 124.0, None, 0.6);
    for s in &mut vague.sections {
        s.has_voice = None;
    }
    let result = suggest(&request(outgoing(), vec![vague])).unwrap();
    let vague = &result.suggestions[0];
    assert_eq!((vague.key.relation, vague.key.from_camelot.as_ref(), vague.parts.key), (Relation::Unknown, None, 0.5));
    // A section the analysis could not hear a voice in counts as 0.6 sung.
    assert_eq!(vague.vocal.incoming_sung, 0.6);
    assert!(vague.transition.reason.contains("key unknown"));
}

fn forty() -> SuggestRequest {
    let set: Vec<Facts> = (0..40u8)
        .map(|i| facts(&format!("t{i}"), 100.0 + f64::from(i % 9) * 4.0, if i % 7 == 0 { None } else { key(i % 12, if i % 2 == 0 { Mode::Minor } else { Mode::Major }) }, 0.3 + f64::from(i % 6) * 0.1))
        .collect();
    let mut r = request(outgoing(), set);
    r.options.limit = 200;
    r
}

fn fnv(data: &[u8]) -> u64 {
    data.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

// The same bytes on every platform: this constant is checked on WSL and on Windows.
#[test]
fn the_bytes_do_not_depend_on_the_platform() {
    let hash = fnv(&serde_json::to_vec(&suggest(&forty()).unwrap()).unwrap());
    println!("suggest determinism hash {hash:016x}");
    assert_eq!(hash, 0x16b2_a802_199f_a585);
}

#[test]
fn the_same_request_gives_the_same_bytes_and_order_only_breaks_ties() {
    let r = forty();
    let mut reversed = r.clone();
    reversed.candidates.reverse();
    let (a, b) = (suggest(&r).unwrap(), suggest(&reversed).unwrap());
    assert_eq!(a.suggestions.len(), 40);
    for s in &a.suggestions {
        assert_eq!(s.score, found(&b, &s.track.track_id).score);
    }
    assert!(a.suggestions.windows(2).all(|w| w[0].score >= w[1].score));
    let mut limited = r;
    limited.options.limit = 3;
    let top = suggest(&limited).unwrap();
    assert_eq!(top.suggestions, a.suggestions[..3]);
    assert_valid(&validator("automix-suggestions"), &serde_json::to_value(&a).unwrap(), "suggestions");
    assert_valid(&validator("automix-suggest-request"), &serde_json::to_value(&limited).unwrap(), "suggest request");
}

#[test]
fn a_request_outside_the_schema_is_refused() {
    let mut r = request(outgoing(), vec![facts("a", 120.0, None, 0.5)]);
    r.options.limit = 0;
    assert!(matches!(suggest(&r), Err(Error::Request(_))));
    let mut r = request(outgoing(), vec![facts("a", 12.0, None, 0.5)]);
    assert!(matches!(suggest(&r), Err(Error::Request(_))));
    r.candidates[0].bpm = 120.0;
    r.candidates[0].track_hash = "XYZ".into();
    assert!(matches!(suggest(&r), Err(Error::Request(_))));
}
