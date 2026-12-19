//! The audio callback: reads commands from the lock-free queue, runs the decks' channel strips and keeps the one engine clock.
//!
//! Nothing here allocates, locks or waits (except in offline mode, which waits for the render workers instead of
//! counting starvation). Everything it needs is preallocated; what it replaces is handed back through `garbage`.
use crate::clock::{Clock, ClockShared, Follow, Key};
use crate::dsp::{DjFilter, Eq};
use crate::backend::Pace;
use crate::fx::{Effect, FxContext};
use crate::pads::{Grid, Outlets, PadClip, Report, Take, ROWS};
use crate::protocol::{CrossfaderCurve, Quantize, RampCurve, Side};
use crate::render::{DeckRing, BLOCK};
use mint_studio_mix::track::BeatMap;
use rtrb::{Consumer, Producer, PushError};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DECKS: usize = 4;
pub const FX_SLOTS: usize = 4;
/// The master bus's effect slots.
pub const MASTER_SLOTS: usize = 2;
/// The effect racks: one per deck, then the master bus.
pub const RACKS: usize = DECKS + 1;
/// Commands that may wait for their frame (docs/engine-protocol.md).
pub const SCHEDULER_SLOTS: usize = 256;
pub const QUEUE_SLOTS: usize = 1024;
/// Frames of the fade that keeps play and pause from clicking.
const FADE_FRAMES: f32 = 64.0;
/// Frames over which a seek fades out what was playing.
const TAIL_FRAMES: u32 = 32;
/// How quickly gains follow their targets, per frame.
const SMOOTHING: f32 = 0.004;
/// The most frames mixed in one go.
const CHUNK: usize = 4096;
const ALL_STEMS: u8 = 0b1111;
/// The longest an offline render waits for a worker.
const OFFLINE_PATIENCE: Duration = Duration::from_secs(10);
/// A released slot's tail has ended once it stays under −90 dBFS this long; longer than any built-in unit's delay, so a
/// slow echo's gap between repeats is not taken for its end.
const RELEASE_HOLD_SECONDS: f32 = 4.0;
const RELEASE_FLOOR: f32 = 3.162_277_7e-5;

/// One loaded deck as the callback sees it.
pub struct Deck {
    pub ring: DeckRing,
    playing: bool,
    fade: f32,
    /// Waiting for the first blocks after a load or a seek, which is not starvation.
    priming: bool,
    /// Output frames in one beat at tempo 1.
    beat_frames: f32,
    last: [f32; 2],
    tail: [f32; 2],
    tail_left: u32,
    /// The beat grid in source frames (none on a gridless deck), its downbeat index and its bar, for the master clock.
    grid: Option<Arc<BeatMap>>,
    downbeat: f64,
    beats_per_bar: u8,
    /// The engine frame the deck last started playing at, which picks the master deck.
    started: u64,
    /// The slot `deck.fx.release` let ring out: while it does the pause fade acts on the slots' input and the
    /// channel keeps sounding. `quiet` counts the frames its tail has stayed under −90 dBFS.
    release: Option<usize>,
    quiet: u32,
    /// The beat the deck's slots run on, anchored to the grid every chunk while the deck plays forwards, and the
    /// tempo ratio of the block last played.
    fx_beat: f64,
    fx_ratio: f32,
}

impl Deck {
    pub fn new(ring: DeckRing, beat_frames: f32, grid: Option<Arc<BeatMap>>, downbeat: f64, beats_per_bar: u8) -> Self {
        Self { ring, playing: false, fade: 0.0, priming: true, beat_frames, last: [0.0; 2], tail: [0.0; 2], tail_left: 0, grid, downbeat, beats_per_bar, started: 0, release: None, quiet: 0, fx_beat: 0.0, fx_ratio: 1.0 }
    }
}

/// What the callback hands back to the control side instead of freeing it.
pub enum Garbage {
    Deck(Box<Deck>),
    Unit(Box<dyn Effect>),
    Sink(Producer<f32>),
    Grid(Arc<BeatMap>),
    Pad(Box<PadClip>),
    Take(Arc<Take>),
}

impl Garbage {
    /// Frees it, on the thread that is allowed to.
    pub fn release(self) {
        match self {
            Garbage::Deck(deck) => drop(deck),
            Garbage::Unit(unit) => drop(unit),
            Garbage::Sink(sink) => drop(sink),
            Garbage::Grid(grid) => drop(grid),
            Garbage::Pad(pad) => drop(pad),
            Garbage::Take(take) => drop(take),
        }
    }
}

struct Slot {
    unit: Option<Box<dyn Effect>>,
    on: bool,
    mix: f32,
    /// The wet share heard: it follows `mix` while the slot is on and 0 while it is off, so switching does not click.
    level: f32,
    stems: u8,
}

impl Slot {
    fn new() -> Self {
        Self { unit: None, on: false, mix: 0.0, level: 0.0, stems: ALL_STEMS }
    }

    /// Whether the slot touches the sound: on, or still fading out. Every other slot is skipped, which makes bypass
    /// bit-transparent.
    fn live(&self) -> bool {
        self.unit.is_some() && (self.on || self.level > 0.0)
    }

    /// Runs the unit on `input` and blends what it changes into `strip`.
    fn run(&mut self, input: [f32; 2], strip: &mut [f32; 2], context: &FxContext) {
        let target = if self.on { self.mix } else { 0.0 };
        self.level += (target - self.level) * SMOOTHING;
        if (target - self.level).abs() < 1e-6 {
            self.level = target;
        }
        let Some(unit) = self.unit.as_mut() else { return };
        let wet = unit.process(input, context);
        strip[0] += self.level * (wet[0] - input[0]);
        strip[1] += self.level * (wet[1] - input[1]);
    }

    fn switch(&mut self, on: bool) {
        // A slot that was fully off starts from a clean tail; one still fading out carries on from where it is.
        if on && !self.live() {
            if let Some(unit) = self.unit.as_mut() {
                unit.reset();
            }
        }
        self.on = on;
    }
}

/// Where an effect slot is: on a deck's channel or on the master bus.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rack {
    Deck(usize),
    Master,
}

impl Rack {
    /// The rack's place among `RACKS`.
    pub fn index(self) -> usize {
        match self {
            Rack::Deck(deck) => deck,
            Rack::Master => DECKS,
        }
    }
}

pub enum Op {
    Load { deck: usize, rt: Box<Deck> },
    Eject { deck: usize },
    Play { deck: usize },
    Pause { deck: usize },
    Seek { deck: usize, epoch: u64 },
    StemGain { deck: usize, stem: usize, gain: f32 },
    StemKill { deck: usize, stem: usize, on: bool },
    StemSolo { deck: usize, stem: usize, on: bool },
    DeckGain { deck: usize, gain: f32 },
    /// The trim as a linear gain, applied at the gain stage with `DeckGain`.
    Trim { deck: usize, gain: f32 },
    /// Output frames in one beat at tempo 1, after a beat grid edit.
    BeatFrames { deck: usize, frames: f32 },
    DeckFader { deck: usize, value: f32 },
    Xfade { deck: usize, side: Side },
    Crossfader(f32),
    Curve(CrossfaderCurve),
    MasterGain(f32),
    EqGain { deck: usize, band: usize, gain: f32 },
    EqKill { deck: usize, band: usize, on: bool },
    Filter { deck: usize, value: f32 },
    FxUnit { rack: Rack, slot: usize, unit: Option<Box<dyn Effect>>, stems: u8 },
    FxOn { rack: Rack, slot: usize, on: bool },
    FxMix { rack: Rack, slot: usize, mix: f32 },
    FxParam { rack: Rack, slot: usize, param: usize, value: f32 },
    /// `deck.fx.release`: the deck pauses and the slot rings out.
    Release { deck: usize, slot: usize },
    Pfl { deck: usize, on: bool },
    CueMix(f32),
    CueGain(f32),
    /// Where the headphone mix goes; none stops it.
    CueSink(Option<Producer<f32>>),
    /// Where the master goes while recording; none stops it.
    Record(Option<Producer<f32>>),
    /// Withdraws the scheduled op with this token if it is still waiting.
    Cancel { token: u64 },
    /// A deck's beat grid changed (or went away), for the master clock.
    DeckGrid { deck: usize, grid: Option<Arc<BeatMap>>, downbeat: f64, beats_per_bar: u8 },
    ClockTempo { bpm: Option<f64>, beats_per_bar: Option<u8>, ramp: Option<(u64, RampCurve)> },
    /// `clock.tap`: the tempo, with a beat on engine frame `at`.
    ClockTap { bpm: f64, at: u64 },
    ClockNudge(f64),
    ClockSource { internal: bool, pinned: Option<usize> },
    PadLoad { row: usize, column: usize, clip: Box<PadClip> },
    PadUnload { row: usize, column: usize },
    PadCopy { row: usize, column: usize, generation: u64, take: Arc<Take> },
    Launch { row: usize, column: usize, quantize: Quantize, release: bool },
    ColumnLaunch { column: usize, quantize: Quantize },
    /// `clip.stop` of the rows whose bit is set.
    Stop { rows: u8, quantize: Quantize },
    RowGain { row: usize, gain: f32 },
    RowMute { row: usize, on: bool },
    RowFilter { row: usize, value: f32 },
    RowCue { row: usize, on: bool },
}

pub struct Msg {
    /// Names the command in `Applied`.
    pub token: u64,
    pub at: Option<Key>,
    pub op: Op,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    Late,
    SchedulerFull,
    DeckNotReady,
    Cancelled,
    PadEmpty,
}

#[derive(Clone, Copy, Debug)]
pub struct Applied {
    pub token: u64,
    pub frame: u64,
    pub outcome: Outcome,
}

/// What the callback tells the rest of the engine, without locks.
#[derive(Default)]
pub struct Telemetry {
    pub clock: AtomicU64,
    pub callbacks: AtomicU64,
    pub late: AtomicU64,
    pub worst_callback_ns: AtomicU64,
    pub worst_wake_ns: AtomicU64,
    pub starved: [AtomicU64; DECKS],
    pub playing: [AtomicBool; DECKS],
    /// Linear peaks as `f32` bits since they were last taken.
    pub master_peak: [AtomicU32; 2],
    pub cue_peak: [AtomicU32; 2],
    pub deck_peak: [[AtomicU32; 2]; DECKS],
    pub stem_peak: [[[AtomicU32; 2]; 4]; DECKS],
    /// Frames the recorder or the cue output was too slow to take.
    pub record_dropped: AtomicU64,
    pub cue_dropped: AtomicU64,
    /// The master clock as of the end of the last callback.
    pub master_clock: ClockShared,
    pub row_peak: [[AtomicU32; 2]; ROWS],
}

impl Telemetry {
    pub fn take_peak(peak: &AtomicU32) -> f32 {
        f32::from_bits(peak.swap(0, Relaxed))
    }

    pub fn starved_total(&self) -> u64 {
        self.starved.iter().map(|count| count.load(Relaxed)).sum()
    }
}

struct Channel {
    stem_gain: [f32; 4],
    kill: [bool; 4],
    solo: [bool; 4],
    gain: f32,
    trim: f32,
    fader: f32,
    side: Side,
    stem_level: [f32; 4],
    trim_level: f32,
    route_level: f32,
    eq: Eq,
    filter: DjFilter,
    slots: [Slot; FX_SLOTS],
    pfl: bool,
}

impl Channel {
    fn new(rate: u32, side: Side) -> Self {
        Self {
            stem_gain: [1.0; 4],
            kill: [false; 4],
            solo: [false; 4],
            gain: 1.0,
            trim: 1.0,
            fader: 1.0,
            side,
            stem_level: [0.0; 4],
            trim_level: 0.0,
            route_level: 0.0,
            eq: Eq::new(rate),
            filter: DjFilter::new(rate),
            slots: std::array::from_fn(|_| Slot::new()),
            pfl: false,
        }
    }

    fn stem_target(&self, stem: usize) -> f32 {
        let soloed = self.solo.iter().any(|on| *on);
        if self.kill[stem] || (soloed && !self.solo[stem]) {
            0.0
        } else {
            self.stem_gain[stem]
        }
    }
}

fn ramp(value: f32, from: f32, to: f32) -> f32 {
    ((value - from) / (to - from)).clamp(0.0, 1.0)
}

/// The gains of the crossfader's left and right side.
fn crossfade(curve: CrossfaderCurve, value: f32) -> (f32, f32) {
    let t = (value + 1.0) / 2.0;
    match curve {
        CrossfaderCurve::Smooth => (ramp(1.0 - t, 0.0, 0.5), ramp(t, 0.0, 0.5)),
        CrossfaderCurve::Sharp => (ramp(1.0 - t, 0.3, 0.5), ramp(t, 0.3, 0.5)),
        CrossfaderCurve::Cut => (ramp(1.0 - t, 0.0, 0.03), ramp(t, 0.0, 0.03)),
        CrossfaderCurve::ConstantPower => ((t * std::f32::consts::FRAC_PI_2).cos(), (t * std::f32::consts::FRAC_PI_2).sin()),
    }
}

pub struct Mixer {
    queue: Consumer<Msg>,
    applied: Producer<Applied>,
    garbage: Producer<Garbage>,
    reports: Producer<Report>,
    pub telemetry: Arc<Telemetry>,
    decks: [Option<Box<Deck>>; DECKS],
    channels: [Channel; DECKS],
    master_slots: [Slot; MASTER_SLOTS],
    pending: Vec<Option<Msg>>,
    waiting: usize,
    crossfader: f32,
    curve: CrossfaderCurve,
    master_gain: f32,
    master_level: f32,
    cue_gain: f32,
    cue_mix: f32,
    cue_sink: Option<Producer<f32>>,
    recorder: Option<Producer<f32>>,
    /// The sum of the decks sent to the cue, for the chunk being mixed.
    cue: Vec<f32>,
    clock: u64,
    /// The master clock, moved at the start of every 64-frame block.
    beats: Clock,
    pads: Grid,
    row_peaks: [[f32; 2]; ROWS],
    rate: u32,
    /// Offline renders wait for the workers; real-time ones count the starvation and go on.
    blocking: bool,
    /// Whether a late wake-up counts as an xrun: only a device's callback is heard (the null backend's is not).
    count_late: bool,
    last_start: Option<Instant>,
}

/// The ends of the callback's rings that the control side reads.
pub struct Rings {
    pub queue: Consumer<Msg>,
    pub applied: Producer<Applied>,
    pub garbage: Producer<Garbage>,
    pub reports: Producer<Report>,
}

impl Mixer {
    pub fn new(rate: u32, blocking: bool, rings: Rings, telemetry: Arc<Telemetry>) -> Self {
        let Rings { queue, applied, garbage, reports } = rings;
        Self {
            queue,
            applied,
            garbage,
            reports,
            telemetry,
            decks: [None, None, None, None],
            channels: std::array::from_fn(|deck| Channel::new(rate, Side::start(deck))),
            master_slots: std::array::from_fn(|_| Slot::new()),
            pending: (0..SCHEDULER_SLOTS).map(|_| None).collect(),
            waiting: 0,
            crossfader: 0.0,
            curve: CrossfaderCurve::ConstantPower,
            master_gain: 1.0,
            master_level: 0.0,
            cue_gain: 1.0,
            cue_mix: 0.5,
            cue_sink: None,
            recorder: None,
            cue: vec![0.0; CHUNK * 2],
            clock: 0,
            beats: Clock::new(rate),
            pads: Grid::new(rate, blocking),
            row_peaks: [[0.0; 2]; ROWS],
            rate,
            blocking,
            count_late: false,
            last_start: None,
        }
    }

    /// Moves the mixer to another sample rate (a device was attached while nothing was loaded) and to real-time or
    /// offline rendering. The filters keep their settings; effect units are replaced by the control side.
    pub fn set_rate(&mut self, rate: u32, pace: Pace) {
        let blocking = pace == Pace::Offline;
        self.rate = rate;
        self.blocking = blocking;
        self.count_late = pace == Pace::Device;
        self.last_start = None;
        for channel in &mut self.channels {
            channel.eq = channel.eq.retuned(rate);
            channel.filter = channel.filter.retuned(rate);
        }
        self.beats.set_rate(rate, self.clock);
        self.pads.set_rate(rate, blocking);
    }

    /// Fills `out` with interleaved stereo frames.
    pub fn render(&mut self, out: &mut [f32]) {
        let started = Instant::now();
        let frames = out.len() / 2;
        if self.count_late {
            if let Some(last) = self.last_start {
                let wake = started - last;
                self.telemetry.worst_wake_ns.fetch_max(wake.as_nanos() as u64, Relaxed);
                if wake.as_secs_f64() > 2.0 * frames as f64 / self.rate as f64 {
                    self.telemetry.late.fetch_add(1, Relaxed);
                }
            }
            self.last_start = Some(started);
        }
        let mut done = 0;
        while done < frames {
            if self.clock % BLOCK as u64 == 0 {
                self.tick();
            }
            // Commands arrive between blocks too, so that they apply on the frame the callback has reached.
            if done == 0 {
                while let Ok(msg) = self.queue.pop() {
                    if self.due(&msg) {
                        self.apply(msg);
                    } else {
                        self.schedule(msg);
                    }
                }
            }
            if self.waiting > 0 {
                self.run_due();
            }
            let mut count = (frames - done).min(CHUNK).min(BLOCK - (self.clock % BLOCK as u64) as usize);
            for msg in self.pending.iter().flatten() {
                if let Some(Key::Frame(at)) = msg.at {
                    count = count.min((at - self.clock) as usize);
                }
            }
            self.mix(&mut out[done * 2..(done + count) * 2]);
            self.clock += count as u64;
            done += count;
        }
        for (index, deck) in self.decks.iter_mut().enumerate() {
            if let Some(deck) = deck {
                // An inline deck renders only what is asked for, which keeps an offline render exact.
                if !deck.ring.is_inline() {
                    deck.ring.fill();
                }
                deck.ring.publish();
                self.telemetry.playing[index].store(deck.playing, Relaxed);
            } else {
                self.telemetry.playing[index].store(false, Relaxed);
            }
        }
        self.telemetry.master_clock.publish(&self.beats, self.clock);
        for (row, peak) in self.row_peaks.iter_mut().enumerate() {
            for side in 0..2 {
                self.telemetry.row_peak[row][side].fetch_max(peak[side].to_bits(), Relaxed);
            }
            *peak = [0.0; 2];
        }
        self.telemetry.clock.store(self.clock, Relaxed);
        self.telemetry.callbacks.fetch_add(1, Relaxed);
        self.telemetry.worst_callback_ns.fetch_max(started.elapsed().as_nanos() as u64, Relaxed);
    }

    fn report(&mut self, token: u64, outcome: Outcome) {
        // The control side empties this every poll; a full ring only loses an acknowledgement.
        self.applied.push(Applied { token, frame: self.clock, outcome }).ok();
    }

    fn schedule(&mut self, msg: Msg) {
        let token = msg.token;
        match self.pending.iter_mut().find(|slot| slot.is_none()) {
            Some(slot) => {
                *slot = Some(msg);
                self.waiting += 1;
            }
            None => self.report(token, Outcome::SchedulerFull),
        }
    }

    /// Whether a message's time has come: its frame, or the clock's beat or bar at the frame the callback is at.
    fn due(&self, msg: &Msg) -> bool {
        match msg.at {
            None => true,
            Some(Key::Frame(at)) => at <= self.clock,
            Some(key) => self.beats.beat_of(key).is_some_and(|beat| beat <= self.beats.beat_at(self.clock) + 1e-9),
        }
    }

    /// The start of a 64-frame block: the clock moves on (following the master deck when it plays forwards), the pads
    /// see where in the block they start and stop, and clock-keyed commands that come due in it get their frame.
    fn tick(&mut self) {
        let follow = self.follow();
        let jump = self.beats.tick(self.clock, follow);
        self.pads.tick(self.clock, &self.beats, jump);
        if self.waiting == 0 {
            return;
        }
        for msg in self.pending.iter_mut().flatten() {
            if let Some(beat) = msg.at.and_then(|key| self.beats.beat_of(key)) {
                if let Some(frame) = self.beats.frame_in_block(self.clock, beat) {
                    msg.at = Some(Key::Frame(frame));
                }
            }
        }
    }

    /// Picks the master deck and, when it plays forwards, where it is for the clock to follow.
    fn follow(&mut self) -> Option<Follow> {
        if self.beats.internal {
            self.beats.master = None;
            return None;
        }
        let gridded = |deck: &Option<Box<Deck>>| deck.as_ref().is_some_and(|deck| deck.grid.is_some());
        if let Some(pinned) = self.beats.pinned {
            if gridded(&self.decks[pinned]) {
                self.beats.master = Some(pinned);
            } else {
                // An ejected pinned deck, or one that loaded a track without a grid, unpins.
                self.beats.pinned = None;
            }
        }
        if self.beats.pinned.is_none() {
            let playing = |index: usize| self.decks[index].as_ref().is_some_and(|deck| deck.playing && deck.grid.is_some());
            if !self.beats.master.is_some_and(playing) {
                self.beats.master = (0..DECKS).filter(|index| playing(*index)).min_by_key(|index| self.decks[*index].as_ref().map_or(u64::MAX, |deck| deck.started));
            }
        }
        let index = self.beats.master?;
        let deck = self.decks[index].as_mut()?;
        if !deck.playing || !deck.ring.fill() || deck.ring.velocity() <= 0.0 {
            return None;
        }
        let grid = deck.grid.as_ref()?;
        let position = deck.ring.position();
        let beat = grid.beat(position);
        let next = grid.beat(position + deck.ring.velocity() * BLOCK as f64);
        Some(Follow { deck: index, beat, next, downbeat: deck.downbeat, beats_per_bar: deck.beats_per_bar })
    }

    fn run_due(&mut self) {
        for index in 0..self.pending.len() {
            if self.pending[index].as_ref().is_some_and(|msg| matches!(msg.at, Some(Key::Frame(at)) if at <= self.clock)) {
                if let Some(msg) = self.pending[index].take() {
                    self.waiting -= 1;
                    self.apply(msg);
                }
            }
        }
    }

    fn cancel(&mut self, token: u64) {
        let Some(slot) = self.pending.iter_mut().find(|slot| slot.as_ref().is_some_and(|msg| msg.token == token)) else { return };
        let Some(msg) = slot.take() else { return };
        self.waiting -= 1;
        match msg.op {
            Op::Load { rt, .. } => self.discard(Garbage::Deck(rt)),
            Op::FxUnit { unit: Some(unit), .. } => self.discard(Garbage::Unit(unit)),
            Op::DeckGrid { grid: Some(grid), .. } => self.discard(Garbage::Grid(grid)),
            Op::PadLoad { clip, .. } => self.discard(Garbage::Pad(clip)),
            Op::PadCopy { take, .. } => self.discard(Garbage::Take(take)),
            Op::CueSink(Some(sink)) | Op::Record(Some(sink)) => self.discard(Garbage::Sink(sink)),
            _ => {}
        }
        self.report(token, Outcome::Cancelled);
    }

    fn apply(&mut self, msg: Msg) {
        let late = match msg.at {
            Some(Key::Frame(at)) => at < self.clock,
            Some(key) => self.beats.beat_of(key).is_some_and(|beat| beat < self.beats.beat_at(self.clock) - 1e-9),
            None => false,
        };
        let outcome = if late { Outcome::Late } else { Outcome::Applied };
        let scheduled = msg.at.is_some();
        match msg.op {
            Op::Load { deck, rt } => {
                if self.beats.pinned == Some(deck) && rt.grid.is_none() {
                    self.beats.pinned = None;
                }
                if let Some(old) = self.decks[deck].replace(rt) {
                    self.discard(Garbage::Deck(old));
                }
            }
            Op::Eject { deck } => {
                if let Some(old) = self.decks[deck].take() {
                    self.discard(Garbage::Deck(old));
                }
            }
            Op::Play { deck } => {
                let ready = self.decks[deck].as_mut().is_some_and(|rt| !scheduled || rt.ring.fill());
                match self.decks[deck].as_mut() {
                    Some(rt) if ready => {
                        if !rt.playing {
                            rt.started = self.clock;
                        }
                        rt.playing = true;
                    }
                    _ => return self.report(msg.token, Outcome::DeckNotReady),
                }
            }
            Op::Pause { deck } => {
                if let Some(rt) = self.decks[deck].as_mut() {
                    rt.playing = false;
                }
            }
            Op::Seek { deck, epoch } => {
                if let Some(rt) = self.decks[deck].as_mut() {
                    rt.ring.set_epoch(epoch);
                    rt.priming = true;
                    if rt.playing {
                        rt.tail = rt.last;
                        rt.tail_left = TAIL_FRAMES;
                    }
                }
            }
            Op::StemGain { deck, stem, gain } => self.channels[deck].stem_gain[stem] = gain,
            Op::StemKill { deck, stem, on } => self.channels[deck].kill[stem] = on,
            Op::StemSolo { deck, stem, on } => self.channels[deck].solo[stem] = on,
            Op::DeckGain { deck, gain } => self.channels[deck].gain = gain,
            Op::Trim { deck, gain } => self.channels[deck].trim = gain,
            Op::BeatFrames { deck, frames } => {
                if let Some(rt) = self.decks[deck].as_mut() {
                    rt.beat_frames = frames;
                }
            }
            Op::DeckFader { deck, value } => self.channels[deck].fader = value,
            Op::Xfade { deck, side } => self.channels[deck].side = side,
            Op::Crossfader(value) => self.crossfader = value,
            Op::Curve(curve) => self.curve = curve,
            Op::MasterGain(gain) => self.master_gain = gain,
            Op::EqGain { deck, band, gain } => self.channels[deck].eq.set_gain(band, gain),
            Op::EqKill { deck, band, on } => self.channels[deck].eq.set_kill(band, on),
            Op::Filter { deck, value } => self.channels[deck].filter.set(value),
            Op::FxUnit { rack, slot, unit, stems } => {
                // Changing a released slot's unit ends its tail; the channel fades out what it was playing.
                if let Rack::Deck(deck) = rack {
                    if let Some(rt) = self.decks[deck].as_mut().filter(|rt| rt.release == Some(slot)) {
                        rt.release = None;
                        rt.tail = rt.last;
                        rt.tail_left = TAIL_FRAMES;
                    }
                }
                let slot = self.slot(rack, slot);
                slot.stems = stems;
                if let Some(old) = std::mem::replace(&mut slot.unit, unit) {
                    self.discard(Garbage::Unit(old));
                }
            }
            Op::FxOn { rack, slot, on } => self.slot(rack, slot).switch(on),
            Op::FxMix { rack, slot, mix } => self.slot(rack, slot).mix = mix,
            Op::FxParam { rack, slot, param, value } => {
                if let Some(unit) = self.slot(rack, slot).unit.as_mut() {
                    unit.set_param(param, value);
                }
            }
            Op::Release { deck, slot } => {
                let ringing = self.channels[deck].slots[slot].on && self.channels[deck].slots[slot].unit.is_some();
                if let Some(rt) = self.decks[deck].as_mut() {
                    rt.playing = false;
                    if ringing {
                        rt.release = Some(slot);
                        rt.quiet = 0;
                    }
                }
            }
            Op::Pfl { deck, on } => self.channels[deck].pfl = on,
            Op::CueMix(mix) => self.cue_mix = mix,
            Op::CueGain(gain) => self.cue_gain = gain,
            Op::CueSink(sink) => {
                if let Some(old) = std::mem::replace(&mut self.cue_sink, sink) {
                    self.discard(Garbage::Sink(old));
                }
            }
            Op::Record(sink) => {
                if let Some(old) = std::mem::replace(&mut self.recorder, sink) {
                    self.discard(Garbage::Sink(old));
                }
            }
            Op::Cancel { token } => return self.cancel(token),
            Op::DeckGrid { deck, grid, downbeat, beats_per_bar } => {
                if let Some(rt) = self.decks[deck].as_mut() {
                    rt.downbeat = downbeat;
                    rt.beats_per_bar = beats_per_bar;
                    if let Some(old) = std::mem::replace(&mut rt.grid, grid) {
                        self.discard(Garbage::Grid(old));
                    }
                } else if let Some(grid) = grid {
                    self.discard(Garbage::Grid(grid));
                }
            }
            Op::ClockTempo { bpm, beats_per_bar, ramp } => self.beats.set_tempo(self.clock, bpm, beats_per_bar, ramp),
            Op::ClockTap { bpm, at } => self.beats.tap(self.clock, bpm, at),
            Op::ClockNudge(beats) => self.beats.nudge(beats),
            Op::ClockSource { internal, pinned } => self.beats.set_source(internal, pinned),
            Op::PadLoad { row, column, clip } => {
                let (clock, Self { pads, garbage, reports, .. }) = (self.clock, &mut *self);
                pads.load(row, column, clip, clock, &mut Self::outlets(garbage, reports));
            }
            Op::PadUnload { row, column } => {
                let (clock, Self { pads, garbage, reports, .. }) = (self.clock, &mut *self);
                pads.unload(row, column, clock, &mut Self::outlets(garbage, reports));
            }
            Op::PadCopy { row, column, generation, take } => {
                let Self { pads, garbage, reports, .. } = &mut *self;
                pads.copy(row, column, generation, take, &mut Self::outlets(garbage, reports));
            }
            Op::Launch { row, column, quantize, release } => {
                let (clock, Self { pads, garbage, reports, beats, .. }) = (self.clock, &mut *self);
                if !pads.launch(row, column, quantize, release, clock, beats, &mut Self::outlets(garbage, reports)) {
                    return self.report(msg.token, Outcome::PadEmpty);
                }
            }
            Op::ColumnLaunch { column, quantize } => {
                let (clock, Self { pads, garbage, reports, beats, .. }) = (self.clock, &mut *self);
                pads.launch_column(column, quantize, clock, beats, &mut Self::outlets(garbage, reports));
            }
            Op::Stop { rows, quantize } => {
                let (clock, Self { pads, garbage, reports, beats, .. }) = (self.clock, &mut *self);
                pads.stop(rows, quantize, clock, beats, &mut Self::outlets(garbage, reports));
            }
            Op::RowGain { row, gain } => self.pads.set_gain(row, gain),
            Op::RowMute { row, on } => self.pads.set_mute(row, on),
            Op::RowFilter { row, value } => self.pads.set_filter(row, value),
            Op::RowCue { row, on } => self.pads.set_cue(row, on),
        }
        self.report(msg.token, outcome);
    }

    /// Where the pad grid hands back what it lets go of and reports its state changes.
    fn outlets<'a>(garbage: &'a mut Producer<Garbage>, reports: &'a mut Producer<Report>) -> Outlets<'a> {
        Outlets { garbage, reports }
    }

    fn discard(&mut self, old: Garbage) {
        discard(&mut self.garbage, old);
    }

    fn slot(&mut self, rack: Rack, slot: usize) -> &mut Slot {
        match rack {
            Rack::Deck(deck) => &mut self.channels[deck].slots[slot],
            Rack::Master => &mut self.master_slots[slot],
        }
    }

    fn mix(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let cueing = self.cue_sink.is_some();
        if cueing {
            self.cue[..out.len()].fill(0.0);
        }
        let (left, right) = crossfade(self.curve, self.crossfader);
        let rate = self.rate as f32;
        // The master clock's beats, which master slots and the slots of decks without a grid run on.
        let (clock_beat, clock_slope) = (self.beats.beat_at(self.clock), self.beats.slope().max(1e-9));
        let clock_frames = (1.0 / clock_slope) as f32;
        let hold = (rate * RELEASE_HOLD_SECONDS) as u32;
        for index in 0..DECKS {
            let Some(deck) = self.decks[index].as_mut() else { continue };
            if !deck.playing && deck.fade <= 0.0 && deck.release.is_none() && deck.tail_left == 0 {
                continue;
            }
            let channel = &mut self.channels[index];
            let side = match channel.side {
                Side::Left => left,
                Side::Right => right,
                Side::Center => 1.0,
            };
            let (trim_target, route_target) = (channel.gain * channel.trim, channel.fader * side);
            let stem_target: [f32; 4] = std::array::from_fn(|stem| channel.stem_target(stem));
            let pfl = cueing && channel.pfl;
            let (mut deck_peak, mut stem_peak) = ([0f32; 2], [[0f32; 2]; 4]);
            let patience = Instant::now();
            let (mut starved, mut anchored) = (false, false);
            for (position, frame) in out.chunks_exact_mut(2).enumerate() {
                let mut strip = [0.0f32; 2];
                let mut stems = [[0.0f32; 2]; 4];
                let mut fed = false;
                if deck.playing || deck.fade > 0.0 {
                    while !deck.ring.fill() {
                        if self.blocking && patience.elapsed() <= OFFLINE_PATIENCE {
                            std::thread::yield_now();
                            continue;
                        }
                        starved |= !deck.priming && deck.playing;
                        break;
                    }
                    if deck.ring.fill() {
                        deck.priming = false;
                        let step = 1.0 / FADE_FRAMES;
                        deck.fade = if deck.playing { (deck.fade + step).min(1.0) } else { (deck.fade - step).max(0.0) };
                        let samples = deck.ring.frame();
                        for stem in 0..4 {
                            channel.stem_level[stem] += (stem_target[stem] - channel.stem_level[stem]) * SMOOTHING;
                            let level = channel.stem_level[stem];
                            stems[stem] = [samples[stem * 2] * level, samples[stem * 2 + 1] * level];
                            stem_peak[stem][0] = stem_peak[stem][0].max(stems[stem][0].abs());
                            stem_peak[stem][1] = stem_peak[stem][1].max(stems[stem][1].abs());
                            strip[0] += stems[stem][0];
                            strip[1] += stems[stem][1];
                        }
                        strip = channel.filter.process(channel.eq.process(strip));
                        deck.fx_ratio = deck.ring.ratio().max(0.1) as f32;
                        if !anchored {
                            anchored = true;
                            if let Some(grid) = deck.grid.as_ref().filter(|_| deck.ring.velocity() > 0.0) {
                                deck.fx_beat = grid.beat(deck.ring.position());
                            }
                        }
                        fed = true;
                    } else if !deck.playing {
                        deck.fade = 0.0;
                    }
                }
                channel.trim_level += (trim_target - channel.trim_level) * SMOOTHING;
                channel.route_level += (route_target - channel.route_level) * SMOOTHING;
                // While a released slot rings out the pause fade acts on the slots' input, not on the channel.
                let releasing = deck.release.is_some();
                if releasing {
                    for pair in stems.iter_mut().chain(std::iter::once(&mut strip)) {
                        pair[0] *= deck.fade;
                        pair[1] *= deck.fade;
                    }
                }
                if fed || releasing {
                    let context = match deck.grid {
                        Some(_) => FxContext { rate, beat_frames: deck.beat_frames / deck.fx_ratio, beat: deck.fx_beat },
                        None => FxContext { rate, beat_frames: clock_frames, beat: clock_beat + position as f64 * clock_slope },
                    };
                    for slot in channel.slots.iter_mut().filter(|slot| slot.live()) {
                        let input = if slot.stems == ALL_STEMS {
                            strip
                        } else {
                            let mut sum = [0.0f32; 2];
                            for (_, pair) in stems.iter().enumerate().filter(|(stem, _)| slot.stems >> stem & 1 == 1) {
                                sum[0] += pair[0];
                                sum[1] += pair[1];
                            }
                            sum
                        };
                        slot.run(input, &mut strip, &context);
                    }
                    deck.fx_beat += 1.0 / context.beat_frames as f64;
                }
                if let Some(released) = deck.release {
                    if deck.playing && deck.fade >= 1.0 {
                        // Played again: the input is back in full and the channel fade takes over.
                        deck.release = None;
                    } else if !channel.slots[released].live() {
                        deck.release = None;
                        deck.tail = strip;
                        deck.tail_left = TAIL_FRAMES;
                    } else if deck.fade <= 0.0 {
                        deck.quiet = if strip[0].abs().max(strip[1].abs()) > RELEASE_FLOOR { 0 } else { deck.quiet + 1 };
                        if deck.quiet >= hold {
                            deck.release = None;
                        }
                    }
                }
                deck.last = strip;
                if fed {
                    deck.ring.advance();
                }
                let gain = channel.trim_level * if releasing { 1.0 } else { deck.fade };
                let mut heard = [strip[0] * gain, strip[1] * gain];
                if deck.tail_left > 0 {
                    let weight = deck.tail_left as f32 / TAIL_FRAMES as f32 * channel.trim_level;
                    heard[0] += deck.tail[0] * weight;
                    heard[1] += deck.tail[1] * weight;
                    deck.tail_left -= 1;
                }
                let main = [heard[0] * channel.route_level, heard[1] * channel.route_level];
                deck_peak[0] = deck_peak[0].max(main[0].abs());
                deck_peak[1] = deck_peak[1].max(main[1].abs());
                frame[0] += main[0];
                frame[1] += main[1];
                if pfl {
                    self.cue[position * 2] += heard[0];
                    self.cue[position * 2 + 1] += heard[1];
                }
            }
            if starved {
                self.telemetry.starved[index].fetch_add(1, Relaxed);
            }
            // The end of the timeline (the track's, or its edit list's), or its start while playing backwards, pauses the
            // deck.
            let (line, backwards) = (deck.ring.line(), deck.ring.velocity() < 0.0);
            if deck.playing && ((!backwards && line >= deck.ring.end()) || (backwards && line <= 0.0)) {
                deck.playing = false;
            }
            for side in 0..2 {
                self.telemetry.deck_peak[index][side].fetch_max(deck_peak[side].to_bits(), Relaxed);
                for stem in 0..4 {
                    self.telemetry.stem_peak[index][stem][side].fetch_max(stem_peak[stem][side].to_bits(), Relaxed);
                }
            }
        }
        let (frame, length) = (self.clock, out.len());
        let Self { pads, garbage, reports, beats, row_peaks, cue, .. } = self;
        pads.render(out, cueing.then(|| &mut cue[..length]), frame, beats, row_peaks, &mut Self::outlets(garbage, reports));
        // The master bus: the sum of decks and rows, before the master gain, the recorder and the cue's master blend.
        if self.master_slots.iter().any(Slot::live) {
            for (position, frame) in out.chunks_exact_mut(2).enumerate() {
                let context = FxContext { rate, beat_frames: clock_frames, beat: clock_beat + position as f64 * clock_slope };
                let mut strip = [frame[0], frame[1]];
                for slot in self.master_slots.iter_mut().filter(|slot| slot.live()) {
                    slot.run(strip, &mut strip, &context);
                }
                frame[0] = strip[0];
                frame[1] = strip[1];
            }
        }
        self.finish(out, cueing);
    }

    /// The master gain, the clipper, the meters, the recorder and the headphone mix of a chunk.
    fn finish(&mut self, out: &mut [f32], cueing: bool) {
        let (mut master_peak, mut cue_peak) = ([0f32; 2], [0f32; 2]);
        for (position, frame) in out.chunks_exact_mut(2).enumerate() {
            self.master_level += (self.master_gain - self.master_level) * SMOOTHING;
            for (side, sample) in frame.iter_mut().enumerate() {
                *sample = (*sample * self.master_level).clamp(-1.0, 1.0);
                master_peak[side] = master_peak[side].max(sample.abs());
            }
            if let Some(recorder) = self.recorder.as_mut() {
                if recorder.slots() < 2 {
                    self.telemetry.record_dropped.fetch_add(1, Relaxed);
                } else {
                    recorder.push(frame[0]).ok();
                    recorder.push(frame[1]).ok();
                }
            }
            if cueing {
                let mut heard = [0.0f32; 2];
                for side in 0..2 {
                    heard[side] = (self.cue[position * 2 + side] * (1.0 - self.cue_mix) + frame[side] * self.cue_mix) * self.cue_gain;
                    cue_peak[side] = cue_peak[side].max(heard[side].abs());
                }
                if let Some(sink) = self.cue_sink.as_mut() {
                    if sink.slots() < 2 {
                        self.telemetry.cue_dropped.fetch_add(1, Relaxed);
                    } else {
                        sink.push(heard[0]).ok();
                        sink.push(heard[1]).ok();
                    }
                }
            }
        }
        for side in 0..2 {
            self.telemetry.master_peak[side].fetch_max(master_peak[side].to_bits(), Relaxed);
            self.telemetry.cue_peak[side].fetch_max(cue_peak[side].to_bits(), Relaxed);
        }
    }
}

pub(crate) fn discard(garbage: &mut Producer<Garbage>, old: Garbage) {
    // The control side empties `garbage` every poll. If it ever filled up, leaking beats freeing here.
    if let Err(PushError::Full(old)) = garbage.push(old) {
        std::mem::forget(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rtrb::RingBuffer;

    fn mixer() -> (Mixer, Arc<Telemetry>) {
        let telemetry = Arc::new(Telemetry::default());
        let rings = Rings { queue: RingBuffer::new(4).1, applied: RingBuffer::new(4).0, garbage: RingBuffer::new(4).0, reports: RingBuffer::new(4).0 };
        (Mixer::new(48_000, false, rings, telemetry.clone()), telemetry)
    }

    /// Renders two 256-frame blocks 30 ms apart: more than twice the 5.3 ms period, so the second wake is late.
    fn late_wake(mixer: &mut Mixer) {
        let mut block = vec![0.0; 512];
        mixer.render(&mut block);
        std::thread::sleep(Duration::from_millis(30));
        mixer.render(&mut block);
    }

    #[test]
    fn only_a_device_counts_late_wake_ups_as_xruns() {
        let (mut mixer, telemetry) = mixer();
        mixer.set_rate(48_000, Pace::Clock);
        late_wake(&mut mixer);
        assert_eq!(telemetry.late.load(Relaxed), 0, "the null backend is not heard");
        mixer.set_rate(48_000, Pace::Device);
        late_wake(&mut mixer);
        assert_eq!(telemetry.late.load(Relaxed), 1, "a device's late callback is a dropout");
    }
}
