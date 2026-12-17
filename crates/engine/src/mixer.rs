//! The audio callback: reads commands from the lock-free queue, runs the decks' channel strips and keeps the one engine clock.
//!
//! Nothing here allocates, locks or waits (except in offline mode, which waits for the render workers instead of
//! counting starvation). Everything it needs is preallocated; what it replaces is handed back through `garbage`.
use crate::dsp::{DjFilter, Eq};
use crate::fx::{Effect, FxContext};
use crate::protocol::{CrossfaderCurve, Side};
use crate::render::DeckRing;
use rtrb::{Consumer, Producer, PushError};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub const DECKS: usize = 4;
pub const FX_SLOTS: usize = 4;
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
}

impl Deck {
    pub fn new(ring: DeckRing, beat_frames: f32) -> Self {
        Self { ring, playing: false, fade: 0.0, priming: true, beat_frames, last: [0.0; 2], tail: [0.0; 2], tail_left: 0 }
    }
}

/// What the callback hands back to the control side instead of freeing it.
pub enum Garbage {
    Deck(Box<Deck>),
    Unit(Box<dyn Effect>),
    Sink(Producer<f32>),
}

impl Garbage {
    /// Frees it, on the thread that is allowed to.
    pub fn release(self) {
        match self {
            Garbage::Deck(deck) => drop(deck),
            Garbage::Unit(unit) => drop(unit),
            Garbage::Sink(sink) => drop(sink),
        }
    }
}

struct Slot {
    unit: Option<Box<dyn Effect>>,
    on: bool,
    mix: f32,
    stems: u8,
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
    DeckFader { deck: usize, value: f32 },
    Xfade { deck: usize, side: Side },
    Crossfader(f32),
    Curve(CrossfaderCurve),
    MasterGain(f32),
    EqGain { deck: usize, band: usize, gain: f32 },
    EqKill { deck: usize, band: usize, on: bool },
    Filter { deck: usize, value: f32 },
    FxUnit { deck: usize, slot: usize, unit: Option<Box<dyn Effect>>, stems: u8 },
    FxOn { deck: usize, slot: usize, on: bool },
    FxMix { deck: usize, slot: usize, mix: f32 },
    FxParam { deck: usize, slot: usize, param: usize, value: f32 },
    Pfl { deck: usize, on: bool },
    CueMix(f32),
    CueGain(f32),
    /// Where the headphone mix goes; none stops it.
    CueSink(Option<Producer<f32>>),
    /// Where the master goes while recording; none stops it.
    Record(Option<Producer<f32>>),
    /// Withdraws the scheduled op with this token if it is still waiting.
    Cancel { token: u64 },
}

pub struct Msg {
    /// Names the command in `Applied`.
    pub token: u64,
    pub at: Option<u64>,
    pub op: Op,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Applied,
    Late,
    SchedulerFull,
    DeckNotReady,
    Cancelled,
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
    fn new(rate: u32) -> Self {
        Self {
            stem_gain: [1.0; 4],
            kill: [false; 4],
            solo: [false; 4],
            gain: 1.0,
            fader: 1.0,
            side: Side::Center,
            stem_level: [0.0; 4],
            trim_level: 0.0,
            route_level: 0.0,
            eq: Eq::new(rate),
            filter: DjFilter::new(rate),
            slots: std::array::from_fn(|_| Slot { unit: None, on: false, mix: 0.0, stems: ALL_STEMS }),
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
    pub telemetry: Arc<Telemetry>,
    decks: [Option<Box<Deck>>; DECKS],
    channels: [Channel; DECKS],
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
    rate: u32,
    /// Offline renders wait for the workers; real-time ones count the starvation and go on.
    blocking: bool,
    last_start: Option<Instant>,
}

impl Mixer {
    pub fn new(rate: u32, blocking: bool, queue: Consumer<Msg>, applied: Producer<Applied>, garbage: Producer<Garbage>, telemetry: Arc<Telemetry>) -> Self {
        Self {
            queue,
            applied,
            garbage,
            telemetry,
            decks: [None, None, None, None],
            channels: std::array::from_fn(|_| Channel::new(rate)),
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
            rate,
            blocking,
            last_start: None,
        }
    }

    /// Fills `out` with interleaved stereo frames.
    pub fn render(&mut self, out: &mut [f32]) {
        let started = Instant::now();
        let frames = out.len() / 2;
        if !self.blocking {
            if let Some(last) = self.last_start {
                let wake = started - last;
                self.telemetry.worst_wake_ns.fetch_max(wake.as_nanos() as u64, Relaxed);
                if wake.as_secs_f64() > 2.0 * frames as f64 / self.rate as f64 {
                    self.telemetry.late.fetch_add(1, Relaxed);
                }
            }
            self.last_start = Some(started);
        }
        while let Ok(msg) = self.queue.pop() {
            match msg.at {
                Some(at) if at > self.clock => self.schedule(msg),
                _ => self.apply(msg),
            }
        }
        let mut done = 0;
        while done < frames {
            if self.waiting > 0 {
                self.run_due();
            }
            let mut count = (frames - done).min(CHUNK);
            for msg in self.pending.iter().flatten() {
                if let Some(at) = msg.at {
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

    fn run_due(&mut self) {
        for index in 0..self.pending.len() {
            if self.pending[index].as_ref().is_some_and(|msg| msg.at.is_some_and(|at| at <= self.clock)) {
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
            Op::CueSink(Some(sink)) | Op::Record(Some(sink)) => self.discard(Garbage::Sink(sink)),
            _ => {}
        }
        self.report(token, Outcome::Cancelled);
    }

    fn apply(&mut self, msg: Msg) {
        let outcome = match msg.at {
            Some(at) if at < self.clock => Outcome::Late,
            _ => Outcome::Applied,
        };
        let scheduled = msg.at.is_some();
        match msg.op {
            Op::Load { deck, rt } => {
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
                    Some(rt) if ready => rt.playing = true,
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
            Op::DeckFader { deck, value } => self.channels[deck].fader = value,
            Op::Xfade { deck, side } => self.channels[deck].side = side,
            Op::Crossfader(value) => self.crossfader = value,
            Op::Curve(curve) => self.curve = curve,
            Op::MasterGain(gain) => self.master_gain = gain,
            Op::EqGain { deck, band, gain } => self.channels[deck].eq.set_gain(band, gain),
            Op::EqKill { deck, band, on } => self.channels[deck].eq.set_kill(band, on),
            Op::Filter { deck, value } => self.channels[deck].filter.set(value),
            Op::FxUnit { deck, slot, unit, stems } => {
                let slot = &mut self.channels[deck].slots[slot];
                slot.stems = stems;
                if let Some(old) = std::mem::replace(&mut slot.unit, unit) {
                    self.discard(Garbage::Unit(old));
                }
            }
            Op::FxOn { deck, slot, on } => {
                let slot = &mut self.channels[deck].slots[slot];
                if on && !slot.on {
                    if let Some(unit) = slot.unit.as_mut() {
                        unit.reset();
                    }
                }
                slot.on = on;
            }
            Op::FxMix { deck, slot, mix } => self.channels[deck].slots[slot].mix = mix,
            Op::FxParam { deck, slot, param, value } => {
                if let Some(unit) = self.channels[deck].slots[slot].unit.as_mut() {
                    unit.set_param(param, value);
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
        }
        self.report(msg.token, outcome);
    }

    fn discard(&mut self, old: Garbage) {
        // The control side empties `garbage` every poll. If it ever filled up, leaking beats freeing here.
        if let Err(PushError::Full(old)) = self.garbage.push(old) {
            std::mem::forget(old);
        }
    }

    fn mix(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let cueing = self.cue_sink.is_some();
        if cueing {
            self.cue[..out.len()].fill(0.0);
        }
        let (left, right) = crossfade(self.curve, self.crossfader);
        for index in 0..DECKS {
            let Some(deck) = self.decks[index].as_mut() else { continue };
            if !deck.playing && deck.fade <= 0.0 {
                continue;
            }
            let channel = &mut self.channels[index];
            let side = match channel.side {
                Side::Left => left,
                Side::Right => right,
                Side::Center => 1.0,
            };
            let (trim_target, route_target) = (channel.gain, channel.fader * side);
            let stem_target: [f32; 4] = std::array::from_fn(|stem| channel.stem_target(stem));
            let pfl = cueing && channel.pfl;
            let (mut deck_peak, mut stem_peak) = ([0f32; 2], [[0f32; 2]; 4]);
            let patience = Instant::now();
            let mut starved = false;
            for (position, frame) in out.chunks_exact_mut(2).enumerate() {
                while !deck.ring.fill() {
                    if self.blocking && patience.elapsed() <= OFFLINE_PATIENCE {
                        std::thread::yield_now();
                        continue;
                    }
                    starved |= !deck.priming && deck.playing;
                    break;
                }
                let mut strip = [0.0f32; 2];
                if deck.ring.fill() {
                    deck.priming = false;
                    let step = 1.0 / FADE_FRAMES;
                    deck.fade = if deck.playing { (deck.fade + step).min(1.0) } else { (deck.fade - step).max(0.0) };
                    channel.trim_level += (trim_target - channel.trim_level) * SMOOTHING;
                    channel.route_level += (route_target - channel.route_level) * SMOOTHING;
                    let samples = deck.ring.frame();
                    let mut stems = [[0.0f32; 2]; 4];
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
                    let ratio = deck.ring.ratio().max(0.1) as f32;
                    let context = FxContext { rate: self.rate as f32, beat_frames: deck.beat_frames / ratio };
                    for slot in channel.slots.iter_mut().filter(|slot| slot.on) {
                        let Some(unit) = slot.unit.as_mut() else { continue };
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
                        let wet = unit.process(input, &context);
                        strip[0] += slot.mix * (wet[0] - input[0]);
                        strip[1] += slot.mix * (wet[1] - input[1]);
                    }
                    deck.last = strip;
                    deck.ring.advance();
                } else if !deck.playing {
                    deck.fade = 0.0;
                }
                if deck.tail_left > 0 {
                    let weight = deck.tail_left as f32 / TAIL_FRAMES as f32;
                    strip[0] += deck.tail[0] * weight;
                    strip[1] += deck.tail[1] * weight;
                    deck.tail_left -= 1;
                }
                let trim = channel.trim_level * deck.fade;
                let main = [strip[0] * trim * channel.route_level, strip[1] * trim * channel.route_level];
                deck_peak[0] = deck_peak[0].max(main[0].abs());
                deck_peak[1] = deck_peak[1].max(main[1].abs());
                frame[0] += main[0];
                frame[1] += main[1];
                if pfl {
                    self.cue[position * 2] += strip[0] * trim;
                    self.cue[position * 2 + 1] += strip[1] * trim;
                }
            }
            if starved {
                self.telemetry.starved[index].fetch_add(1, Relaxed);
            }
            if deck.playing && deck.ring.position() >= deck.ring.frames as f64 {
                deck.playing = false;
            }
            for side in 0..2 {
                self.telemetry.deck_peak[index][side].fetch_max(deck_peak[side].to_bits(), Relaxed);
                for stem in 0..4 {
                    self.telemetry.stem_peak[index][stem][side].fetch_max(stem_peak[stem][side].to_bits(), Relaxed);
                }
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
