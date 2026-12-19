//! Plans an arrangement: which tracks, in which order, where each lands, how it goes into the next.
//!
//! The order and the choice of changes follow Mint `services/mix-rs/src/{order,arrange}.rs` (see `order.rs`, `arrange.rs`,
//! PORTING.md); the timeline, locks and tempo map are Studio's own.
use crate::arrange::{find_landing, layout, ranked, Item, Need, Role, Side};
use crate::clock::Clock;
use crate::compile::{CompileOptions, Playback};
use crate::error::Error;
use crate::facts::{beat_length, grid_reliable, sung};
use crate::order::{best, gap, Order, Subject};
use crate::pick::pick;
use crate::rng::Rng;
use crate::tune::{common_key, common_tempo, counting};
use crate::types::*;
use crate::validate::validate;

/// Further apart than this, a pair is worth a warning.
pub(crate) const FAR: f64 = 0.75;
const TITLE_CHARS: usize = 120;
/// The rate the planner checks its own output at; the tempo map does not depend on it beyond block rounding.
const PLAN_RATE: u32 = 48_000;

struct Candidate {
    index: usize,
    length: f64,
}

fn check_request(request: &Request) -> Result<(), Error> {
    let bad = |message: String| Err(Error::Request(message));
    if request.options.max_decks == 0 {
        return bad("options.max_decks must be at least 1".into());
    }
    let mut seen: Vec<&TrackRef> = Vec::new();
    for t in &request.tracks {
        let name = &t.track.track_id;
        if seen.contains(&&t.track) {
            return bad(format!("track {name} is listed twice"));
        }
        seen.push(&t.track);
        if t.beats.len() < 2 || t.beats.windows(2).any(|w| !(w[1] > w[0])) {
            return bad(format!("track {name} needs at least two rising beats"));
        }
        if !(t.bpm > 0.0) || !(t.duration_seconds > 0.0) || t.beats_per_bar == 0 {
            return bad(format!("track {name} needs a tempo, a duration and beats per bar"));
        }
        if t.stems.state == StemState::Ready && t.stems.model_id.is_none() {
            return bad(format!("track {name} has ready stems but no model_id"));
        }
    }
    Ok(())
}

fn check_base(base: &Arrangement) -> Result<(), Error> {
    let bad = |message: String| Err(Error::Base(message));
    if base.preview {
        return bad("a transition preview is never a base".into());
    }
    let mut by_start: Vec<&Song> = base.songs.iter().collect();
    by_start.sort_by(|a, b| a.at_beat.total_cmp(&b.at_beat));
    let locked = |id: &str| base.songs.iter().any(|s| s.id == id && s.locked);
    for part in base.parts.iter().filter(|p| p.locked) {
        let song = base.lanes.iter().find(|l| l.id == part.lane).map(|l| l.song.as_str());
        if !song.is_some_and(locked) {
            return bad(format!("locked part {} needs its song locked", part.id));
        }
    }
    for t in base.transitions.iter().filter(|t| t.locked) {
        let place = |id: &str| by_start.iter().position(|s| s.id == id);
        if !(locked(&t.from_song) && locked(&t.to_song)) || place(&t.from_song).map(|p| p + 1) != place(&t.to_song) {
            return bad(format!("locked transition {} needs two locked neighbouring songs", t.id));
        }
    }
    Ok(())
}

pub(crate) fn subject<'a>(t: &'a Track, length: f64) -> Subject<'a> {
    Subject { bpm: t.bpm, key: t.key, energy: t.energy, sung: sung(&t.sections, length), artist: t.artist.as_deref().unwrap_or("") }
}

fn title(t: &Track) -> String {
    t.title.as_deref().filter(|s| !s.is_empty()).unwrap_or(&t.track.track_id).chars().take(TITLE_CHARS).collect()
}

fn next_id(taken: &mut Vec<String>, counter: &mut u32) -> String {
    loop {
        *counter += 1;
        let id = format!("s{counter}");
        if !taken.contains(&id) {
            taken.push(id.clone());
            return id;
        }
    }
}

/// The songs kept as they are, and where the new ones begin.
struct Anchor {
    end: f64,
    mix_bpm: f64,
    shift: i64,
    key: Option<Key>,
    energy: f64,
    sung: f64,
    bpb: u8,
    stems: bool,
}

/// Plans an arrangement for the request. The same request always gives the same arrangement.
pub fn plan(request: &Request) -> Result<Arrangement, Error> {
    check_request(request)?;
    if let Some(preview) = &request.preview {
        if request.base.is_some() {
            return Err(Error::Request("a preview request cannot carry a base".into()));
        }
        return crate::preview::plan_preview(request, preview);
    }
    if let Some(base) = &request.base {
        check_base(base)?;
    }
    let base = request.base.as_ref();
    let mut diagnostics: Vec<Diagnostic> = Vec::new();

    let locked: Vec<&Song> = base.map_or_else(Vec::new, |b| b.songs.iter().filter(|s| s.locked).collect());
    for song in &locked {
        // A locked song keeps what it plays: its stems must still be ready; a full-mix song needs only its track.
        if !request.tracks.iter().any(|t| t.track == song.track && (song.model_id.is_none() || t.stems.state == StemState::Ready)) {
            return Err(Error::LockedStemsNotReady(song.id.clone()));
        }
    }
    let excluded: Vec<TrackRef> = base.map_or_else(Vec::new, |b| b.excluded.clone());
    let mut candidates: Vec<Candidate> = Vec::new();
    for (index, t) in request.tracks.iter().enumerate() {
        if excluded.contains(&t.track) || locked.iter().any(|s| s.track == t.track) {
            continue;
        }
        if !grid_reliable(t) {
            diagnostics.push(Diagnostic::new(Code::GridUnreliable, Severity::Warning, format!("the beat grid of {} does not match its tempo, so it is left out", title(t))).of_track(&t.track));
            continue;
        }
        if t.stems.state != StemState::Ready {
            diagnostics.push(
                Diagnostic::new(Code::StemsMissing, Severity::Info, format!("the stems of {} are not split, so it plays its full mix and only cuts and fades", title(t))).of_track(&t.track),
            );
        }
        candidates.push(Candidate { index, length: beat_length(t) });
    }
    if candidates.is_empty() && locked.is_empty() {
        return Err(Error::NoUsableTrack);
    }

    // Everything locked stays exactly as it was; the new songs follow the last of it.
    let last_locked = locked.iter().copied().max_by(|a, b| a.end_beat().total_cmp(&b.end_beat()));
    let base_clock = base.map(|b| Clock::new(&b.tempo, PLAN_RATE));
    let anchor = last_locked.map(|song| {
        let track = request.tracks.iter().find(|t| t.track == song.track);
        let length = track.map_or(0.0, beat_length);
        Anchor {
            end: song.end_beat(),
            mix_bpm: base_clock.as_ref().map_or(120.0, |c| c.bpm_at(song.end_beat())),
            shift: i64::from(song.shift_semitones),
            key: track.and_then(|t| t.key),
            energy: track.map_or(0.5, |t| t.energy),
            sung: track.map_or(0.5, |t| sung(&t.sections, length)),
            bpb: base.map_or(4, |b| b.beats_per_bar),
            stems: song.model_id.is_some(),
        }
    });

    let mut rng = Rng::new(request.seed);
    let wanted = request.options.size.map_or(candidates.len(), |n| (n as usize).saturating_sub(locked.len()));
    let wanted = wanted.min(candidates.len());
    let subjects: Vec<Subject> = candidates.iter().map(|c| subject(&request.tracks[c.index], c.length)).collect();
    let mut pool: Vec<Subject> = Vec::new();
    if let Some(anchor) = &anchor {
        let artist = last_locked.and_then(|s| request.tracks.iter().find(|t| t.track == s.track)).and_then(|t| t.artist.as_deref()).unwrap_or("");
        pool.push(Subject { bpm: anchor.mix_bpm, key: anchor.key, energy: anchor.energy, sung: anchor.sung, artist });
    }
    pool.extend(subjects.iter().copied());
    let skip = usize::from(anchor.is_some());
    let chosen: Vec<usize> = if wanted == 0 {
        Vec::new()
    } else {
        let order = Order { vibe: request.options.vibe, lead: request.options.lead || anchor.is_some(), size: wanted + skip };
        best(&pool, order, &mut rng).into_iter().skip(skip).map(|i| i - skip).collect()
    };

    let mix_bpb = anchor.as_ref().map_or_else(|| chosen.first().map_or(4, |c| request.tracks[candidates[*c].index].beats_per_bar), |a| a.bpb);
    let mut arrangement = Arrangement {
        schema_version: SchemaVersion,
        id: base.map_or_else(|| format!("mix-{}", request.seed), |b| b.id.clone()),
        revision: base.map_or(1, |b| b.revision + 1),
        parent_revision: base.map(|b| b.revision),
        seed: request.seed,
        options: request.options.clone(),
        beats_per_bar: mix_bpb,
        tempo: Vec::new(),
        total_beats: 0.0,
        songs: Vec::new(),
        lanes: Vec::new(),
        parts: Vec::new(),
        transitions: Vec::new(),
        scenes: Vec::new(),
        excluded,
        diagnostics: Vec::new(),
        preview: false,
    };
    if let Some(base) = base {
        let kept = |id: &str| locked.iter().any(|s| s.id == id);
        arrangement.songs = locked.iter().map(|s| (*s).clone()).collect();
        arrangement.lanes = base.lanes.iter().filter(|l| kept(&l.song)).cloned().collect();
        let lanes: Vec<&str> = arrangement.lanes.iter().map(|l| l.id.as_str()).collect();
        arrangement.parts = base.parts.iter().filter(|p| lanes.contains(&p.lane.as_str())).cloned().collect();
        arrangement.transitions = base.transitions.iter().filter(|t| kept(&t.from_song) && kept(&t.to_song)).cloned().collect();
        arrangement.scenes = base.scenes.iter().filter(|s| kept(&s.song)).cloned().collect();
        let end = anchor.as_ref().map_or(0.0, |a| a.end);
        arrangement.tempo = base.tempo.iter().filter(|p| p.beat <= end).cloned().collect();
        arrangement.total_beats = locked.iter().map(|s| s.end_beat()).fold(0.0, f64::max);
    }

    // The tempo and the key shift of every new song, near its own and near its neighbours'.
    let mut own: Vec<f64> = Vec::new();
    let mut tempo_pin: Vec<Option<f64>> = Vec::new();
    let mut keys: Vec<Option<Key>> = Vec::new();
    let mut key_pin: Vec<Option<i64>> = Vec::new();
    if let Some(a) = &anchor {
        (own, tempo_pin, keys, key_pin) = (vec![a.mix_bpm], vec![Some(a.mix_bpm)], vec![a.key], vec![Some(a.shift)]);
    }
    for c in &chosen {
        let t = &request.tracks[candidates[*c].index];
        (own.push(t.bpm), tempo_pin.push(None), keys.push(t.key), key_pin.push(None));
    }
    let mix = common_tempo(&own, &tempo_pin);
    let shifts = common_key(&keys, &key_pin);

    let start = anchor.as_ref().map_or(0.0, |a| a.end);
    let mut items: Vec<Item> = Vec::new();
    let mut previous: Option<Side> = anchor.as_ref().map(|a| Side { subject: pool[0], shift: a.shift, mix_bpm: a.mix_bpm, stems: a.stems });
    let mut sides: Vec<Side> = Vec::new();
    for (k, c) in chosen.iter().enumerate() {
        let t = &request.tracks[candidates[*c].index];
        let (mix_bpm, shift) = (mix[k + skip], shifts[k + skip]);
        let side = Side { subject: subjects[*c], shift, mix_bpm, stems: t.stems.state == StemState::Ready };
        let counting = counting(mix_bpm, t.bpm);
        let cv = counting.value();
        let bpb = i64::from(t.beats_per_bar);
        let picks = pick(t, candidates[*c].length, &mut rng);
        let last = k + 1 == chosen.len();
        let roles = match (&previous, anchor.is_some() && items.is_empty()) {
            (None, _) => vec![Role::Opening],
            (Some(_), true) => vec![Role::Cut],
            (Some(from), false) => ranked(from, &side, items.last().map(|i| i.role_in), request.options.bold, &mut rng),
        };
        let after = (if last { 4 } else { 8 } * i64::from(mix_bpb)) as f64 * cv;
        let found = roles.iter().find_map(|role| {
            let lin = (role.bars() * i64::from(mix_bpb)) as f64;
            find_landing(bpb, candidates[*c].length, &picks, request.options.stay, &Need { before: lin * cv, after }).map(|landing| (*role, lin, landing))
        });
        let Some((role, lin, landing)) = found else {
            diagnostics.push(Diagnostic::new(Code::NoFit, Severity::Warning, format!("{} has no stretch long enough to play, so it is left out", title(t))).of_track(&t.track));
            continue;
        };
        if let Some(from) = &previous {
            let g = gap(&from.subject, &side.subject);
            if g.speed > FAR {
                diagnostics.push(Diagnostic::new(Code::TempoFar, Severity::Warning, format!("{} is far from the song before in tempo", title(t))).of_track(&t.track));
            }
            if g.key > FAR {
                diagnostics.push(Diagnostic::new(Code::KeyFar, Severity::Warning, format!("{} is far from the song before in key", title(t))).of_track(&t.track));
            }
        }
        items.push(Item {
            track: candidates[*c].index,
            mix_bpm,
            shift,
            counting,
            role_in: role,
            role_out: Role::Ending,
            lin,
            lout: 0.0,
            landing: landing.beat,
            body: (landing.wanted * bpb) as f64 / cv,
            at: 0.0,
            t0: 0.0,
        });
        previous = Some(side);
        sides.push(side);
    }
    for i in 0..items.len() {
        let (role_out, l) = items.get(i + 1).map_or((Role::Ending, (Role::Ending.bars() * i64::from(mix_bpb)) as f64), |n| (n.role_in, n.lin));
        items[i].role_out = role_out;
        items[i].lout = if request.tracks[items[i].track].stems.state == StemState::Ready { role_out.goes_out(l).iter().map(|o| o.0).fold(0.0, f64::max) } else { role_out.mix_goes_out(l).0 };
    }
    layout(&mut items, start);

    arrangement.tempo = glide(arrangement.tempo.clone(), &items, anchor.as_ref().map(|a| a.mix_bpm));
    if let Some(last) = items.last() {
        arrangement.total_beats = last.at + last.beats();
    }

    let mut taken: Vec<String> = base.map_or_else(Vec::new, |b| b.songs.iter().map(|s| s.id.clone()).collect());
    emit(&mut arrangement, &items, &request.tracks, start, last_locked.map(|s| s.id.clone()), &mut taken);
    arrangement.songs.sort_by(|a, b| a.at_beat.total_cmp(&b.at_beat));

    finish(&mut arrangement, request, diagnostics);
    Ok(arrangement)
}

/// Checks the planned arrangement as `compile` will, under the request's load lead, and stores every diagnostic.
pub(crate) fn finish(arrangement: &mut Arrangement, request: &Request, mut diagnostics: Vec<Diagnostic>) {
    let mut options = CompileOptions::new(PLAN_RATE, Playback::Live);
    options.load_lead_ms = request.options.load_lead_ms.unwrap_or(CompileOptions::DEFAULT_LOAD_LEAD_MS);
    diagnostics.extend(validate(arrangement, &request.tracks, &options));
    arrangement.diagnostics = diagnostics;
}

/// The tempo map after `tempo`: each change glides to the next song's tempo while the next song comes in. `now` is the
/// tempo already playing when the first item starts.
pub(crate) fn glide(mut tempo: Vec<TempoPoint>, items: &[Item], mut now: Option<f64>) -> Vec<TempoPoint> {
    for (i, item) in items.iter().enumerate() {
        match now {
            None => tempo.push(TempoPoint { beat: 0.0, bpm: item.mix_bpm, ramp_beats: None }),
            Some(b0) if (b0 - item.mix_bpm).abs() > 1e-9 => {
                let beat = if i == 0 { item.at } else { items[i - 1].t0 };
                let ramp = (item.lin > 0.0).then(|| item.lin * 2.0 * item.mix_bpm / (b0 + item.mix_bpm));
                tempo.push(TempoPoint { beat, bpm: item.mix_bpm, ramp_beats: ramp });
            }
            Some(_) => {}
        }
        now = Some(item.mix_bpm);
    }
    tempo
}

/// Adds the songs, lanes, parts, transitions and scenes of the placed items. `start` is where the first item comes in and
/// `previous_id` the song it comes in from; `taken` holds the song ids already in use.
pub(crate) fn emit(arrangement: &mut Arrangement, items: &[Item], tracks: &[Track], start: f64, mut previous_id: Option<String>, taken: &mut Vec<String>) {
    let mut counter = 0;
    for (i, item) in items.iter().enumerate() {
        let t = &tracks[item.track];
        let id = next_id(taken, &mut counter);
        arrangement.songs.push(Song {
            id: id.clone(),
            track: t.track.clone(),
            track_hash: t.track_hash.clone(),
            model_id: t.stems.model_id.clone().filter(|_| t.stems.state == StemState::Ready),
            at_beat: item.at,
            start_beat: item.start_beat(),
            beats: item.beats(),
            counting: item.counting,
            shift_semitones: item.shift as i8,
            locked: false,
            origin: Origin::Auto,
        });
        arrangement.scenes.push(Scene { at_beat: item.at, title: title(t), song: id.clone() });
        let l_out = items.get(i + 1).map_or(item.lout, |n| n.lin);
        // A full-mix song has one lane, `rest`, where a mix-only deck plays: the engine takes no other stem gain there.
        let (stems, into, out): (&[Stem], [(f64, f64); 4], [(f64, f64); 4]) = if t.stems.state == StemState::Ready {
            (&Stem::ALL, item.role_in.comes_in(item.lin), item.role_out.goes_out(l_out))
        } else {
            (&[Stem::Rest], [item.role_in.mix_comes_in(item.lin); 4], [item.role_out.mix_goes_out(l_out); 4])
        };
        for (k, stem) in stems.iter().enumerate() {
            let lane = format!("{id}-{}", stem.name());
            let at_beat = item.at + into[k].0;
            let end = item.t0 + out[k].0 - out[k].1;
            arrangement.lanes.push(Lane { id: lane.clone(), song: id.clone(), stem: *stem });
            arrangement.parts.push(Part {
                id: format!("{lane}-0"),
                lane,
                at_beat,
                beats: end - at_beat,
                gain: 1.0,
                rise: into[k].1,
                fall: out[k].1,
                muted: false,
                locked: false,
                origin: Origin::Auto,
            });
        }
        if let (Some(from), Some(kind)) = (&previous_id, item.role_in.kind()) {
            let before = if i == 0 { start } else { items[i - 1].t0 };
            arrangement.transitions.push(Transition {
                id: format!("t-{from}-{id}"),
                kind,
                from_song: from.clone(),
                to_song: id.clone(),
                at_beat: before,
                beats: item.lin,
                locked: false,
                origin: Origin::Auto,
            });
        }
        previous_id = Some(id);
    }
}
