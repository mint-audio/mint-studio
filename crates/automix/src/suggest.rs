//! Ranks what could follow the outgoing track, per `docs/automix.md` (Suggestions). Pure and seedless: the same request
//! gives the same suggestions byte for byte. The tempo, key and energy gaps are `order::gap`'s, the transition kind is
//! `arrange::scores` without luck, so a preview of the pair plays what the suggestion says.
use crate::arrange::{best_first, scores, Choice, Role};
use crate::error::Error;
use crate::facts::{first_bar, nominal_length, sung, voice_share};
use crate::order::{gap, Gap, Subject};
use crate::tune::{best_shift, counting, speed};
use crate::types::*;
use libm::log;

const MAX_CANDIDATES: usize = 20_000;
const MAX_LIMIT: u16 = 200;
const REASON_CHARS: usize = 120;
/// The stretch the vocal part looks at when the outgoing track's playhead is not given, and the candidate's opening.
const VOCAL_BARS: f64 = 16.0;

fn bad<T>(message: String) -> Result<T, Error> {
    Err(Error::Request(message))
}

fn hex64(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn model_id(text: &str) -> bool {
    let bytes = text.as_bytes();
    (1..=64).contains(&bytes.len())
        && (bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
        && bytes.iter().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+._-".contains(b))
}

fn bpm_ok(bpm: f64) -> bool {
    (20.0..=400.0).contains(&bpm)
}

fn check_facts(f: &Facts) -> Result<(), Error> {
    let name = &f.track.track_id;
    if f.track.plugin_id.is_empty() || f.track.track_id.is_empty() {
        return bad("a track reference needs a plugin_id and a track_id".into());
    }
    if !hex64(&f.track_hash) {
        return bad(format!("track {name} needs a track_hash of 64 lowercase hex digits"));
    }
    if !(f.duration_seconds > 0.0 && f.duration_seconds.is_finite()) || !bpm_ok(f.bpm) || !(2..=12).contains(&f.beats_per_bar) {
        return bad(format!("track {name} needs a duration, a bpm within 20–400 and 2–12 beats per bar"));
    }
    if f.key.is_some_and(|k| k.tonic > 11) || !(0.0..=1.0).contains(&f.energy) {
        return bad(format!("track {name} has a key tonic above 11 or an energy outside 0–1"));
    }
    match (&f.stems.state, &f.stems.model_id) {
        (StemState::Ready, None) => return bad(format!("track {name} has ready stems but no model_id")),
        (_, Some(id)) if !model_id(id) => return bad(format!("track {name} has a malformed model_id")),
        _ => {}
    }
    let section_ok = |s: &Section| s.start_beat >= 0.0 && s.end_beat >= 0.0 && s.energy.is_none_or(|e| (0.0..=1.0).contains(&e));
    if !f.sections.iter().all(section_ok) {
        return bad(format!("track {name} has a section with a negative beat or an energy outside 0–1"));
    }
    Ok(())
}

fn check(request: &SuggestRequest) -> Result<(), Error> {
    let o = &request.options;
    if !(1..=4).contains(&request.current.len()) {
        return bad("current holds 1 to 4 tracks".into());
    }
    if !(1..=MAX_CANDIDATES).contains(&request.candidates.len()) {
        return bad(format!("candidates holds 1 to {MAX_CANDIDATES} tracks"));
    }
    if !(1..=MAX_LIMIT).contains(&o.limit) || o.max_shift_semitones > 2 || o.master_bpm.is_some_and(|b| !bpm_ok(b)) {
        return bad("options need a limit of 1–200, max_shift_semitones of 0–2 and a master_bpm within 20–400".into());
    }
    for c in &request.current {
        if !(-12..=12).contains(&c.shift_semitones) || c.beat.is_some_and(|b| !(b >= 0.0 && b.is_finite())) {
            return bad(format!("current track {} needs a shift of −12…12 and a beat of at least 0", c.facts.track.track_id));
        }
        check_facts(&c.facts)?;
    }
    request.candidates.iter().try_for_each(check_facts)
}

/// Rounded to steps of `1 / scale`, half away from zero, for output only; never `-0`.
fn round(value: f64, scale: f64) -> f64 {
    (value * scale).round() / scale + 0.0
}

/// The Camelot number and whether the key is major (`B`), after a shift.
fn camelot(key: Key, shift: i64) -> (i64, bool) {
    let major = key.mode == Mode::Major;
    let m = i64::from(key.tonic) + if major { 0 } else { 3 } + shift;
    (((m.rem_euclid(12) * 7) % 12 + 7) % 12 + 1, major)
}

fn camelot_name((number, major): (i64, bool)) -> String {
    format!("{number}{}", if major { 'B' } else { 'A' })
}

/// The key relation of `from` (with its shift) and `to` (with its shift), with the Camelot fields.
fn key_fit(from: Option<Key>, from_shift: i64, to: Option<Key>, to_shift: i64) -> KeyFit {
    let (Some(from), Some(to)) = (from, to) else {
        return KeyFit { relation: Relation::Unknown, from_camelot: None, to_camelot: None, steps: None };
    };
    let (a, b) = (camelot(from, from_shift), camelot(to, to_shift));
    let around = (b.0 - a.0).rem_euclid(12);
    let steps = if around > 6 { around - 12 } else { around };
    let same_letter = a.1 == b.1;
    let relation = match (steps, same_letter) {
        (0, true) => Relation::Same,
        (0, false) => Relation::Relative,
        (1 | -1, true) => Relation::Adjacent,
        (1 | -1, false) => Relation::Diagonal,
        (2 | -5, true) => Relation::EnergyBoost,
        _ => Relation::Far,
    };
    KeyFit { relation, from_camelot: Some(camelot_name(a)), to_camelot: Some(camelot_name(b)), steps: Some(steps as i8) }
}

fn energy_gap(direction: Direction, delta: f64, g: &Gap) -> f64 {
    let up = |d: f64| {
        if d < 0.05 {
            ((0.05 - d) / 0.25).min(1.0)
        } else if d > 0.3 {
            ((d - 0.3) / 0.3).min(1.0)
        } else {
            0.0
        }
    };
    match direction {
        Direction::Any => g.force,
        Direction::Keep => (delta.abs() / 0.25).min(1.0),
        Direction::Up => up(delta),
        Direction::Down => up(-delta),
    }
}

fn kind_name(kind: TransitionKind) -> &'static str {
    match kind {
        TransitionKind::Swap => "Swap",
        TransitionKind::Tease => "Tease",
        TransitionKind::Drop => "Drop",
        TransitionKind::Fade => "Fade",
        TransitionKind::Cut => "Cut",
    }
}

fn bars_of(kind: TransitionKind) -> u8 {
    Role::of(kind).bars() as u8
}

fn signed(value: i64) -> String {
    if value < 0 { format!("\u{2212}{}", -value) } else { format!("+{value}") }
}

/// Cut at the last space that keeps the line within `REASON_CHARS`, never inside a word.
fn truncate(line: String) -> String {
    let chars: Vec<char> = line.chars().collect();
    if chars.len() <= REASON_CHARS {
        return line;
    }
    let end = if chars[REASON_CHARS] == ' ' { REASON_CHARS } else { chars[..REASON_CHARS].iter().rposition(|c| *c == ' ').unwrap_or(REASON_CHARS) };
    chars[..end].iter().collect::<String>().trim_end_matches([' ', ',', ';', ':']).to_string()
}

struct Why<'a> {
    kind: TransitionKind,
    stems: bool,
    key: &'a KeyFit,
    shift: i64,
    change_percent: f64,
    counting: Counting,
    delta: f64,
}

fn reason(w: &Why) -> String {
    let why = match w.kind {
        TransitionKind::Swap => "its band under your singer",
        TransitionKind::Tease => "its singer over your band",
        TransitionKind::Drop => "in on the drop",
        TransitionKind::Fade if w.stems => "a long blend",
        TransitionKind::Fade => "stems not split",
        TransitionKind::Cut => "too far apart in tempo",
    };
    let mut key = match (w.key.relation, w.key.steps) {
        (Relation::Same, _) => "same key".to_string(),
        (Relation::Relative, _) => "relative key".to_string(),
        (Relation::Adjacent, Some(1)) => "one step up the wheel".to_string(),
        (Relation::Adjacent, _) => "one step down the wheel".to_string(),
        (Relation::Diagonal, _) => "one step across the wheel".to_string(),
        (Relation::EnergyBoost, Some(2)) => "energy boost +2".to_string(),
        (Relation::EnergyBoost, _) => "energy boost +7".to_string(),
        (Relation::Far, _) => "keys clash".to_string(),
        (Relation::Unknown, _) => "key unknown".to_string(),
    };
    if w.shift != 0 {
        key.push_str(&format!(" pitched {}", signed(w.shift)));
    }
    let mut tempo = if w.change_percent.abs() < 0.05 {
        "same tempo".to_string()
    } else {
        format!("{:.1}% {}", w.change_percent.abs(), if w.change_percent > 0.0 { "faster" } else { "slower" })
    };
    match w.counting {
        Counting::Half => tempo.push_str(", counted half-time"),
        Counting::Two => tempo.push_str(", counted double-time"),
        Counting::One => {}
    }
    let energy = if w.delta.abs() < 0.05 {
        "energy level"
    } else if w.delta > 0.0 {
        "energy up"
    } else {
        "energy down"
    };
    let head = match w.kind {
        TransitionKind::Cut => "Cut on the downbeat".to_string(),
        kind => format!("{} over {} bars", kind_name(kind), bars_of(kind)),
    };
    truncate(format!("{head}: {why}; {key}, {tempo}, {energy}."))
}

/// The outgoing track as `suggest` scores against it.
struct Outgoing<'a> {
    facts: &'a Facts,
    shift: i64,
    master: f64,
    /// Sung share of the stretch still to play.
    sung_now: f64,
    /// Sung share of the whole track.
    sung_all: f64,
}

impl<'a> Outgoing<'a> {
    fn new(current: &'a Current, master: f64) -> Self {
        let f = &current.facts;
        let length = nominal_length(f.duration_seconds, f.bpm);
        let from = current.beat.unwrap_or_else(|| (length - VOCAL_BARS * f64::from(f.beats_per_bar)).max(0.0));
        Outgoing { facts: f, shift: i64::from(current.shift_semitones), master, sung_now: voice_share(&f.sections, from, length), sung_all: sung(&f.sections, length) }
    }

    /// As `order::gap` sees it: playing at the master tempo.
    fn subject(&self) -> Subject<'a> {
        Subject { bpm: self.master, key: self.facts.key, energy: self.facts.energy, sung: self.sung_all, artist: self.facts.artist.as_deref().unwrap_or("") }
    }
}

/// One candidate scored against the outgoing track, before ranking and rounding.
struct Scored {
    score: f64,
    suggestion: Suggestion,
}

fn score(o: &Outgoing, c: &Facts, max_shift: i64, options: &SuggestOptions, artists: &[&str]) -> Scored {
    let f = o.facts;
    let length = nominal_length(c.duration_seconds, c.bpm);
    let bpb = f64::from(c.beats_per_bar);
    let first = first_bar(c.downbeat_index, c.beats_per_bar) as f64;
    let to_sung = sung(&c.sections, length);
    let subject = Subject { bpm: c.bpm, key: c.key, energy: c.energy, sung: to_sung, artist: c.artist.as_deref().unwrap_or("") };
    // Tempo and key as the candidate's own track; how hard it hits at the master tempo, where it will play.
    let g = Gap { force: gap(&o.subject(), &Subject { bpm: o.master, ..subject }).force, ..gap(&o.subject(), &subject) };
    let counting = counting(o.master, c.bpm);
    let r = speed(o.master, c.bpm);

    let (shift, agreement) = match (f.key, c.key) {
        (Some(a), Some(b)) => {
            let (shift, value) = best_shift(a, o.shift, b, max_shift);
            (shift, Some(value))
        }
        _ => (0, None),
    };
    let key = key_fit(f.key, o.shift, c.key, shift);
    let key_gap = agreement.map_or(0.5, |a| ((1.0 - a - 0.15) / 0.6).clamp(0.0, 1.0));
    let key_gap = if options.direction == Direction::Up && key.relation == Relation::EnergyBoost { key_gap.min(0.2) } else { key_gap };
    let delta = c.energy - f.energy;
    let energy = energy_gap(options.direction, delta, &g);
    let incoming = voice_share(&c.sections, first, first + VOCAL_BARS * bpb);
    let fit = agreement.unwrap_or(0.3);
    let vocal = (o.sung_now / 0.5).min(1.0) * (incoming / 0.5).min(1.0) * (0.5 + 0.5 * (1.0 - fit));
    let artist = u8::from(c.artist.as_deref().is_some_and(|a| artists.contains(&a)));
    let tempo = g.speed;
    let total = (0.35 * tempo + 0.30 * key_gap + 0.20 * energy + 0.15 * vocal + 0.1 * f64::from(artist)).max(0.8 * tempo).max(0.6 * key_gap);
    let score = 1.0 - total.min(1.0);

    let stems = f.stems.state == StemState::Ready && c.stems.state == StemState::Ready;
    let kind = if tempo >= 1.0 {
        TransitionKind::Cut
    } else {
        let choice = Choice { far: g.all(), fit: agreement, from_sung: o.sung_all, to_sung, strained: log(r).abs() > 0.13, bold: options.bold };
        let allowed = scores(&choice, None, [0.0; 4]).into_iter().filter(|(_, role)| stems || *role == Role::Fade).collect();
        best_first(allowed).first().and_then(|role| role.kind()).unwrap_or(TransitionKind::Fade)
    };
    let change_percent = round((r - 1.0) * 100.0, 10.0);
    let reason = reason(&Why { kind, stems, key: &key, shift, change_percent, counting, delta });
    Scored {
        score,
        suggestion: Suggestion {
            rank: 0,
            track: c.track.clone(),
            track_hash: c.track_hash.clone(),
            score: round(score, 1000.0),
            parts: ScoreParts { tempo: round(tempo, 1000.0), key: round(key_gap, 1000.0), energy: round(energy, 1000.0), vocal: round(vocal, 1000.0), artist },
            counting,
            shift_semitones: shift as i8,
            tempo: TempoFit { own_bpm: c.bpm, change_percent },
            key,
            energy: EnergyFit { delta: round(delta, 1000.0) },
            vocal: VocalFit { outgoing_sung: round(o.sung_now, 1000.0), incoming_sung: round(incoming, 1000.0) },
            transition: TransitionAdvice { kind, bars: bars_of(kind), reason },
        },
    }
}

/// Ranks the candidates to follow the last track of `current`. `Error::Request` only when the request breaks its schema.
pub fn suggest(request: &SuggestRequest) -> Result<Suggestions, Error> {
    check(request)?;
    let options = &request.options;
    let last = &request.current[request.current.len() - 1];
    let master = options.master_bpm.unwrap_or(last.facts.bpm);
    let outgoing = Outgoing::new(last, master);
    let artists: Vec<&str> = request.current.iter().filter_map(|c| c.facts.artist.as_deref()).collect();
    let is_current = |c: &Facts| request.current.iter().any(|p| p.facts.track == c.track || p.facts.track_hash == c.track_hash);

    let mut skipped = Vec::new();
    let mut scored: Vec<Scored> = Vec::new();
    for (i, c) in request.candidates.iter().enumerate() {
        let code = if is_current(c) {
            Some(SkipCode::Current)
        } else if request.candidates[..i].iter().any(|e| e.track_hash == c.track_hash) {
            Some(SkipCode::Duplicate)
        } else if options.require_stems && c.stems.state != StemState::Ready {
            Some(SkipCode::StemsMissing)
        } else {
            None
        };
        match code {
            Some(code) => skipped.push(Skipped { track: c.track.clone(), code }),
            None => scored.push(score(&outgoing, c, i64::from(options.max_shift_semitones), options, &artists)),
        }
    }
    // A stable sort keeps the input order among equal scores.
    scored.sort_by(|a, b| b.score.total_cmp(&a.score));
    let suggestions = scored
        .into_iter()
        .take(usize::from(options.limit))
        .zip(1u32..)
        .map(|(s, rank)| Suggestion { rank, ..s.suggestion })
        .collect();
    Ok(Suggestions { schema_version: SchemaVersion, from: last.facts.track.clone(), master_bpm: master, suggestions, skipped })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(tonic: u8, mode: Mode) -> Key {
        Key { tonic, mode }
    }

    #[test]
    fn camelot_numbers_follow_the_wheel() {
        assert_eq!(camelot_name(camelot(key(0, Mode::Major), 0)), "8B");
        assert_eq!(camelot_name(camelot(key(9, Mode::Minor), 0)), "8A");
        assert_eq!(camelot_name(camelot(key(7, Mode::Major), 0)), "9B");
        assert_eq!(camelot_name(camelot(key(5, Mode::Major), 0)), "7B");
        assert_eq!(camelot_name(camelot(key(0, Mode::Major), 1)), "3B");
    }

    #[test]
    fn relations_and_moves() {
        let c = Some(key(0, Mode::Major));
        let rel = |to: Option<Key>, shift: i64| {
            let fit = key_fit(c, 0, to, shift);
            (fit.relation, fit.steps)
        };
        assert_eq!(rel(Some(key(0, Mode::Major)), 0), (Relation::Same, Some(0)));
        assert_eq!(rel(Some(key(9, Mode::Minor)), 0), (Relation::Relative, Some(0)));
        assert_eq!(rel(Some(key(7, Mode::Major)), 0), (Relation::Adjacent, Some(1)));
        assert_eq!(rel(Some(key(5, Mode::Major)), 0), (Relation::Adjacent, Some(-1)));
        assert_eq!(rel(Some(key(4, Mode::Minor)), 0), (Relation::Diagonal, Some(1)));
        assert_eq!(rel(Some(key(2, Mode::Major)), 0), (Relation::EnergyBoost, Some(2)));
        assert_eq!(rel(Some(key(1, Mode::Major)), 0), (Relation::EnergyBoost, Some(-5)));
        assert_eq!(rel(Some(key(6, Mode::Major)), 0), (Relation::Far, Some(6)));
        assert_eq!(rel(Some(key(0, Mode::Major)), 7), (Relation::Adjacent, Some(1)));
        assert_eq!(rel(None, 0), (Relation::Unknown, None));
    }

    #[test]
    fn reasons_stay_short_and_whole_words() {
        let long = "word ".repeat(40);
        let cut = truncate(long);
        assert!(cut.chars().count() <= REASON_CHARS && cut.ends_with("word"), "{cut}");
        let key = KeyFit { relation: Relation::Diagonal, from_camelot: Some("8A".into()), to_camelot: Some("9B".into()), steps: Some(1) };
        let line = reason(&Why { kind: TransitionKind::Swap, stems: true, key: &key, shift: -2, change_percent: 12.3, counting: Counting::Two, delta: -0.4 });
        assert!(line.chars().count() <= REASON_CHARS, "{line}");
        assert!(line.starts_with("Swap over 4 bars: its band under your singer; one step across the wheel pitched \u{2212}2, 12.3% faster"), "{line}");
        assert!(!line.ends_with(' '));
        let cut = reason(&Why { kind: TransitionKind::Cut, stems: false, key: &KeyFit { relation: Relation::Unknown, from_camelot: None, to_camelot: None, steps: None }, shift: 0, change_percent: 0.0, counting: Counting::One, delta: 0.01 });
        assert_eq!(cut, "Cut on the downbeat: too far apart in tempo; key unknown, same tempo, energy level.");
    }
}
