//! Turns an arrangement into the engine commands that play it, per `docs/automix.md` (Compile) and `docs/engine-protocol.md`.
use crate::clock::Clock;
use crate::error::Error;
use crate::types::{Arrangement, Code, Diagnostic, Severity, Song, Stem, Track, TrackRef};
use crate::validate::{allocate, validate};
use libm::ceil;
use serde::Serialize;

/// A step of a gain ramp, in mix beats.
const GAIN_STEP: f64 = 0.25;
/// Where the engine's tempo ramps become too short to mean anything, in track beats.
const MIN_RAMP_BEATS: f64 = 0.25;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Playback {
    /// `at {deck, beat}`: the commands go out in a rolling window while the set plays.
    Live,
    /// `at {frame}`: the commands are the `script[]` of one `export.start`.
    Export,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CompileOptions {
    pub sample_rate: u32,
    pub mode: Playback,
    /// `output.state.load_lead_ms`: 3000 before the first measurement.
    pub load_lead_ms: f64,
    pub margin_ms: f64,
}

impl CompileOptions {
    pub const DEFAULT_LOAD_LEAD_MS: f64 = 3000.0;
    pub const DEFAULT_MARGIN_MS: f64 = 1000.0;

    pub fn new(sample_rate: u32, mode: Playback) -> Self {
        Self { sample_rate, mode, load_lead_ms: Self::DEFAULT_LOAD_LEAD_MS, margin_ms: Self::DEFAULT_MARGIN_MS }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
#[serde(untagged)]
pub enum At {
    Frame { frame: u64 },
    /// `beat` is a track beat of `deck`.
    Beat { deck: u8, beat: f64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Position {
    pub beat: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct CacheRef {
    pub track_hash: String,
    pub model_id: String,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct BeatGrid {
    pub beats: Vec<f64>,
    pub bpm: f64,
    pub downbeat_index: u32,
    pub beats_per_bar: u8,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct Ramp {
    pub beats: f64,
}

/// The engine commands automix uses; field order is the protocol's.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "cmd")]
pub enum Command {
    #[serde(rename = "deck.load")]
    Load { deck: u8, track: TrackRef, stems: CacheRef, beat_grid: BeatGrid, start: Position, prepare: bool },
    #[serde(rename = "deck.keylock")]
    Keylock { deck: u8, on: bool },
    #[serde(rename = "deck.pitch")]
    Pitch { deck: u8, semitones: f64 },
    #[serde(rename = "deck.tempo")]
    Tempo {
        deck: u8,
        bpm: f64,
        #[serde(skip_serializing_if = "Option::is_none")]
        ramp: Option<Ramp>,
    },
    #[serde(rename = "deck.play")]
    Play { deck: u8 },
    #[serde(rename = "deck.pause")]
    Pause { deck: u8 },
    #[serde(rename = "deck.eject")]
    Eject { deck: u8 },
    #[serde(rename = "deck.stem.gain")]
    StemGain { deck: u8, stem: Stem, gain: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct ScheduledCommand {
    /// `None` for commands that run when they arrive: the first song's setup and everything at beat 0 of a live set.
    pub at: Option<At>,
    /// `tag_of(arrangement id)` on every scheduled command, so `schedule.cancel {client, tag}` withdraws the plan.
    pub tag: Option<String>,
    pub command: Command,
}

/// The engine `tag` of the commands that play arrangement `id`: its characters outside the protocol's `A–Z a–z 0–9 . _ -`
/// become `_`, cut to 64.
pub fn tag_of(id: &str) -> String {
    let tag: String = id.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '_' }).take(64).collect();
    if tag.is_empty() {
        "plan".into()
    } else {
        tag
    }
}

/// An engine envelope: `{ v, seq, client: "automix", at?, tag?, cmd, … }`.
#[derive(Serialize)]
pub struct Wire<'a> {
    v: u8,
    seq: u64,
    client: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<&'a At>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tag: Option<&'a str>,
    #[serde(flatten)]
    command: &'a Command,
}

impl ScheduledCommand {
    /// The envelope to send; the sender owns `seq`.
    pub fn wire(&self, seq: u64) -> Wire<'_> {
        Wire { v: 1, seq, client: "automix", at: self.at.as_ref(), tag: self.tag.as_deref(), command: &self.command }
    }
}

// What happens first at one mix beat: a deck is freed before it is loaded, a song is set up before it plays, and the
// song that was playing is paused after the next one has been timed against it.
const PAUSE: u8 = 0;
const EJECT: u8 = 1;
const LOAD: u8 = 2;
const SETUP: u8 = 3;
const GAIN: u8 = 10;
const TEMPO: u8 = 11;
const PLAY: u8 = 12;

struct Planned {
    beat: f64,
    rank: u8,
    command: Command,
}

struct Scheduler<'a> {
    a: &'a Arrangement,
    clock: &'a Clock,
    options: &'a CompileOptions,
    decks: Vec<Option<u8>>,
}

impl Scheduler<'_> {
    /// The song a live command is timed against: the latest to start of those that are playing around `beat`.
    fn reference(&self, beat: f64) -> Option<(u8, &Song)> {
        let mut best: Option<(usize, &Song)> = None;
        for (i, song) in self.a.songs.iter().enumerate() {
            if song.at_beat < beat && beat <= song.end_beat() && best.is_none_or(|(_, b)| song.at_beat > b.at_beat) {
                best = Some((i, song));
            }
        }
        best.and_then(|(i, song)| self.decks[i].map(|deck| (deck, song)))
    }

    fn at(&self, beat: f64) -> Result<Option<At>, Error> {
        match self.options.mode {
            Playback::Export => Ok(Some(At::Frame { frame: self.clock.frame(beat) })),
            Playback::Live if beat <= 0.0 => Ok(None),
            Playback::Live => match self.reference(beat) {
                Some((deck, song)) => Ok(Some(At::Beat { deck, beat: song.track_beat(beat) })),
                None => Err(Error::Unplayable(vec![Diagnostic::new(
                    Code::NoFit,
                    Severity::Error,
                    format!("nothing plays at beat {beat} to time a live command against"),
                )])),
            },
        }
    }
}

fn unit(value: f64) -> f64 {
    let rounded = (value * 10000.0).round() / 10000.0;
    rounded.max(0.0)
}

/// Gain set-points of one part: up over `rise` after its start, down over `fall` after its end.
fn gain_steps(part: &crate::types::Part) -> Vec<(f64, f64)> {
    let mut steps = Vec::new();
    if part.rise <= 0.0 {
        steps.push((part.at_beat, part.gain));
    } else {
        let count = ceil(part.rise / GAIN_STEP) as u32;
        for k in 1..=count {
            let t = (f64::from(k) * GAIN_STEP).min(part.rise);
            steps.push((part.at_beat + t, part.gain * t / part.rise));
        }
    }
    let end = part.at_beat + part.beats;
    if part.fall <= 0.0 {
        steps.push((end, 0.0));
    } else {
        let count = ceil(part.fall / GAIN_STEP) as u32;
        for k in 1..=count {
            let t = (f64::from(k) * GAIN_STEP).min(part.fall);
            steps.push((end + t, if t >= part.fall { 0.0 } else { part.gain * (1.0 - t / part.fall) }));
        }
    }
    steps
}

/// The tempo a song starts on, and the rest of a ramp that is already under way when it starts.
fn start_tempo(clock: &Clock, song: &Song, sample_rate: u32) -> (f64, Option<(f64, f64)>) {
    let c = song.counting.value();
    let current = clock.bpm_at(song.at_beat) * c;
    match clock.ramp_left(song.at_beat) {
        Some(left) => {
            let beats = left.frames * left.to * c / (60.0 * f64::from(sample_rate));
            if beats >= MIN_RAMP_BEATS {
                (current, Some((left.to * c, beats)))
            } else {
                (left.to * c, None)
            }
        }
        None => (current, None),
    }
}

/// The engine commands that play `a`, in the order they are due.
///
/// For `Playback::Export` every command carries `at {frame}` and is meant for the `script` of `export.start`; the caller
/// builds that command itself (`export_id`, `path`, `format`, `sample_rate`, `bit_depth`) with `duration_frames` equal to
/// `Clock::frame` of the arrangement's last beat, and each `ScheduledCommand::wire` as a script entry.
pub fn compile(a: &Arrangement, tracks: &[Track], options: &CompileOptions) -> Result<Vec<ScheduledCommand>, Error> {
    let problems: Vec<Diagnostic> = validate(a, tracks, options).into_iter().filter(|d| d.severity == Severity::Error).collect();
    if !problems.is_empty() {
        return Err(Error::Unplayable(problems));
    }
    let clock = Clock::new(&a.tempo, options.sample_rate);
    let scheduler = Scheduler { a, clock: &clock, options, decks: allocate(a, &clock, options).deck };
    let lead = (options.load_lead_ms + options.margin_ms) / 1000.0;
    let mut planned: Vec<Planned> = Vec::new();
    let mut push = |beat: f64, rank: u8, command: Command| planned.push(Planned { beat, rank, command });
    let first = (0..a.songs.len()).min_by(|x, y| a.songs[*x].at_beat.total_cmp(&a.songs[*y].at_beat).then(x.cmp(y)));
    for (i, song) in a.songs.iter().enumerate() {
        let Some(deck) = scheduler.decks[i] else { continue };
        let Some(track) = tracks.iter().find(|t| t.track == song.track) else { continue };
        let load = if Some(i) == first { 0.0 } else { clock.beat((clock.seconds(song.at_beat) - lead).max(0.0)) };
        let (tempo, rest) = start_tempo(&clock, song, options.sample_rate);
        push(
            load,
            LOAD,
            Command::Load {
                deck,
                track: song.track.clone(),
                stems: CacheRef { track_hash: song.track_hash.clone(), model_id: song.model_id.clone() },
                beat_grid: BeatGrid { beats: track.beats.clone(), bpm: track.bpm, downbeat_index: track.downbeat_index, beats_per_bar: track.beats_per_bar },
                start: Position { beat: song.start_beat },
                prepare: true,
            },
        );
        push(load, SETUP, Command::Keylock { deck, on: true });
        push(load, SETUP + 1, Command::Pitch { deck, semitones: f64::from(song.shift_semitones) });
        push(load, SETUP + 2, Command::Tempo { deck, bpm: tempo, ramp: None });
        for (k, stem) in Stem::ALL.iter().enumerate() {
            push(load, SETUP + 3 + k as u8, Command::StemGain { deck, stem: *stem, gain: 0.0 });
        }
        if let Some((bpm, beats)) = rest {
            push(song.at_beat, TEMPO, Command::Tempo { deck, bpm, ramp: Some(Ramp { beats }) });
        }
        push(song.at_beat, PLAY, Command::Play { deck });
        push(song.end_beat(), PAUSE, Command::Pause { deck });
        push(song.end_beat(), EJECT, Command::Eject { deck });
        for point in a.tempo.iter().filter(|p| p.beat >= song.at_beat && p.beat < song.end_beat()) {
            let c = song.counting.value();
            push(point.beat, TEMPO, Command::Tempo { deck, bpm: point.bpm * c, ramp: point.ramp_beats.map(|r| Ramp { beats: r * c }) });
        }
        for lane in a.lanes.iter().filter(|l| l.song == song.id) {
            for part in a.parts.iter().filter(|p| p.lane == lane.id && !p.muted) {
                for (beat, gain) in gain_steps(part) {
                    push(beat, GAIN, Command::StemGain { deck, stem: lane.stem, gain: unit(gain) });
                }
            }
        }
    }
    let mut order: Vec<usize> = (0..planned.len()).collect();
    order.sort_by(|x, y| planned[*x].beat.total_cmp(&planned[*y].beat).then(planned[*x].rank.cmp(&planned[*y].rank)).then(x.cmp(y)));
    let mut commands = Vec::with_capacity(planned.len());
    for i in order {
        let at = scheduler.at(planned[i].beat)?;
        let tag = at.is_some().then(|| tag_of(&a.id));
        commands.push(ScheduledCommand { at, tag, command: planned[i].command.clone() });
    }
    Ok(commands)
}
