//! The control side of the engine: validates commands, feeds the audio callback through the lock-free queue and turns what
//! the callback and the workers publish into events.
//!
//! The control side never reads the audio thread's state to decide what a command means. It keeps a mirror of the
//! transport (see `Transport`) so that commands, events and `at` frames resolve to the same deck frames whether the
//! engine runs on a device or offline, which is what makes an export script sound like the live set.
mod capture;
mod deck;
mod mixing;
mod schedule;
mod session;

use crate::backend::{BackendError, Device, OutputBackend, Render, RenderFactory, Stream, StreamInfo, StreamRequest};
use crate::cache::{self, LoadError, Stems};
use crate::controls::Kind;
use crate::fx::Registry;
use crate::mixer::{Applied, Deck as RtDeck, Garbage, Mixer, Msg, Op, Outcome, Telemetry, DECKS, QUEUE_SLOTS};
use crate::protocol::*;
use crate::render::{self, DeckWorker, Event as DeckEvent, BLOCK, TARGET_AHEAD};
use mint_studio_mix::track::BeatMap;
use rtrb::{Consumer, Producer, RingBuffer};
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::atomic::Ordering::Relaxed;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

const ENGINE_VERSION: &str = env!("CARGO_PKG_VERSION");
const PLAYING_STATE_EVERY: Duration = Duration::from_micros(16_667);
const IDLE_STATE_EVERY: Duration = Duration::from_millis(100);
const METER_EVERY: Duration = Duration::from_micros(33_333);
const OUTPUT_STATE_EVERY: Duration = Duration::from_secs(1);
/// The callback acknowledges nothing for ops that carry this token.
const NO_ACK: u64 = 0;
/// Frames a paused deck still consumes while its fade-out finishes.
const FADE_FRAMES: u64 = 64;
/// Samples the headphone mix may wait in its ring, per channel pair, at most about a second.
const CUE_RING: usize = 1 << 17;

pub struct EngineConfig {
    /// The stem cache root, with `stems/<track_hash>/<model_id>/` below it.
    pub cache: PathBuf,
    pub request: StreamRequest,
}

/// What the callback has counted since the stream opened.
#[derive(Clone, Copy, Debug)]
pub struct Stats {
    pub callbacks: u64,
    pub late: u64,
    pub starved: u64,
    pub worst_callback_ms: f64,
    pub worst_wake_ms: f64,
}

impl Stats {
    pub fn xruns(&self) -> u64 {
        self.late + self.starved
    }
}

struct Request {
    deck: usize,
    generation: u64,
    seq: u64,
    client: Client,
    track_hash: TrackHash,
    model_id: ModelId,
    beat_grid: BeatGrid,
    start: Option<Position>,
    prepare: bool,
    requested: Instant,
}

struct Loaded {
    request: Request,
    stems: Result<Stems, LoadError>,
}

struct Waiting {
    seq: u64,
    start_frame: u64,
    load_ms: f64,
    loaded: Instant,
}

/// What the deck does when a cue or hot cue key is released.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Preview {
    Cue,
    Hot(usize),
}

/// How many frames the deck has consumed since its last load or seek, as a function of the engine frame.
///
/// Playing starts to consume at the frame the callback applies the command, and pausing keeps consuming for the
/// frames of its fade. Both are known when the command is sent, so the mirror needs nothing back from the callback.
struct Transport {
    frame: u64,
    consumed: u64,
    playing: bool,
    /// Later changes of state, by engine frame.
    plan: Vec<(u64, bool)>,
}

impl Transport {
    fn new(frame: u64) -> Self {
        Self { frame, consumed: 0, playing: false, plan: Vec::new() }
    }

    fn fold(&mut self, until: u64) {
        while self.plan.first().is_some_and(|(frame, _)| *frame <= until) {
            let (frame, playing) = self.plan.remove(0);
            if self.playing {
                self.consumed += frame.saturating_sub(self.frame);
            }
            self.frame = self.frame.max(frame);
            self.playing = playing;
        }
    }

    fn consumed_at(&self, at: u64) -> u64 {
        let (mut frame, mut consumed, mut playing) = (self.frame, self.consumed, self.playing);
        for &(change, state) in self.plan.iter().take_while(|(change, _)| *change < at) {
            if playing {
                consumed += change.saturating_sub(frame);
            }
            frame = frame.max(change);
            playing = state;
        }
        if playing {
            consumed += at.saturating_sub(frame);
        }
        consumed
    }

    fn playing_at(&self, at: u64) -> bool {
        self.plan.iter().take_while(|(change, _)| *change <= at).last().map_or(self.playing, |(_, state)| *state)
    }

    fn set(&mut self, at: u64, playing: bool) {
        self.plan.push((at, playing));
        self.plan.sort_by_key(|(change, _)| *change);
    }

    fn play(&mut self, at: u64) {
        self.set(at, true);
    }

    fn pause(&mut self, at: u64) {
        self.set(at + FADE_FRAMES, false);
    }

    /// The deck starts counting from zero at `at`.
    fn restart(&mut self, at: u64) {
        self.fold(at);
        self.consumed = 0;
        self.frame = at;
    }
}

struct Slot {
    worker: Option<DeckWorker>,
    epoch: u64,
    generation: u64,
    grid: Option<Arc<BeatMap>>,
    bpm: f64,
    beats_per_bar: u8,
    downbeat: f64,
    /// The tempo ratio the deck is heading for; a ramp passes through the values before it.
    tempo: f64,
    pitch: f64,
    keylock: bool,
    /// Where the deck was last sent, until the callback reports a position of this epoch.
    target: f64,
    waiting: Option<Waiting>,
    starved_seen: u64,
    ahead_state: RenderAheadState,
    last_state: Option<Instant>,
    last_ahead: Option<Instant>,
    transport: Transport,
    sync: SyncMode,
    sync_to: Option<usize>,
    cue_point: f64,
    preview: Option<Preview>,
    hotcues: [Option<f64>; 16],
}

impl Slot {
    fn new(frame: u64) -> Self {
        Self {
            worker: None,
            epoch: 0,
            generation: 0,
            grid: None,
            bpm: 120.0,
            beats_per_bar: 4,
            downbeat: 0.0,
            tempo: 1.0,
            pitch: 0.0,
            keylock: true,
            target: 0.0,
            waiting: None,
            starved_seen: 0,
            ahead_state: RenderAheadState::Ok,
            last_state: None,
            last_ahead: None,
            transport: Transport::new(frame),
            sync: SyncMode::Off,
            sync_to: None,
            cue_point: 0.0,
            preview: None,
            hotcues: [None; 16],
        }
    }

    fn rate(&self) -> f64 {
        self.worker.as_ref().map_or(44_100.0, |w| w.stems.sample_rate as f64)
    }

    fn frames(&self) -> f64 {
        self.worker.as_ref().map_or(0.0, |w| w.stems.frames as f64)
    }

    /// The source frame the callback is at, as far as the callback has published it.
    fn position(&self) -> f64 {
        match &self.worker {
            Some(worker) if worker.shared.position_epoch.load(Relaxed) == self.epoch => worker.shared.position().min(worker.stems.frames as f64),
            _ => self.target,
        }
    }

    /// The tempo ratio being played right now.
    fn ratio(&self) -> f64 {
        self.worker.as_ref().map_or(1.0, |w| w.shared.ratio())
    }

    fn beat(&self, position: f64) -> f64 {
        self.grid.as_ref().map_or(0.0, |grid| grid.beat(position))
    }
}

/// The meters as of the last `meter` event, which controls read.
#[derive(Default)]
struct Levels {
    deck: [f32; DECKS],
    stem: [[f32; 4]; DECKS],
    master: f32,
    cue: f32,
}

type Setting = (Kind, usize, usize, usize);

/// A second output stream for the headphone mix.
struct Aux {
    _stream: Box<dyn Stream>,
    route: ActiveRoute,
}

pub struct Engine {
    cache: PathBuf,
    backend: Box<dyn OutputBackend>,
    stream: Option<Box<dyn Stream>>,
    info: StreamInfo,
    request: StreamRequest,
    master_device: Option<String>,
    rate: u32,
    mixer: Arc<Mutex<Option<Mixer>>>,
    queue: Producer<Msg>,
    applied: Consumer<Applied>,
    garbage: Consumer<Garbage>,
    telemetry: Arc<Telemetry>,
    slots: [Slot; DECKS],
    tokens: HashMap<u64, (u64, Client, Option<Deck>)>,
    next_token: u64,
    /// Commands accepted with a future `at`, by token, until they take effect or are withdrawn.
    scheduled: BTreeMap<u64, schedule::Scheduled>,
    /// The command with `at` being accepted right now.
    scheduling: Option<schedule::Scheduling>,
    withdrawn_tx: Sender<u64>,
    withdrawn_rx: Receiver<u64>,
    loaded_tx: Sender<Loaded>,
    loaded_rx: Receiver<Loaded>,
    events: Vec<Event>,
    lead_ms: Vec<f64>,
    last_meter: Option<Instant>,
    last_output: Option<Instant>,
    last_xruns: u64,
    errors: u64,
    registry: Arc<Mutex<Registry>>,
    settings: HashMap<Setting, ControlValue>,
    levels: Levels,
    session: session::Session,
    cue: Option<Aux>,
    /// Where an offline engine collects the headphone mix.
    cue_tap: Option<Consumer<f32>>,
    capture: capture::Capture,
}

fn text(value: &str) -> NonEmpty {
    NonEmpty::try_from(if value.is_empty() { "-".to_string() } else { value.to_string() }).expect("a non-empty string is non-empty")
}

fn non_negative(value: f64) -> NonNegative {
    NonNegative::try_from(if value.is_finite() && value > 0.0 { value } else { 0.0 }).expect("zero and positive numbers are in range")
}

fn deck_of(index: usize) -> Deck {
    Deck::try_from(index as u8 + 1).expect("deck indices are 0 to 3")
}

fn peak(bits: [f32; 2]) -> Peak {
    [non_negative(bits[0] as f64), non_negative(bits[1] as f64)]
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn render_with(mixer: Arc<Mutex<Option<Mixer>>>) -> Render {
    Box::new(move |out| match mixer.try_lock() {
        Ok(mut guard) => match guard.as_mut() {
            Some(mixer) => mixer.render(out),
            None => out.fill(0.0),
        },
        Err(_) => out.fill(0.0),
    })
}

impl Engine {
    /// Opens the stream. Decks load at the stream's sample rate.
    pub fn open(config: EngineConfig, backend: impl OutputBackend + 'static) -> Result<Self, BackendError> {
        Self::open_shared(config, backend, Arc::new(Mutex::new(Registry::new())))
    }

    fn open_shared(config: EngineConfig, backend: impl OutputBackend + 'static, registry: Arc<Mutex<Registry>>) -> Result<Self, BackendError> {
        let (queue, queue_out) = RingBuffer::new(QUEUE_SLOTS);
        let (applied_in, applied) = RingBuffer::new(4096);
        let (garbage_in, garbage) = RingBuffer::new(64);
        let telemetry = Arc::new(Telemetry::default());
        let (shared, mixer) = (telemetry.clone(), Arc::new(Mutex::new(None)));
        let made = mixer.clone();
        let factory: RenderFactory = Box::new(move |rate, realtime| {
            *locked(&made) = Some(Mixer::new(rate, !realtime, queue_out, applied_in, garbage_in, shared));
            Ok(render_with(made.clone()))
        });
        let stream = backend.open(&config.request, None, factory)?;
        let info = stream.info().clone();
        let (loaded_tx, loaded_rx) = channel();
        let (withdrawn_tx, withdrawn_rx) = channel();
        let mut engine = Self {
            cache: config.cache,
            backend: Box::new(backend),
            stream: Some(stream),
            rate: info.sample_rate,
            info,
            request: config.request,
            master_device: None,
            mixer,
            queue,
            applied,
            garbage,
            telemetry,
            slots: std::array::from_fn(|_| Slot::new(0)),
            tokens: HashMap::new(),
            next_token: NO_ACK + 1,
            scheduled: BTreeMap::new(),
            scheduling: None,
            withdrawn_tx,
            withdrawn_rx,
            loaded_tx,
            loaded_rx,
            events: Vec::new(),
            lead_ms: Vec::new(),
            last_meter: None,
            last_output: None,
            last_xruns: 0,
            errors: 0,
            registry,
            settings: HashMap::new(),
            levels: Levels::default(),
            session: session::Session::default(),
            cue: None,
            cue_tap: None,
            capture: capture::Capture::default(),
        };
        if engine.offline() {
            let (producer, consumer) = RingBuffer::new(CUE_RING * 16);
            engine.raw(None, Op::CueSink(Some(producer)));
            engine.cue_tap = Some(consumer);
        }
        Ok(engine)
    }

    /// An offline engine renders when it is asked to and loads decks before it answers.
    fn offline(&self) -> bool {
        self.info.host.is_none()
    }

    /// Adds an effect that decks can load with `deck.fx.unit`.
    pub fn register_effect(&self, id: &str, factory: impl Fn(u32) -> Box<dyn crate::fx::Effect> + Send + Sync + 'static) {
        locked(&self.registry).register(id, factory);
    }

    pub fn info(&self) -> &StreamInfo {
        &self.info
    }

    pub fn devices(&self) -> Vec<Device> {
        self.backend.devices()
    }

    pub fn stats(&self) -> Stats {
        let t = &self.telemetry;
        Stats { callbacks: t.callbacks.load(Relaxed), late: t.late.load(Relaxed), starved: t.starved_total(), worst_callback_ms: t.worst_callback_ns.load(Relaxed) as f64 / 1e6, worst_wake_ms: t.worst_wake_ns.load(Relaxed) as f64 / 1e6 }
    }

    /// The engine frame: how many frames the callback has produced.
    pub fn frame(&self) -> u64 {
        self.telemetry.clock.load(Relaxed)
    }

    /// Renders frames of interleaved stereo; only an offline engine can.
    pub fn render(&mut self, frames: usize) -> Option<Vec<f32>> {
        self.stream.as_mut()?.pull(frames)
    }

    /// The headphone mix an offline engine has rendered since the last call, as interleaved stereo.
    pub fn take_cue(&mut self) -> Vec<f32> {
        let mut out = Vec::new();
        if let Some(tap) = self.cue_tap.as_mut() {
            while let Ok(sample) = tap.pop() {
                out.push(sample);
            }
        }
        out
    }

    /// Reads one JSON command; a message that is not a command answers an `error`.
    pub fn handle_text(&mut self, text_in: &str) {
        match Command::parse(text_in) {
            Ok(command) => self.handle(command),
            Err(e) => self.error(e.seq, e.client, e.code, &e.message, None),
        }
    }

    pub fn handle(&mut self, command: Command) {
        let errors = self.errors;
        // `control.set` hands its command on to `handle`, which tracks it.
        let before = (command.at.is_some() && !matches!(command.body, CommandBody::ControlSet { .. })).then(|| self.begin_scheduling(&command.body));
        self.dispatch(&command);
        let accepted = self.errors == errors;
        if accepted {
            self.remember(&command.body);
        }
        if let Some(before) = before {
            self.end_scheduling(&command, before, accepted);
        }
    }

    fn dispatch(&mut self, command: &Command) {
        if command.at.is_some() && !takes_at(&command.body) {
            return self.refuse(command, "`at` on this command");
        }
        let at = match self.resolve_at(command) {
            Ok(at) => at,
            Err(()) => return,
        };
        if let Some(scheduling) = self.scheduling.as_mut() {
            scheduling.frame = at;
        }
        match &command.body {
            CommandBody::Hello { protocol } => {
                if protocol.major != PROTOCOL.major {
                    return self.fail(command, ErrorCode::VersionMismatch, format!("this engine speaks protocol {}", PROTOCOL.major));
                }
                self.emit(EventBody::Hello { engine_version: text(ENGINE_VERSION), protocol: PROTOCOL, sample_rate: self.info.sample_rate });
                self.ack(command);
            }
            CommandBody::CapabilitiesQuery => {
                let host = self.info.host;
                let devices = host.map_or_else(Vec::new, |host| {
                    self.backend
                        .devices()
                        .into_iter()
                        .map(|d| DeviceCaps { device_id: text(&d.id), name: text(&d.name), host, modes: d.modes, min_frames: d.min_frames, default_frames: d.default_frames, supported_rates: d.rates, exclusive_formats: d.exclusive_formats, channels: d.channels, is_default: d.is_default })
                        .collect()
                });
                self.emit(EventBody::Capabilities { devices });
                self.ack(command);
            }
            CommandBody::OutputConfigure { host, mode, buffer_frames, sample_rate, sample_format, allow_fallback, master, cue } => {
                self.output_configure(command, mixing::Configure { host: *host, mode: *mode, buffer_frames: *buffer_frames, sample_rate: *sample_rate, sample_format: *sample_format, allow_fallback: *allow_fallback, master: master.as_ref(), cue: cue.as_ref() })
            }
            CommandBody::DeckLoad { deck, stems, beat_grid, start, prepare, .. } => self.load(command, deck.get() as usize - 1, stems, beat_grid, *start, prepare.unwrap_or(false)),
            CommandBody::DeckEject { deck } => self.eject(command, *deck),
            CommandBody::DeckPlay { deck } => self.play(command, *deck, at),
            CommandBody::DeckPause { deck } => self.pause(command, *deck, at),
            CommandBody::DeckCue { deck, action } => self.cue_key(command, *deck, *action),
            CommandBody::DeckSeek { deck, to, relative, quantize } => {
                if quantize == &Some(true) {
                    return self.refuse(command, "a quantized seek");
                }
                self.seek(command, *deck, *to, relative.unwrap_or(false));
            }
            CommandBody::DeckTempo { deck, ratio, bpm, ramp } => self.tempo(command, *deck, ratio.map(TempoRatio::get), bpm.map(Bpm::get), *ramp, at),
            CommandBody::DeckKeylock { deck, on } => self.deck_event_command(command, *deck, at, DeckEvent::Keylock(*on), |slot| slot.keylock = *on),
            CommandBody::DeckPitch { deck, semitones } => self.deck_event_command(command, *deck, at, DeckEvent::Pitch(semitones.get()), |slot| slot.pitch = semitones.get()),
            CommandBody::DeckSync { deck, mode, to } => self.sync(command, *deck, *mode, *to),
            CommandBody::DeckLoopSet { deck, beats, start, enable } => {
                let start = start.map(|position| self.slots[deck.get() as usize - 1].position_frames(position));
                self.deck_event_command(command, *deck, at, DeckEvent::LoopSet { beats: beats.get(), start, enable: enable.unwrap_or(true) }, |_| {})
            }
            CommandBody::DeckLoopActive { deck, on } => self.deck_event_command(command, *deck, at, DeckEvent::LoopActive(*on), |_| {}),
            CommandBody::DeckLoopResize { deck, factor } => self.deck_event_command(command, *deck, at, DeckEvent::LoopResize(factor.get()), |_| {}),
            CommandBody::DeckLoopMove { deck, beats } => self.deck_event_command(command, *deck, at, DeckEvent::LoopMove(beats.get()), |_| {}),
            CommandBody::DeckLoopRoll { deck, beats, on } => self.deck_event_command(command, *deck, at, DeckEvent::LoopRoll { beats: beats.get(), on: *on }, |_| {}),
            CommandBody::DeckLoopClear { deck } => self.deck_event_command(command, *deck, at, DeckEvent::LoopClear, |_| {}),
            CommandBody::DeckHotcueSet { deck, index, position } => self.hotcue_set(command, *deck, index.get() as usize - 1, *position),
            CommandBody::DeckHotcueTrigger { deck, index, action } => self.hotcue_trigger(command, *deck, index.get() as usize - 1, *action),
            CommandBody::DeckHotcueClear { deck, index } => self.hotcue_clear(command, *deck, index.get() as usize - 1),
            CommandBody::DeckStemGain { deck, stem, gain } => self.send(command, None, at, Op::StemGain { deck: deck.get() as usize - 1, stem: stem.index(), gain: gain.get() as f32 }),
            CommandBody::DeckStemKill { deck, stem, on } => self.send(command, None, at, Op::StemKill { deck: deck.get() as usize - 1, stem: stem.index(), on: *on }),
            CommandBody::DeckStemSolo { deck, stem, on } => self.send(command, None, at, Op::StemSolo { deck: deck.get() as usize - 1, stem: stem.index(), on: *on }),
            CommandBody::DeckFxUnit { deck, slot, unit, stems } => self.fx_unit(command, *deck, *slot, unit.as_ref(), stems.as_deref(), at),
            CommandBody::DeckFxOn { deck, slot, on } => self.send(command, None, at, Op::FxOn { deck: deck.get() as usize - 1, slot: slot.get() as usize - 1, on: *on }),
            CommandBody::DeckFxMix { deck, slot, mix } => self.send(command, None, at, Op::FxMix { deck: deck.get() as usize - 1, slot: slot.get() as usize - 1, mix: mix.get() as f32 }),
            CommandBody::DeckFxParam { deck, slot, param, value } => self.send(command, None, at, Op::FxParam { deck: deck.get() as usize - 1, slot: slot.get() as usize - 1, param: param.get() as usize - 1, value: value.get() as f32 }),
            CommandBody::DeckEq { deck, band, gain } => self.send(command, None, at, Op::EqGain { deck: deck.get() as usize - 1, band: *band as usize, gain: gain.get() as f32 }),
            CommandBody::DeckEqKill { deck, band, on } => self.send(command, None, at, Op::EqKill { deck: deck.get() as usize - 1, band: *band as usize, on: *on }),
            CommandBody::DeckFilter { deck, value } => self.send(command, None, at, Op::Filter { deck: deck.get() as usize - 1, value: value.get() as f32 }),
            CommandBody::MixerCrossfader { value } => self.send(command, None, at, Op::Crossfader(value.get() as f32)),
            CommandBody::MixerCrossfaderCurve { curve } => self.send(command, None, at, Op::Curve(*curve)),
            CommandBody::MixerDeckGain { deck, gain } => self.send(command, None, at, Op::DeckGain { deck: deck.get() as usize - 1, gain: gain.get() as f32 }),
            CommandBody::MixerDeckFader { deck, value } => self.send(command, None, at, Op::DeckFader { deck: deck.get() as usize - 1, value: value.get() as f32 }),
            CommandBody::MixerDeckXfade { deck, side } => self.send(command, None, at, Op::Xfade { deck: deck.get() as usize - 1, side: *side }),
            CommandBody::MixerCueRoute { deck, on } => self.send(command, None, at, Op::Pfl { deck: deck.get() as usize - 1, on: *on }),
            CommandBody::MixerCueMix { value } => self.send(command, None, at, Op::CueMix(value.get() as f32)),
            CommandBody::MixerCueGain { gain } => self.send(command, None, at, Op::CueGain(gain.get() as f32)),
            CommandBody::MixerMasterGain { gain } => self.send(command, None, at, Op::MasterGain(gain.get() as f32)),
            CommandBody::RecordConfigure { directory, format, bit_depth } => self.record_configure(command, directory.as_ref(), *format, *bit_depth),
            CommandBody::RecordStart { path } => self.record_start(command, path.as_ref()),
            CommandBody::RecordStop => self.record_stop(command),
            CommandBody::ExportStart { export_id, path, format, sample_rate, bit_depth, duration_frames, script } => self.export_start(command, capture::ExportSpec { id: export_id.clone(), path: path.as_str().into(), format: *format, rate: sample_rate.get(), bits: bit_depth.get(), frames: duration_frames.get(), script: script.clone() }),
            CommandBody::ExportCancel { export_id } => self.export_cancel(command, export_id),
            CommandBody::ScheduleCancel { filter } => self.schedule_cancel(command, filter),
            CommandBody::ControlSet { path, value } => self.control_set(command, path, value),
            CommandBody::StateSubscribe { id, paths, rate_hz } => self.subscribe(command, id, paths, rate_hz.get()),
            CommandBody::StateUnsubscribe { id } => self.unsubscribe(command, id),
            other => {
                let name = serde_json::to_value(other).ok().and_then(|v| v.get("cmd").and_then(|c| c.as_str().map(String::from))).unwrap_or_default();
                self.refuse(command, &name);
            }
        }
    }

    /// Collects what the callback and the workers have to say, and returns every event since the last call.
    pub fn poll(&mut self) -> Vec<Event> {
        while let Ok(garbage) = self.garbage.pop() {
            garbage.release();
        }
        while let Ok(applied) = self.applied.pop() {
            self.applied_op(applied);
        }
        while let Ok(loaded) = self.loaded_rx.try_recv() {
            self.finish_load(loaded);
        }
        while let Ok(token) = self.withdrawn_rx.try_recv() {
            self.withdrawn(token, false);
        }
        self.forget_scheduled();
        let now = Instant::now();
        self.deck_events(now);
        self.output_events(now);
        self.session_events(now);
        self.capture_events(now);
        std::mem::take(&mut self.events)
    }

    fn emit(&mut self, body: EventBody) {
        self.events.push(Event { frame: self.frame(), body });
    }

    fn ack(&mut self, command: &Command) {
        self.ack_at(command, self.frame());
    }

    fn ack_at(&mut self, command: &Command, applied_frame: u64) {
        self.emit(EventBody::Ack { seq: command.seq, client: command.client, applied_frame, late: None });
    }

    fn error(&mut self, seq: Option<u64>, client: Option<Client>, code: ErrorCode, message: &str, deck: Option<Deck>) {
        self.errors += 1;
        self.emit(EventBody::Error { seq, client, code, message: text(message), deck, export_id: None });
    }

    fn fail(&mut self, command: &Command, code: ErrorCode, message: String) {
        self.error(Some(command.seq), Some(command.client), code, &message, None);
    }

    fn refuse(&mut self, command: &Command, what: &str) {
        self.fail(command, ErrorCode::UnsupportedCommand, format!("{what} is not supported by this engine yet"));
    }

    /// The deck's index when it has a track.
    fn loaded(&mut self, command: &Command, deck: Deck) -> Option<usize> {
        let index = deck.get() as usize - 1;
        if self.slots[index].worker.is_some() {
            return Some(index);
        }
        self.error(Some(command.seq), Some(command.client), ErrorCode::DeckEmpty, "the deck has no track", Some(deck));
        None
    }

    /// Queues an op for the callback without waiting for an acknowledgement. False when the queue is full.
    fn raw(&mut self, at: Option<u64>, op: Op) -> bool {
        self.queue.push(Msg { token: NO_ACK, at, op }).is_ok()
    }

    /// Queues an op for the callback; the `ack` follows when the callback has applied it.
    fn send(&mut self, command: &Command, deck: Option<Deck>, at: Option<u64>, op: Op) {
        let token = match self.scheduling.as_mut() {
            Some(scheduling) => {
                scheduling.mixer = true;
                scheduling.token
            }
            None => self.take_token(),
        };
        self.tokens.insert(token, (command.seq, command.client, deck));
        if self.queue.push(Msg { token, at, op }).is_err() {
            self.tokens.remove(&token);
            self.fail(command, ErrorCode::QueueFull, "the audio thread is not reading commands".into());
        }
    }

    fn take_token(&mut self) -> u64 {
        self.next_token += 1;
        self.next_token - 1
    }

    fn applied_op(&mut self, applied: Applied) {
        let Some((seq, client, deck)) = self.tokens.remove(&applied.token) else { return };
        if applied.outcome != Outcome::Cancelled {
            self.scheduled.remove(&applied.token);
        }
        match applied.outcome {
            Outcome::Applied | Outcome::Late => self.events.push(Event { frame: applied.frame, body: EventBody::Ack { seq, client, applied_frame: applied.frame, late: (applied.outcome == Outcome::Late).then_some(true) } }),
            Outcome::SchedulerFull => self.error(Some(seq), Some(client), ErrorCode::SchedulerFull, "256 commands are already waiting", deck),
            Outcome::DeckNotReady => self.error(Some(seq), Some(client), ErrorCode::DeckNotReady, "the deck was not ready when the command fired", deck),
            Outcome::Cancelled => self.withdrawn(applied.token, true),
        }
    }

    fn load(&mut self, command: &Command, index: usize, stems: &CacheRef, grid: &BeatGrid, start: Option<Position>, prepare: bool) {
        let slot = &mut self.slots[index];
        slot.generation += 1;
        let request = Request {
            deck: index,
            generation: slot.generation,
            seq: command.seq,
            client: command.client,
            track_hash: stems.track_hash.clone(),
            model_id: stems.model_id.clone(),
            beat_grid: grid.clone(),
            start,
            prepare,
            requested: Instant::now(),
        };
        let (cache, rate) = (self.cache.clone(), self.info.sample_rate);
        self.ack(command);
        if self.offline() {
            let stems = cache::load(&cache, &request.track_hash, &request.model_id, rate);
            return self.finish_load(Loaded { request, stems });
        }
        let tx = self.loaded_tx.clone();
        std::thread::spawn(move || {
            let stems = cache::load(&cache, &request.track_hash, &request.model_id, rate);
            // The engine being gone is the only way this fails, and then nobody waits for the track.
            tx.send(Loaded { request, stems }).ok();
        });
    }

    fn finish_load(&mut self, Loaded { request: loaded, stems }: Loaded) {
        let index = loaded.deck;
        if loaded.generation != self.slots[index].generation {
            return;
        }
        let deck = deck_of(index);
        let stems = match stems {
            Ok(stems) => stems,
            Err(e) => return self.error(Some(loaded.seq), Some(loaded.client), e.code, &e.message, Some(deck)),
        };
        let rate = stems.sample_rate as f64;
        let beats: Vec<f64> = loaded.beat_grid.beats.iter().map(|beat| beat.get() * rate).collect();
        let Some(grid) = BeatMap::new(beats) else {
            return self.error(Some(loaded.seq), Some(loaded.client), ErrorCode::InvalidValue, "the beat grid needs two ascending beats", Some(deck));
        };
        let (frames, now, inline) = (stems.frames, self.frame(), self.offline());
        let generation = self.slots[index].generation;
        let mut slot = Slot::new(now);
        slot.generation = generation;
        slot.epoch = self.slots[index].epoch + 1;
        slot.grid = Some(Arc::new(grid));
        slot.bpm = loaded.beat_grid.bpm.get();
        slot.beats_per_bar = loaded.beat_grid.beats_per_bar.map_or(4, |b| b.get());
        slot.downbeat = loaded.beat_grid.downbeat_index as f64;
        slot.transport.plan.clear();
        self.slots[index] = slot;
        let slot = &mut self.slots[index];
        let start = loaded.start.map_or(0.0, |position| slot.position_frames_with(position, rate)).clamp(0.0, frames as f64);
        slot.target = start;
        let beat_frames = (self.rate as f64 * 60.0 / slot.bpm) as f32;
        let grid = slot.grid.clone().expect("the grid was just set");
        let (worker, ring) = render::spawn(Arc::new(stems), grid, self.rate, slot.epoch, start, inline, self.withdrawn_tx.clone());
        slot.worker = Some(worker);
        let (epoch, bpm, beats_per_bar) = (slot.epoch, slot.bpm, slot.beats_per_bar);
        let load_ms = loaded.requested.elapsed().as_secs_f64() * 1000.0;
        slot.waiting = (loaded.prepare && !inline).then(|| Waiting { seq: loaded.seq, start_frame: start as u64, load_ms, loaded: Instant::now() });
        if !loaded.prepare {
            self.lead_ms.push(load_ms);
        }
        if !self.raw(None, Op::Load { deck: index, rt: Box::new(RtDeck::new(ring, beat_frames)) }) {
            return self.error(Some(loaded.seq), Some(loaded.client), ErrorCode::QueueFull, "the audio thread is not reading commands", Some(deck));
        }
        self.emit(EventBody::DeckLoaded {
            seq: loaded.seq,
            deck,
            track_hash: loaded.track_hash,
            model_id: loaded.model_id,
            duration_frames: Positive::try_from(frames as u64).expect("a loaded deck has frames"),
            sample_rate: rate as u32,
            bpm: Bpm::try_from(bpm).expect("a beat grid's tempo is in range"),
            beats_per_bar: BeatsPerBar::try_from(beats_per_bar).expect("a beat grid's bar is in range"),
            epoch,
            load_ms: non_negative(load_ms),
        });
        if loaded.prepare && inline {
            self.emit(EventBody::DeckReady { seq: loaded.seq, deck, epoch, start_frame: start as u64, ahead_frames: 0, prime_ms: non_negative(0.0) });
        }
    }

    fn eject(&mut self, command: &Command, deck: Deck) {
        let index = deck.get() as usize - 1;
        let (generation, epoch, now) = (self.slots[index].generation + 1, self.slots[index].epoch + 1, self.frame());
        self.slots[index] = Slot { generation, epoch, ..Slot::new(now) };
        for slot in &mut self.slots {
            if slot.sync_to == Some(index) {
                slot.sync = SyncMode::Off;
                slot.sync_to = None;
            }
        }
        self.send(command, Some(deck), None, Op::Eject { deck: index });
    }

    fn deck_events(&mut self, now: Instant) {
        let (mut peaks, mut any) = ([None; DECKS], false);
        let meter_due = self.last_meter.is_none_or(|last| now - last >= METER_EVERY);
        for index in 0..DECKS {
            let deck = deck_of(index);
            let playing = self.telemetry.playing[index].load(Relaxed);
            let state = self.deck_state(index, playing);
            let slot = &mut self.slots[index];
            let Some(worker) = &slot.worker else { continue };
            any = true;
            let ahead = worker.shared.ahead.load(Relaxed);
            let primed = worker.shared.position_epoch.load(Relaxed) == slot.epoch;
            let epoch = slot.epoch;
            if let Some(waiting) = &slot.waiting {
                if primed && ahead >= TARGET_AHEAD as u64 {
                    let prime_ms = waiting.loaded.elapsed().as_secs_f64() * 1000.0;
                    let (seq, start_frame) = (waiting.seq, waiting.start_frame);
                    self.lead_ms.push(waiting.load_ms + prime_ms);
                    slot.waiting = None;
                    self.events.push(Event { frame: self.telemetry.clock.load(Relaxed), body: EventBody::DeckReady { seq, deck, epoch, start_frame, ahead_frames: ahead, prime_ms: non_negative(prime_ms) } });
                    continue;
                }
            }
            let every = if playing { PLAYING_STATE_EVERY } else { IDLE_STATE_EVERY };
            if slot.last_state.is_none_or(|last| now - last >= every) {
                slot.last_state = Some(now);
                self.events.push(Event { frame: self.telemetry.clock.load(Relaxed), body: state });
            }
            let slot = &mut self.slots[index];
            let starved = self.telemetry.starved[index].load(Relaxed);
            let state = if starved > slot.starved_seen {
                RenderAheadState::Starved
            } else if ahead < TARGET_AHEAD as u64 / 2 {
                RenderAheadState::Low
            } else {
                RenderAheadState::Ok
            };
            slot.starved_seen = starved;
            if state != slot.ahead_state || slot.last_ahead.is_none_or(|last| now - last >= OUTPUT_STATE_EVERY) {
                slot.ahead_state = state;
                slot.last_ahead = Some(now);
                self.events.push(Event { frame: self.telemetry.clock.load(Relaxed), body: EventBody::RenderAhead { deck, ahead_frames: ahead, target_frames: Positive::try_from(TARGET_AHEAD as u64).expect("the target is positive"), state } });
            }
            if meter_due {
                let t = &self.telemetry;
                let taken = |bits: &[std::sync::atomic::AtomicU32; 2]| [Telemetry::take_peak(&bits[0]), Telemetry::take_peak(&bits[1])];
                let (deck_peak, stem_peaks) = (taken(&t.deck_peak[index]), [0, 1, 2, 3].map(|stem| taken(&t.stem_peak[index][stem])));
                self.levels.deck[index] = deck_peak[0].max(deck_peak[1]);
                for (stem, pair) in stem_peaks.iter().enumerate() {
                    self.levels.stem[index][stem] = pair[0].max(pair[1]);
                }
                peaks[index] = Some(DeckMeter { deck, peak: peak(deck_peak), stems: StemPeaks { voice: peak(stem_peaks[0]), drums: peak(stem_peaks[1]), bass: peak(stem_peaks[2]), rest: peak(stem_peaks[3]) } });
            }
        }
        if any && meter_due {
            self.last_meter = Some(now);
            let t = &self.telemetry;
            let master = [Telemetry::take_peak(&t.master_peak[0]), Telemetry::take_peak(&t.master_peak[1])];
            let cue = [Telemetry::take_peak(&t.cue_peak[0]), Telemetry::take_peak(&t.cue_peak[1])];
            self.levels.master = master[0].max(master[1]);
            self.levels.cue = cue[0].max(cue[1]);
            self.emit(EventBody::Meter { master: peak(master), cue: peak(cue), decks: peaks.into_iter().flatten().collect() });
        }
    }

    fn deck_state(&self, index: usize, playing: bool) -> EventBody {
        let slot = &self.slots[index];
        let position = slot.position();
        let beat = slot.beat(position);
        let per_bar = slot.beats_per_bar as f64;
        let since_downbeat = beat - slot.downbeat;
        let ratio = slot.ratio().clamp(0.5, 2.0);
        let looping = slot.worker.as_ref().and_then(|w| w.shared.looping()).map(|(start, end, active)| LoopState { active, start_beat: non_negative(slot.beat(start)), end_beat: non_negative(slot.beat(end)) });
        EventBody::DeckState {
            deck: deck_of(index),
            epoch: slot.epoch,
            loaded: slot.worker.is_some(),
            playing,
            position_frame: position as u64,
            beat: non_negative(beat),
            bar: (since_downbeat / per_bar).floor().max(0.0) as u64,
            step: Step::try_from((since_downbeat.rem_euclid(per_bar) * 4.0) as u8).unwrap_or(Step::try_from(0).expect("zero is a step")),
            bpm: Bpm::try_from((slot.bpm * ratio).clamp(20.0, 400.0)).expect("a clamped tempo is in range"),
            tempo_ratio: TempoRatio::try_from(ratio).expect("the ratio was clamped"),
            pitch_semitones: Semitones::try_from(slot.pitch).expect("pitch was validated"),
            keylock: slot.keylock,
            sync: slot.sync,
            sync_locked: self.sync_locked(index),
            looping,
        }
    }

    fn output_events(&mut self, now: Instant) {
        let stats = self.stats();
        if stats.xruns() != self.last_xruns {
            self.last_xruns = stats.xruns();
            self.emit(EventBody::Xrun { count: stats.xruns(), late_count: stats.late, starved_count: stats.starved, worst_wake_ms: non_negative(stats.worst_wake_ms) });
        }
        let Some(host) = self.info.host else { return };
        if self.last_output.is_none_or(|last| now - last >= OUTPUT_STATE_EVERY) {
            self.last_output = Some(now);
            let route = ActiveRoute { device_id: text(&self.info.device_id), name: text(&self.info.name), channel_pair: ChannelPair::try_from(0).expect("zero is a channel pair") };
            let lead = (!self.lead_ms.is_empty()).then(|| {
                let mut sorted = self.lead_ms.clone();
                sorted.sort_by(f64::total_cmp);
                non_negative(sorted[((sorted.len() as f64 * 0.95).ceil() as usize).clamp(1, sorted.len()) - 1])
            });
            let info = self.info.clone();
            let cue = self.cue.as_ref().map(|aux| aux.route.clone());
            self.emit(EventBody::OutputState {
                host,
                mode: info.mode,
                master: route,
                cue,
                sample_rate: info.sample_rate,
                requested_frames: info.requested_frames,
                granted_frames: info.granted_frames,
                reported_latency_ms: non_negative(info.reported_latency_ms),
                measured_round_trip_ms: None,
                render_ahead_frames: TARGET_AHEAD as u64,
                load_lead_ms: lead,
                fallback_from: info.fallback_from.map(|(mode, reason)| FallbackFrom { mode, reason: text(&reason) }),
            });
        }
    }
}

/// Whether a command may wait for an `at` frame.
fn takes_at(body: &CommandBody) -> bool {
    !matches!(
        body,
        CommandBody::Hello { .. }
            | CommandBody::CapabilitiesQuery
            | CommandBody::OutputConfigure { .. }
            | CommandBody::OutputCalibrate { .. }
            | CommandBody::DeckLoad { .. }
            | CommandBody::DeckEject { .. }
            | CommandBody::DeckCue { .. }
            | CommandBody::DeckSeek { .. }
            | CommandBody::DeckSync { .. }
            | CommandBody::DeckHotcueSet { .. }
            | CommandBody::DeckHotcueTrigger { .. }
            | CommandBody::DeckHotcueClear { .. }
            | CommandBody::RecordConfigure { .. }
            | CommandBody::RecordStart { .. }
            | CommandBody::RecordStop
            | CommandBody::ExportStart { .. }
            | CommandBody::ExportCancel { .. }
            | CommandBody::ScheduleCancel { .. }
            | CommandBody::StateSubscribe { .. }
            | CommandBody::StateUnsubscribe { .. }
    )
}

/// The block that follows `consumed` frames of a deck's own counter.
fn next_block(consumed: u64) -> u64 {
    consumed.div_ceil(BLOCK as u64) * BLOCK as u64
}
