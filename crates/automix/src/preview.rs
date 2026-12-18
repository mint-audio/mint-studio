//! Plans a transition preview: only the change from one track into the next, per `docs/automix.md` (Transition preview).
//! The kind and shift default to what `suggest` gives the pair, so a pre-listen plays what the suggestion said; the
//! songs, lanes, parts and tempo map are made exactly as `plan` makes them.
use crate::arrange::{find_landing, layout, Item, Need, Role};
use crate::error::Error;
use crate::facts::{beat_length, first_bar, grid_reliable};
use crate::order::{gap, Subject};
use crate::pick::{pick, EIGHT};
use crate::plan::{emit, finish, glide, subject, FAR};
use crate::rng::Rng;
use crate::suggest::suggest;
use crate::tune::{common_tempo, counting};
use crate::types::*;

fn bad<T>(message: impl Into<String>) -> Result<T, Error> {
    Err(Error::Preview(message.into()))
}

/// The schema's ranges for `request.preview`.
fn check(p: &Preview) -> Result<(), Error> {
    let beat_ok = |beat: Option<f64>| beat.is_none_or(|b| b >= 0.0 && b.is_finite());
    let ok = (1..=16).contains(&p.lead_bars)
        && (1..=16).contains(&p.tail_bars)
        && p.shift_semitones.is_none_or(|s| (-2..=2).contains(&s))
        && p.master_bpm.is_none_or(|b| (20.0..=400.0).contains(&b))
        && beat_ok(p.from_beat)
        && beat_ok(p.to_beat);
    if ok {
        Ok(())
    } else {
        Err(Error::Request("preview needs lead_bars 1–16, tail_bars 1–16, a shift of −2…2, a master_bpm of 20–400 and beats of at least 0".into()))
    }
}

/// The bar start of a track nearest a track beat.
fn snap(beat: f64, first: i64, bpb: i64) -> i64 {
    first + libm::round((beat - first as f64) / bpb as f64) as i64 * bpb
}

/// What `suggest` gives `to` after `from` at the master tempo: the kind and the shift a suggestion of the pair shows.
fn suggested(from: &Track, to: &Track, master: f64, bold: Bold) -> Result<(TransitionKind, i8), Error> {
    let request = SuggestRequest {
        schema_version: SchemaVersion,
        current: vec![Current { facts: Facts::of(from), shift_semitones: 0, beat: None }],
        candidates: vec![Facts::of(to)],
        options: SuggestOptions { limit: 1, direction: Direction::Any, bold, max_shift_semitones: 2, require_stems: false, master_bpm: Some(master) },
    };
    match suggest(&request)?.suggestions.first() {
        Some(s) => Ok((s.transition.kind, s.shift_semitones)),
        None => bad("from and to are the same recording"),
    }
}

/// Where the change starts in `from`: its last outro if it leaves the lead before it and the change after it, else the
/// last four-bar phrase that leaves the change before the end.
fn from_landing(from: &Track, p: &Preview, length: f64, change: f64) -> Result<i64, Error> {
    let first = first_bar(from.downbeat_index, from.beats_per_bar);
    let own_bpb = i64::from(from.beats_per_bar);
    let fits = |beat: i64| beat >= 0 && beat as f64 + change <= length;
    if let Some(beat) = p.from_beat {
        let beat = snap(beat, first, own_bpb);
        return if fits(beat) { Ok(beat) } else { bad(format!("from_beat {beat} leaves no room for the change in {}", from.track.track_id)) };
    }
    let outro = from.sections.iter().filter(|s| s.kind == SectionKind::Outro).max_by(|a, b| a.start_beat.total_cmp(&b.start_beat));
    if let Some(beat) = outro.map(|s| snap(s.start_beat, first, own_bpb)).filter(|beat| *beat >= i64::from(p.lead_bars) * own_bpb && fits(*beat)) {
        return Ok(beat);
    }
    let phrase = 4 * own_bpb;
    if !fits(first) {
        return bad(format!("{} is too short for the change", from.track.track_id));
    }
    let k = libm::floor((length - change - first as f64) / phrase as f64) as i64;
    Ok(first + k * phrase)
}

/// Where `to` stands when the change is over: the given beat on its bar, or where `plan` would land it with stay short.
fn to_landing(to: &Track, p: &Preview, length: f64, before: f64, after: f64, rng: &mut Rng) -> Result<i64, Error> {
    let own_bpb = i64::from(to.beats_per_bar);
    if let Some(beat) = p.to_beat {
        let beat = snap(beat, first_bar(to.downbeat_index, to.beats_per_bar), own_bpb);
        return if beat as f64 >= before && beat as f64 + after <= length { Ok(beat) } else { bad(format!("to_beat {beat} leaves no room for the change in {}", to.track.track_id)) };
    }
    let picks = pick(to, length, rng);
    // find_landing keeps eight bars after the landing; the tail needs only what is beyond them.
    let need = Need { before, after: (after - (EIGHT * own_bpb) as f64).max(0.0) };
    match find_landing(own_bpb, length, &picks, Stay::Short, &need) {
        Some(landing) => Ok(landing.beat),
        None => bad(format!("{} has no landing with room for the change and the tail", to.track.track_id)),
    }
}

/// `plan` for a request with `preview`: two songs, one transition, `preview: true`.
pub(crate) fn plan_preview(request: &Request, p: &Preview) -> Result<Arrangement, Error> {
    check(p)?;
    let tracks = &request.tracks;
    if tracks.len() != 2 || tracks[0].track != p.from || tracks[1].track != p.to {
        return bad("tracks must be exactly preview.from then preview.to");
    }
    if request.options.max_decks < 2 {
        return bad("a preview needs max_decks of at least 2");
    }
    for t in tracks {
        if t.stems.state != StemState::Ready {
            return bad(format!("the stems of {} are not ready", t.track.track_id));
        }
        if !grid_reliable(t) {
            return bad(format!("the beat grid of {} does not match its tempo", t.track.track_id));
        }
    }
    let (from, to) = (&tracks[0], &tracks[1]);
    let master = p.master_bpm.unwrap_or(from.bpm);
    let (kind, shift) = match (p.kind, p.shift_semitones) {
        (Some(kind), Some(shift)) => (kind, shift),
        (kind, shift) => {
            let (k, s) = suggested(from, to, master, request.options.bold)?;
            (kind.unwrap_or(k), shift.unwrap_or(s))
        }
    };
    let role = Role::of(kind);
    let bpb = i64::from(from.beats_per_bar);
    let lin = (role.bars() * bpb) as f64;
    let to_mix = common_tempo(&[master, to.bpm], &[Some(master), None])[1];
    let to_counting = counting(to_mix, to.bpm);
    let cv = to_counting.value();
    let (from_length, to_length) = (beat_length(from), beat_length(to));

    let from_beat = from_landing(from, p, from_length, lin)?;
    let start = (from_beat - i64::from(p.lead_bars) * bpb).max(0);
    let lead = (from_beat - start) as f64;
    let tail = (i64::from(p.tail_bars) * bpb) as f64;
    let mut rng = Rng::new(request.seed);
    let to_beat = to_landing(to, p, to_length, lin * cv, tail * cv, &mut rng)?;
    if lead <= 0.0 {
        return bad(format!("the change starts at beat {from_beat} of {}, leaving no lead to load {} in", from.track.track_id, to.track.track_id));
    }
    let lout = role.goes_out(lin).iter().map(|o| o.0).fold(0.0, f64::max);
    // The tail plays its first half and fades out over the second, as plan's last song fades.
    let ending = tail / 2.0;
    let mut items = vec![
        Item { track: 0, mix_bpm: master, shift: 0, counting: Counting::One, role_in: Role::Cut, role_out: role, lin: 0.0, lout, landing: start, body: lead, at: 0.0, t0: 0.0 },
        Item { track: 1, mix_bpm: to_mix, shift: i64::from(shift), counting: to_counting, role_in: role, role_out: Role::Ending, lin, lout: ending, landing: to_beat, body: tail - ending, at: 0.0, t0: 0.0 },
    ];
    layout(&mut items, 0.0);

    let mut diagnostics = Vec::new();
    let mut outgoing: Subject = subject(from, from_length);
    outgoing.bpm = master;
    let g = gap(&outgoing, &subject(to, to_length));
    if g.speed > FAR {
        diagnostics.push(Diagnostic::new(Code::TempoFar, Severity::Warning, format!("{} is far from {} in tempo", to.track.track_id, from.track.track_id)).of_track(&to.track));
    }
    let blind = matches!(kind, TransitionKind::Swap | TransitionKind::Tease) && (from.key.is_none() || to.key.is_none());
    if g.key > FAR || blind {
        diagnostics.push(Diagnostic::new(Code::KeyFar, Severity::Warning, format!("{} may clash with {} in key", to.track.track_id, from.track.track_id)).of_track(&to.track));
    }

    let mut arrangement = Arrangement {
        schema_version: SchemaVersion,
        id: format!("preview-{}", request.seed),
        revision: 1,
        parent_revision: None,
        seed: request.seed,
        options: request.options.clone(),
        beats_per_bar: from.beats_per_bar,
        tempo: glide(Vec::new(), &items, None),
        total_beats: lead + lin + tail,
        songs: Vec::new(),
        lanes: Vec::new(),
        parts: Vec::new(),
        transitions: Vec::new(),
        scenes: Vec::new(),
        excluded: Vec::new(),
        diagnostics: Vec::new(),
        preview: true,
    };
    emit(&mut arrangement, &items, tracks, 0.0, None, &mut Vec::new());
    finish(&mut arrangement, request, diagnostics);
    Ok(arrangement)
}
