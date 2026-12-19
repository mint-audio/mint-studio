//! Checks an arrangement against the tracks and the decks without building any command.
use crate::clock::Clock;
use crate::compile::CompileOptions;
use crate::types::{Arrangement, Code, Diagnostic, Severity, Song, Stem, StemState, Track};
use std::collections::BTreeSet;

const EPS: f64 = 1e-6;
const ENGINE_BPM: (f64, f64) = (20.0, 400.0);
const OWN_RATIO: (f64, f64) = (0.5, 2.0);
const RAMP_BEATS: (f64, f64) = (0.25, 512.0);

/// The decks each song gets, by song index; `None` when none is free.
pub(crate) struct Decks {
    pub deck: Vec<Option<u8>>,
    pub diagnostics: Vec<Diagnostic>,
}

/// Interval allocation: songs in start order, each on the lowest deck free for its whole interval.
pub(crate) fn allocate(a: &Arrangement, clock: &Clock, options: &CompileOptions) -> Decks {
    let lead = (options.load_lead_ms + options.margin_ms) / 1000.0;
    let mut order: Vec<usize> = (0..a.songs.len()).collect();
    order.sort_by(|x, y| a.songs[*x].at_beat.total_cmp(&a.songs[*y].at_beat).then(x.cmp(y)));
    let slots = options.slots(a.options.max_decks);
    let mut free = vec![f64::NEG_INFINITY; slots.len()];
    let mut result = Decks { deck: vec![None; a.songs.len()], diagnostics: Vec::new() };
    for (rank, i) in order.into_iter().enumerate() {
        let song = &a.songs[i];
        let start = clock.seconds(song.at_beat);
        let load = if rank == 0 { f64::NEG_INFINITY } else { start - lead };
        // A song that is not first cannot load before the set starts.
        let early = rank > 0 && load < -EPS;
        let whole = free.iter().position(|f| *f <= load + EPS);
        let chosen = whole.or_else(|| free.iter().position(|f| *f <= start + EPS));
        match (whole, chosen) {
            (Some(_), Some(d)) if !early => result.deck[i] = Some(slots[d].deck),
            (_, Some(d)) => {
                result.deck[i] = Some(slots[d].deck);
                result.diagnostics.push(
                    Diagnostic::new(Code::LoadLeadShort, Severity::Error, format!("song {} cannot be loaded {:.1} s before it starts", song.id, lead)).about(&song.id),
                );
            }
            _ => result.diagnostics.push(
                Diagnostic::new(Code::DecksExceeded, Severity::Error, format!("song {} finds no free deck among {}", song.id, slots.len())).about(&song.id),
            ),
        }
        if let Some(d) = chosen {
            free[d] = clock.seconds(song.end_beat());
        }
    }
    result
}

fn structural(a: &Arrangement) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    let mut lock = Vec::new();
    let mut bad = |message: String, id: &str| out.push(Diagnostic::new(Code::InvalidArrangement, Severity::Error, message).about(id));
    let mut seen = BTreeSet::new();
    let ids = a.songs.iter().map(|s| &s.id).chain(a.lanes.iter().map(|l| &l.id)).chain(a.parts.iter().map(|p| &p.id)).chain(a.transitions.iter().map(|t| &t.id));
    for id in ids {
        if !seen.insert(id.as_str()) {
            bad(format!("id {id} is used twice"), id);
        }
    }
    let song = |id: &str| a.songs.iter().position(|s| s.id == id);
    for lane in &a.lanes {
        match song(&lane.song) {
            None => bad(format!("lane {} names the missing song {}", lane.id, lane.song), &lane.id),
            Some(i) if a.songs[i].model_id.is_none() && lane.stem != Stem::Rest => {
                bad(format!("lane {} is the {} of song {}, which plays its full mix and has only a rest lane", lane.id, lane.stem.name(), lane.song), &lane.id);
            }
            Some(_) => {}
        }
    }
    for scene in &a.scenes {
        if song(&scene.song).is_none() {
            bad(format!("a scene names the missing song {}", scene.song), &scene.song);
        }
    }
    let mut by_start: Vec<usize> = (0..a.songs.len()).collect();
    by_start.sort_by(|x, y| a.songs[*x].at_beat.total_cmp(&a.songs[*y].at_beat).then(x.cmp(y)));
    for part in &a.parts {
        let Some(lane) = a.lanes.iter().find(|l| l.id == part.lane) else {
            bad(format!("part {} names the missing lane {}", part.id, part.lane), &part.id);
            continue;
        };
        if part.locked && !song(&lane.song).is_some_and(|i| a.songs[i].locked) {
            lock.push(Diagnostic::new(Code::LockConflict, Severity::Error, format!("part {} is locked but its song {} is not", part.id, lane.song)).about(&part.id));
        }
    }
    for t in &a.transitions {
        let (from, to) = (song(&t.from_song), song(&t.to_song));
        let (Some(from), Some(to)) = (from, to) else {
            bad(format!("transition {} names a missing song", t.id), &t.id);
            continue;
        };
        let place = |i: usize| by_start.iter().position(|j| *j == i);
        if place(from).map(|p| p + 1) != place(to) {
            bad(format!("transition {} joins songs that are not neighbours", t.id), &t.id);
        }
        if t.locked && !(a.songs[from].locked && a.songs[to].locked) {
            lock.push(Diagnostic::new(Code::LockConflict, Severity::Error, format!("transition {} is locked but its songs are not", t.id)).about(&t.id));
        }
    }
    for song in &a.songs {
        if song.at_beat < -EPS || song.end_beat() > a.total_beats + EPS {
            bad(format!("song {} lies outside the arrangement", song.id), &song.id);
        }
    }
    for part in a.parts.iter().filter(|p| p.at_beat < -EPS || p.at_beat + p.beats > a.total_beats + EPS) {
        bad(format!("part {} lies outside the arrangement", part.id), &part.id);
    }
    out.extend(lock);
    out
}

fn parts_inside(a: &Arrangement) -> Vec<Diagnostic> {
    let mut out = Vec::new();
    for part in &a.parts {
        let Some(song) = a.lanes.iter().find(|l| l.id == part.lane).and_then(|l| a.songs.iter().find(|s| s.id == l.song)) else {
            continue;
        };
        if part.at_beat < song.at_beat - EPS || part.at_beat + part.beats + part.fall > song.end_beat() + EPS {
            out.push(Diagnostic::new(Code::PartOutsideSong, Severity::Error, format!("part {} reaches outside song {}", part.id, song.id)).about(&part.id));
        }
    }
    out
}

fn tempo_map(a: &Arrangement) -> Option<Diagnostic> {
    let bad = |message: String| Some(Diagnostic::new(Code::InvalidArrangement, Severity::Error, message));
    if a.tempo.first().is_none_or(|p| p.beat != 0.0) {
        return bad("the tempo map must start at beat 0".into());
    }
    for pair in a.tempo.windows(2) {
        if !(pair[1].beat > pair[0].beat) {
            return bad("the tempo map must be in strictly rising beats".into());
        }
    }
    if a.tempo.iter().any(|p| !(p.bpm > 0.0)) {
        return bad("the tempo map holds a tempo that is not positive".into());
    }
    // A ramp of `r` beats counted at its target bpm covers r * (from + to) / (2 * to) mix beats.
    let runs_into_next = a.tempo.windows(3).any(|w| w[1].ramp_beats.is_some_and(|r| w[1].beat + r * (w[0].bpm + w[1].bpm) / (2.0 * w[1].bpm) > w[2].beat + EPS));
    if runs_into_next { bad("a tempo ramp runs into the next point".into()) } else { None }
}

fn tempo_limits(song: &Song, a: &Arrangement, clock: &Clock, own: f64) -> Option<Diagnostic> {
    let c = song.counting.value();
    let bpm_ok = |bpm: f64| {
        let played = bpm * c;
        (ENGINE_BPM.0..=ENGINE_BPM.1).contains(&played) && (OWN_RATIO.0..=OWN_RATIO.1).contains(&(played / own))
    };
    let mut bad = (!bpm_ok(clock.bpm_at(song.at_beat))).then(|| format!("song {} starts at a tempo its engine cannot play", song.id));
    for p in a.tempo.iter().filter(|p| p.beat >= song.at_beat && p.beat < song.end_beat()) {
        if !bpm_ok(p.bpm) {
            bad = Some(format!("song {} would play at a tempo its engine cannot reach after beat {}", song.id, p.beat));
        } else if p.ramp_beats.is_some_and(|r| !(RAMP_BEATS.0..=RAMP_BEATS.1).contains(&(r * c))) {
            bad = Some(format!("the tempo ramp at beat {} is outside what the engine takes on song {}", p.beat, song.id));
        }
    }
    bad.map(|m| Diagnostic::new(Code::TempoOutOfRange, Severity::Error, m).about(&song.id))
}

fn silent_gaps(a: &Arrangement) -> Vec<Diagnostic> {
    let mut order: Vec<&Song> = a.songs.iter().collect();
    order.sort_by(|x, y| x.at_beat.total_cmp(&y.at_beat));
    let mut reach = order.first().map_or(0.0, |s| s.at_beat);
    let mut out = Vec::new();
    for song in order {
        if song.at_beat > reach + EPS {
            out.push(Diagnostic::new(Code::NoFit, Severity::Warning, format!("nothing plays between beat {reach} and song {}", song.id)).about(&song.id));
        }
        reach = reach.max(song.end_beat());
    }
    out
}

/// Everything wrong with `a` for these tracks and decks: lock pinning, parts, tempo, stems and deck loading.
pub fn validate(a: &Arrangement, tracks: &[Track], options: &CompileOptions) -> Vec<Diagnostic> {
    let mut out = structural(a);
    out.extend(parts_inside(a));
    let map = tempo_map(a);
    let tempo_ok = map.is_none();
    out.extend(map);
    let clock = Clock::new(&a.tempo, options.sample_rate);
    for song in &a.songs {
        match tracks.iter().find(|t| t.track == song.track) {
            None => out.push(Diagnostic::new(Code::StemsMissing, Severity::Error, format!("song {} has no track in the library", song.id)).about(&song.id).of_track(&song.track)),
            Some(track) => {
                if song.model_id.is_some() && track.stems.state != StemState::Ready {
                    out.push(Diagnostic::new(Code::StemsMissing, Severity::Error, format!("the stems of song {} are not ready", song.id)).about(&song.id).of_track(&song.track));
                }
                if tempo_ok {
                    out.extend(tempo_limits(song, a, &clock, track.bpm));
                }
            }
        }
    }
    if tempo_ok {
        out.extend(allocate(a, &clock, options).diagnostics);
    }
    out.extend(silent_gaps(a));
    out
}
