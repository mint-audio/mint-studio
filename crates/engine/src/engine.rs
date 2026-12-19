//! The control side of the engine: validates commands, feeds the audio callback through the lock-free queue and turns what
//! the callback and the workers publish into events.
//!
//! The control side never reads the audio thread's state to decide what a command means. It keeps a mirror of the
//! transport (see `Transport`) so that commands, events and `at` frames resolve to the same deck frames whether the
//! engine runs on a device or offline, which is what makes an export script sound like the live set.
mod capture;
mod clock;
mod deck;
mod edit;
mod grid;
mod mixing;
mod pads;
mod schedule;
mod session;

use crate::backend::{BackendError, Device, Null, OutputBackend, Render, RenderFactory, Stream, StreamInfo, StreamRequest};
use crate::cache::{self, LoadError, Stems};
use crate::clock::Key;
use crate::controls::Kind;
use crate::edit::{self as timeline, EditList};
use crate::fx::Registry;
use crate::mixer::{Applied, Deck as RtDeck, Garbage, Mixer, Msg, Op, Outcome, Rack, Rings, Telemetry, DECKS, FX_SLOTS, QUEUE_SLOTS, RACKS};
use crate::pads::{Report, ROWS};
use crate::protocol::*;
use crate::render::{self, DeckWorker, Event as DeckEvent, Landing, Reposition, BLOCK, TARGET_AHEAD};
use grid::GridSpec;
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
/// The tempo a deck reports before a track with a grid gives it one.
const CLOCK_BPM: f64 = 120.0;

/// What this engine implements of protocol 1.2 (`hello.features`). Commands and controls of the features missing here
/// answer `unsupported_command`.
pub(crate) const FEATURES: [Feature; 17] = [
    Feature::Clock,
    Feature::PadGrid,
    Feature::ClipCapture,
    Feature::EditList,
    Feature::OutputNone,
    Feature::Gridless,
    Feature::MixLoad,
    Feature::QuantizedSeek,
    Feature::Slip,
    Feature::Reverse,
    Feature::SavedLoops,
    Feature::BeatgridEdit,
    Feature::Trim,
    Feature::JogBend,
    Feature::FxCatalog,
    Feature::FxMaster,
    Feature::FxRelease,
];

pub(crate) fn serves(feature: Feature) -> bool {
    FEATURES.contains(&feature)
}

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

/// Where a deck's audio comes from: a stem cache entry, or (1.2) the unsplit mix.
#[derive(Clone)]
pub(super) enum Source {
    Stems(CacheRef),
    Mix(MixSource),
}

impl Source {
    fn track_hash(&self) -> &TrackHash {
        match self {
            Source::Stems(stems) => &stems.track_hash,
            Source::Mix(mix) => &mix.track_hash,
        }
    }
}

struct Request {
    spec: deck::LoadSpec,
    generation: u64,
    seq: u64,
    client: Client,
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
    /// The deck's sample rate, which is the engine's.
    rate: f64,
    /// The beat grid in source frames; none on a gridless deck.
    grid: Option<Arc<BeatMap>>,
    /// The same grid as the wire carries it, and the one `deck.load` gave, which `deck.beatgrid.reset` returns to.
    spec: Option<GridSpec>,
    loaded_spec: Option<GridSpec>,
    bpm: f64,
    beats_per_bar: u8,
    downbeat: f64,
    /// Loaded from the unsplit mix: the one part plays as `rest`.
    mix_only: bool,
    /// The track the deck holds, so that its stems can be attached under a mix-only deck.
    track_hash: Option<TrackHash>,
    /// The tempo ratio the deck is heading for; a ramp passes through the values before it.
    tempo: f64,
    pitch: f64,
    keylock: bool,
    /// The edit list the deck plays, on its grid; none plays the track.
    edit: Option<Arc<EditList>>,
    /// The loop as the deck's commands leave it, in source frames, ahead of the worker publishing it: what a loop
    /// command on a deck with an edit list is checked against.
    loop_sent: Option<(f64, f64)>,
    /// Where on the timeline the deck was last sent, until the callback reports a position of this epoch.
    target: f64,
    waiting: Option<Waiting>,
    starved_seen: u64,
    ahead_state: RenderAheadState,
    last_state: Option<Instant>,
    last_ahead: Option<Instant>,
    transport: Transport,
    sync: SyncMode,
    sync_to: Option<usize>,
    /// Synced to the master clock rather than to a deck.
    sync_clock: bool,
    /// While following the clock, the engine frame before which a bend it was sent is still being played.
    bend_until: u64,
    cue_point: f64,
    preview: Option<Preview>,
    hotcues: [Option<f64>; 16],
    /// Saved loops as source frames: start and end.
    saved_loops: [Option<(f64, f64)>; 8],
    quantize: bool,
    slip: bool,
    reverse: bool,
    censor: bool,
    /// The hot cue held while slip is on, which returns to the shadow when released.
    held: Option<usize>,
    /// Engine frames of the recent `deck.beatgrid.tap`s.
    taps: Vec<u64>,
}

impl Slot {
    fn new(frame: u64) -> Self {
        Self {
            worker: None,
            epoch: 0,
            generation: 0,
            rate: 48_000.0,
            grid: None,
            spec: None,
            loaded_spec: None,
            bpm: CLOCK_BPM,
            beats_per_bar: 4,
            downbeat: 0.0,
            mix_only: false,
            track_hash: None,
            tempo: 1.0,
            pitch: 0.0,
            keylock: true,
            edit: None,
            loop_sent: None,
            target: 0.0,
            waiting: None,
            starved_seen: 0,
            ahead_state: RenderAheadState::Ok,
            last_state: None,
            last_ahead: None,
            transport: Transport::new(frame),
            sync: SyncMode::Off,
            sync_to: None,
            sync_clock: false,
            bend_until: 0,
            cue_point: 0.0,
            preview: None,
            hotcues: [None; 16],
            saved_loops: [None; 8],
            quantize: false,
            slip: false,
            reverse: false,
            censor: false,
            held: None,
            taps: Vec::new(),
        }
    }

    fn rate(&self) -> f64 {
        self.rate
    }

    /// Whether the deck plays backwards (`deck.reverse` or a held `deck.censor`).
    fn backwards(&self) -> bool {
        self.reverse || self.censor
    }

    fn frames(&self) -> f64 {
        self.worker.as_ref().map_or(0.0, |w| w.stems.frames as f64)
    }

    /// The timeline's length: the edit list's, or the track's.
    fn end(&self) -> f64 {
        self.edit.as_ref().map_or(self.frames(), |edit| edit.frames())
    }

    /// Whether the callback has published a position of this epoch.
    fn published(&self) -> Option<&DeckWorker> {
        self.worker.as_ref().filter(|worker| worker.shared.position_epoch.load(Relaxed) == self.epoch)
    }

    /// The source frame the callback is at, as far as the callback has published it.
    fn position(&self) -> f64 {
        match self.published() {
            Some(worker) => worker.shared.position().min(worker.stems.frames as f64),
            None => timeline::source(self.edit.as_deref(), self.target).0,
        }
    }

    /// Where the callback is on the timeline, as far as it has published it.
    fn line(&self) -> f64 {
        match self.published() {
            Some(worker) => worker.shared.line().min(self.end()),
            None => self.target,
        }
    }


    /// The tempo ratio being played right now.
    fn ratio(&self) -> f64 {
        self.velocity().abs()
    }

    /// Source frames per output frame right now; negative while playing backwards.
    fn velocity(&self) -> f64 {
        self.worker.as_ref().map_or(1.0, |w| w.shared.velocity())
    }

    /// Slip's shadow playhead on the timeline, as the callback last published it.
    fn shadow(&self) -> Option<f64> {
        self.published().and_then(|w| w.shared.shadow())
    }

    fn beat(&self, position: f64) -> f64 {
        self.grid.as_ref().map_or(0.0, |grid| grid.beat(position))
    }

    /// Output frames in one beat at tempo 1, for beat-synced effects. The callback runs the effects of a deck without a
    /// grid on the master clock's beats instead.
    fn beat_frames(&self) -> f32 {
        (self.rate * 60.0 / self.bpm) as f32
    }
}

/// The meters as of the last `meter` event, which controls read.
#[derive(Default)]
struct Levels {
    deck: [f32; DECKS],
    stem: [[f32; 4]; DECKS],
    row: [f32; ROWS],
    master: f32,
    cue: f32,
}

/// A command the callback acknowledges: who sent it, and the deck or pad its error names.
struct Pending {
    seq: u64,
    client: Client,
    deck: Option<Deck>,
    pad: Option<(Row, Column)>,
}

type Setting = (Kind, usize, usize, usize);

/// A second output stream for the headphone mix.
struct Aux {
    stream: Box<dyn Stream>,
    route: ActiveRoute,
}

pub struct Engine {
    cache: PathBuf,
    backend: Box<dyn OutputBackend>,
    stream: Option<Box<dyn Stream>>,
    info: StreamInfo,
    request: StreamRequest,
    master_device: Option<String>,
    /// Devices that went away, watched for their return.
    lost: mixing::Lost,
    rate: u32,
    mixer: Arc<Mutex<Mixer>>,
    /// The effect unit each slot of each rack (the decks, then the master bus) holds and the stems it processes, to
    /// make them again at a new sample rate and to know what `deck.fx.release` may release.
    units: [[Option<(FxUnitId, u8)>; FX_SLOTS]; RACKS],
    queue: Producer<Msg>,
    applied: Consumer<Applied>,
    garbage: Consumer<Garbage>,
    telemetry: Arc<Telemetry>,
    slots: [Slot; DECKS],
    tokens: HashMap<u64, Pending>,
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
    reports: Consumer<Report>,
    clock: clock::ClockSide,
    pads: pads::PadSide,
    /// The clock time of the command being accepted, which the callback waits for instead of a frame.
    clock_key: Option<Key>,
    /// A deferred command being released after its clock time has passed: its ack says `late`.
    late_release: bool,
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

/// A trim in dB as a linear gain.
fn db_gain(db: f64) -> f32 {
    10f64.powf(db / 20.0) as f32
}

fn peak(bits: [f32; 2]) -> Peak {
    [non_negative(bits[0] as f64), non_negative(bits[1] as f64)]
}

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn render_with(mixer: Arc<Mutex<Mixer>>) -> Render {
    // The control side holds the lock only while no stream runs, so the callback never waits for it.
    Box::new(move |out| match mixer.try_lock() {
        Ok(mut mixer) => mixer.render(out),
        Err(_) => out.fill(0.0),
    })
}

/// Builds a stream's render function. At the engine's rate it always does; at another rate only when the engine may
/// adopt the device's rate (nothing is loaded), and otherwise the stream answers `format_unsupported`.
fn factory(mixer: Arc<Mutex<Mixer>>, rate: u32, adopt: bool) -> RenderFactory {
    Box::new(move |granted, pace| {
        if granted != rate && !adopt {
            return Err(BackendError::new(ErrorCode::FormatUnsupported, format!("the engine runs at {rate} Hz and the device gave {granted} Hz")));
        }
        locked(&mixer).set_rate(granted, pace);
        Ok(render_with(mixer))
    })
}

/// The null backend's request: 256-frame blocks at `rate`.
fn null_request(request: &StreamRequest, rate: u32) -> StreamRequest {
    StreamRequest { sample_rate: rate, buffer_frames: crate::backend::NULL_FRAMES, ..request.clone() }
}

impl Engine {
    /// Opens the default device of `backend` and adopts its rate. When no device opens, the engine runs on the null
    /// backend at the requested rate (`output.state` mode `none`) until `output.configure` attaches one. An offline
    /// backend makes an offline engine, which renders when asked to.
    pub fn open(config: EngineConfig, backend: impl OutputBackend + 'static) -> Result<Self, BackendError> {
        Self::open_shared(config, Box::new(backend), Arc::new(Mutex::new(Registry::new())))
    }

    fn open_shared(config: EngineConfig, backend: Box<dyn OutputBackend>, registry: Arc<Mutex<Registry>>) -> Result<Self, BackendError> {
        let (queue, queue_out) = RingBuffer::new(QUEUE_SLOTS);
        let (applied_in, applied) = RingBuffer::new(4096);
        let (garbage_in, garbage) = RingBuffer::new(1024);
        let (reports_in, reports) = RingBuffer::new(4096);
        let telemetry = Arc::new(Telemetry::default());
        let wanted = config.request.sample_rate;
        let rings = Rings { queue: queue_out, applied: applied_in, garbage: garbage_in, reports: reports_in };
        let mixer = Arc::new(Mutex::new(Mixer::new(wanted, false, rings, telemetry.clone())));
        let stream = match backend.open(&config.request, None, factory(mixer.clone(), wanted, true)) {
            Ok(stream) => stream,
            Err(_) => Null.open(&null_request(&config.request, wanted), None, factory(mixer.clone(), wanted, true))?,
        };
        let info = stream.info().clone();
        let rate = info.sample_rate;
        let (loaded_tx, loaded_rx) = channel();
        let (withdrawn_tx, withdrawn_rx) = channel();
        let mut engine = Self {
            cache: config.cache,
            backend,
            stream: Some(stream),
            rate: info.sample_rate,
            info,
            request: config.request,
            master_device: None,
            lost: mixing::Lost::default(),
            mixer,
            units: Default::default(),
            queue,
            applied,
            garbage,
            telemetry,
            slots: std::array::from_fn(|_| Slot { rate: rate as f64, ..Slot::new(0) }),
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
            reports,
            clock: clock::ClockSide::default(),
            pads: pads::PadSide::default(),
            clock_key: None,
            late_release: false,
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
        !self.info.realtime
    }

    /// Whether the engine runs on the null backend, with no device.
    fn on_null(&self) -> bool {
        self.info.realtime && self.info.mode == OutputMode::None
    }

    fn hello(&mut self) {
        let features = Some(FEATURES.to_vec());
        let side = GridSide::try_from(8).expect("the pad grid is eight by eight");
        let grid = serves(Feature::PadGrid).then_some(GridSize { rows: side, columns: side });
        self.emit(EventBody::Hello { engine_version: text(ENGINE_VERSION), protocol: PROTOCOL, sample_rate: self.rate, features, decks: Some(DeckCount::try_from(4).expect("a 1.2 engine has four decks")), grid });
    }

    /// Adds an effect unit that slots can load with `deck.fx.unit` and `fx.master.unit` and that `fx.catalog` lists, or
    /// replaces the one with its id. The factory gets the output sample rate.
    pub fn register_effect(&self, info: FxUnitInfo, factory: impl Fn(u32) -> Box<dyn crate::fx::Effect> + Send + Sync + 'static) {
        locked(&self.registry).register(info, factory);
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

    /// Renders frames of interleaved stereo; only an offline engine can. As they are live, the decks that follow the
    /// clock are kept on it and commands waiting for a clock time are handed to their decks as the render reaches them.
    pub fn render(&mut self, frames: usize) -> Option<Vec<f32>> {
        let mut out = Vec::with_capacity(frames * 2);
        let mut left = frames;
        while left > 0 {
            let count = left.min(4 * BLOCK);
            out.extend(self.stream.as_mut()?.pull(count)?);
            left -= count;
            self.follow_clock();
            self.release_deferred();
        }
        Some(out)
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
        self.settle_ends();
        if command.at.is_some() && !takes_at(&command.body) {
            return self.refuse(command, "`at` on this command");
        }
        if let (Some(At::Clock(_)), Some(deck)) = (command.at, clock::deck_timeline(&command.body)) {
            return self.defer(command, deck);
        }
        self.clock_key = None;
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
                self.hello();
                self.ack(command);
            }
            CommandBody::CapabilitiesQuery => {
                let host = self.backend.host();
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
            CommandBody::DeckLoad { deck, stems, mix, beat_grid, start, prepare, gain_db, cue_point, hot_cues, saved_loops, edit, .. } => {
                let source = match (stems, mix) {
                    (Some(stems), _) => Source::Stems(stems.clone()),
                    (None, Some(mix)) => Source::Mix(mix.clone()),
                    (None, None) => return self.fail(command, ErrorCode::InvalidValue, "deck.load takes `stems` or `mix`".into()),
                };
                let spec = deck::LoadSpec {
                    index: deck.get() as usize - 1,
                    source,
                    grid: beat_grid.clone(),
                    start: *start,
                    prepare: prepare.unwrap_or(false),
                    gain_db: gain_db.map_or(0.0, TrimDb::get),
                    cue_point: *cue_point,
                    hot_cues: hot_cues.clone().unwrap_or_default(),
                    saved_loops: saved_loops.clone().unwrap_or_default(),
                    edit: edit.clone(),
                };
                self.load(command, spec)
            }
            CommandBody::DeckEject { deck } => self.eject(command, *deck),
            CommandBody::DeckPlay { deck } => self.play(command, *deck, at),
            CommandBody::DeckPause { deck } => self.pause(command, *deck, at),
            CommandBody::DeckCue { deck, action } => self.cue_key(command, *deck, *action),
            CommandBody::DeckCueSet { deck, position } => self.cue_set(command, *deck, *position),
            CommandBody::DeckSeek { deck, to, relative, quantize, timeline } => self.seek(command, *deck, *to, relative.unwrap_or(false), *quantize, timeline.unwrap_or(false)),
            CommandBody::DeckJog { deck, delta, mode } => self.jog(command, *deck, *delta, *mode),
            CommandBody::DeckTempo { deck, ratio, bpm, ramp } => self.tempo(command, *deck, ratio.map(TempoRatio::get), bpm.map(Bpm::get), *ramp, at),
            CommandBody::DeckKeylock { deck, on } => self.deck_event_command(command, *deck, at, DeckEvent::Keylock(*on), |slot| slot.keylock = *on),
            CommandBody::DeckPitch { deck, semitones } => self.deck_event_command(command, *deck, at, DeckEvent::Pitch(semitones.get()), |slot| slot.pitch = semitones.get()),
            CommandBody::DeckSync { deck, mode, to: Some(SyncTarget::Master(_)) } => self.sync_master(command, *deck, *mode),
            CommandBody::DeckSync { deck, mode, to } => self.sync(command, *deck, *mode, *to),
            CommandBody::DeckBeatgridShift { deck, ms } => self.beatgrid_shift(command, *deck, ms.get()),
            CommandBody::DeckBeatgridSetBpm { deck, bpm } => self.beatgrid_set_bpm(command, *deck, bpm.get()),
            CommandBody::DeckBeatgridSetDownbeat { deck, position } => self.beatgrid_set_downbeat(command, *deck, *position),
            CommandBody::DeckBeatgridTap { deck } => self.beatgrid_tap(command, *deck),
            CommandBody::DeckBeatgridScale { deck, factor } => self.beatgrid_scale(command, *deck, factor.get()),
            CommandBody::DeckBeatgridReset { deck } => self.beatgrid_reset(command, *deck),
            CommandBody::DeckLoopSet { deck, beats, start, enable } => self.loop_set(command, *deck, at, beats.get(), *start, enable.unwrap_or(true)),
            CommandBody::DeckLoopActive { deck, on } => self.loop_command(command, *deck, at, DeckEvent::LoopActive(*on)),
            CommandBody::DeckLoopResize { deck, factor } => self.loop_command(command, *deck, at, DeckEvent::LoopResize(factor.get())),
            CommandBody::DeckLoopMove { deck, beats } => self.loop_command(command, *deck, at, DeckEvent::LoopMove(beats.get())),
            CommandBody::DeckLoopRoll { deck, beats, on } => self.loop_command(command, *deck, at, DeckEvent::LoopRoll { beats: beats.get(), on: *on }),
            CommandBody::DeckLoopClear { deck } => self.loop_command(command, *deck, at, DeckEvent::LoopClear),
            CommandBody::DeckLoopSavedSet { deck, index, saved } => self.saved_loop_set(command, *deck, index.get() as usize - 1, *saved),
            CommandBody::DeckLoopRecall { deck, index } => self.saved_loop_recall(command, *deck, index.get() as usize - 1),
            CommandBody::DeckHotcueSet { deck, index, position } => self.hotcue_set(command, *deck, index.get() as usize - 1, *position),
            CommandBody::DeckHotcueTrigger { deck, index, action } => self.hotcue_trigger(command, *deck, index.get() as usize - 1, *action),
            CommandBody::DeckHotcueClear { deck, index } => self.hotcue_clear(command, *deck, index.get() as usize - 1),
            CommandBody::DeckQuantize { deck, on } => self.quantize(command, *deck, *on),
            CommandBody::DeckEditSet { deck, regions } => self.edit_set(command, *deck, regions.as_deref()),
            CommandBody::DeckSlip { deck, on } => self.slip(command, *deck, at, *on),
            CommandBody::DeckReverse { deck, on } => self.reverse(command, *deck, at, *on, false),
            CommandBody::DeckCensor { deck, on } => self.reverse(command, *deck, at, *on, true),
            CommandBody::DeckTrim { deck, gain_db } => self.send(command, None, at, Op::Trim { deck: deck.get() as usize - 1, gain: db_gain(gain_db.get()) }),
            CommandBody::DeckStemGain { deck, .. } | CommandBody::DeckStemKill { deck, .. } | CommandBody::DeckStemSolo { deck, .. } if self.slots[deck.get() as usize - 1].mix_only => {
                self.error(Some(command.seq), Some(command.client), ErrorCode::StemsNotReady, "the deck plays the unsplit mix, which has no stems", Some(*deck))
            }
            CommandBody::DeckStemGain { deck, stem, gain } => self.send(command, None, at, Op::StemGain { deck: deck.get() as usize - 1, stem: stem.index(), gain: gain.get() as f32 }),
            CommandBody::DeckStemKill { deck, stem, on } => self.send(command, None, at, Op::StemKill { deck: deck.get() as usize - 1, stem: stem.index(), on: *on }),
            CommandBody::DeckStemSolo { deck, stem, on } => self.send(command, None, at, Op::StemSolo { deck: deck.get() as usize - 1, stem: stem.index(), on: *on }),
            CommandBody::DeckFxUnit { deck, slot, unit, stems } => self.fx_unit(command, Rack::Deck(deck.get() as usize - 1), slot.get() as usize - 1, unit.as_ref(), stems.as_deref(), at),
            CommandBody::DeckFxOn { deck, slot, on } => self.send(command, None, at, Op::FxOn { rack: Rack::Deck(deck.get() as usize - 1), slot: slot.get() as usize - 1, on: *on }),
            CommandBody::DeckFxMix { deck, slot, mix } => self.send(command, None, at, Op::FxMix { rack: Rack::Deck(deck.get() as usize - 1), slot: slot.get() as usize - 1, mix: mix.get() as f32 }),
            CommandBody::DeckFxParam { deck, slot, param, value } => self.send(command, None, at, Op::FxParam { rack: Rack::Deck(deck.get() as usize - 1), slot: slot.get() as usize - 1, param: param.get() as usize - 1, value: value.get() as f32 }),
            CommandBody::DeckFxRelease { deck, slot } => self.fx_release(command, *deck, slot.get() as usize - 1, at),
            CommandBody::FxCatalogQuery => {
                let units = locked(&self.registry).catalog();
                self.emit(EventBody::FxCatalog { units });
                self.ack(command);
            }
            CommandBody::FxMasterUnit { slot, unit } => self.fx_unit(command, Rack::Master, slot.get() as usize - 1, unit.as_ref(), None, at),
            CommandBody::FxMasterOn { slot, on } => self.send(command, None, at, Op::FxOn { rack: Rack::Master, slot: slot.get() as usize - 1, on: *on }),
            CommandBody::FxMasterMix { slot, mix } => self.send(command, None, at, Op::FxMix { rack: Rack::Master, slot: slot.get() as usize - 1, mix: mix.get() as f32 }),
            CommandBody::FxMasterParam { slot, param, value } => self.send(command, None, at, Op::FxParam { rack: Rack::Master, slot: slot.get() as usize - 1, param: param.get() as usize - 1, value: value.get() as f32 }),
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
            CommandBody::ClockSetTempo { bpm, beats_per_bar, ramp } => self.clock_set_tempo(command, bpm.map(Bpm::get), beats_per_bar.map(BeatsPerBar::get), *ramp, at),
            CommandBody::ClockTap => self.clock_tap(command),
            CommandBody::ClockNudge { beats } => self.clock_nudge(command, beats.get()),
            CommandBody::ClockSourceSet { source, deck } => self.clock_source(command, *source, *deck),
            CommandBody::ClipLoad { row, column, clip, mode, follow_tempo } => self.clip_load(command, *row, *column, clip, *mode, *follow_tempo),
            CommandBody::ClipUnload { row, column } => self.clip_unload(command, *row, *column),
            CommandBody::ClipLaunch { row, column, quantize, action } => self.clip_launch(command, *row, *column, *quantize, *action, at),
            CommandBody::ClipStop { row, quantize, .. } => self.clip_stop(command, *row, *quantize, at),
            CommandBody::ColumnLaunch { column, quantize } => self.column_launch(command, *column, *quantize, at),
            CommandBody::GridQuantize { value } => self.grid_quantize(command, *value),
            CommandBody::RowGain { row, gain } => self.send(command, None, at, Op::RowGain { row: row.get() as usize - 1, gain: gain.get() as f32 }),
            CommandBody::RowMute { row, on } => self.send(command, None, at, Op::RowMute { row: row.get() as usize - 1, on: *on }),
            CommandBody::RowFilter { row, value } => self.send(command, None, at, Op::RowFilter { row: row.get() as usize - 1, value: value.get() as f32 }),
            CommandBody::RowCue { row, on } => self.send(command, None, at, Op::RowCue { row: row.get() as usize - 1, on: *on }),
            CommandBody::ClipCapture { deck, stems, bars, row, column, path, mode, launch } => {
                self.clip_capture(command, pads::Capture { deck: *deck, stems: stems.clone(), bars: *bars, row: *row, column: *column, path: path.clone(), mode: *mode, launch: *launch })
            }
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
        self.watch_devices();
        self.settle_ends();
        self.forget_scheduled();
        self.pad_events();
        self.follow_clock();
        self.release_deferred();
        let now = Instant::now();
        self.clock_events(now);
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
        let late = self.late_release.then_some(true);
        self.emit(EventBody::Ack { seq: command.seq, client: command.client, applied_frame, late });
    }

    fn error(&mut self, seq: Option<u64>, client: Option<Client>, code: ErrorCode, message: &str, deck: Option<Deck>) {
        self.errors += 1;
        self.emit(EventBody::Error { seq, client, code, message: text(message), deck, export_id: None, row: None, column: None });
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
        self.queue.push(Msg { token: NO_ACK, at: at.map(Key::Frame), op }).is_ok()
    }

    /// Queues an op for the callback; the `ack` follows when the callback has applied it.
    fn send(&mut self, command: &Command, deck: Option<Deck>, at: Option<u64>, op: Op) {
        self.send_with(command, Pending { seq: command.seq, client: command.client, deck, pad: None }, at, op);
    }

    /// `send` for a pad command, whose errors name the pad.
    fn send_pad(&mut self, command: &Command, pad: (Row, Column), at: Option<u64>, op: Op) {
        self.send_with(command, Pending { seq: command.seq, client: command.client, deck: None, pad: Some(pad) }, at, op);
    }

    /// An op waits for the command's clock time if it has one, else for its frame.
    fn send_with(&mut self, command: &Command, pending: Pending, at: Option<u64>, op: Op) {
        let token = match self.scheduling.as_mut() {
            Some(scheduling) => {
                scheduling.mixer = true;
                scheduling.token
            }
            None => self.take_token(),
        };
        self.tokens.insert(token, pending);
        let at = self.clock_key.or(at.map(Key::Frame));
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
        let Some(Pending { seq, client, deck, pad }) = self.tokens.remove(&applied.token) else { return };
        if applied.outcome != Outcome::Cancelled {
            self.settle_transport(applied.token, applied.frame);
            self.scheduled.remove(&applied.token);
        }
        match applied.outcome {
            Outcome::PadEmpty => {
                let (row, column) = pad.map_or((0, 0), |(row, column)| (row.get() as usize - 1, column.get() as usize - 1));
                self.pad_error(Some(seq), Some(client), ErrorCode::PadEmpty, "the pad holds no clip", row, column);
            }
            Outcome::Applied | Outcome::Late => self.events.push(Event { frame: applied.frame, body: EventBody::Ack { seq, client, applied_frame: applied.frame, late: (applied.outcome == Outcome::Late).then_some(true) } }),
            Outcome::SchedulerFull => self.error(Some(seq), Some(client), ErrorCode::SchedulerFull, "256 commands are already waiting", deck),
            Outcome::DeckNotReady => self.error(Some(seq), Some(client), ErrorCode::DeckNotReady, "the deck was not ready when the command fired", deck),
            Outcome::Cancelled => self.withdrawn(applied.token, true),
        }
    }

    fn eject(&mut self, command: &Command, deck: Deck) {
        let index = deck.get() as usize - 1;
        let (generation, epoch, now) = (self.slots[index].generation + 1, self.slots[index].epoch + 1, self.frame());
        let old = &self.slots[index];
        // Quantize and slip are the deck's settings, not the track's.
        let (quantize, slip, rate) = (old.quantize, old.slip, old.rate);
        self.slots[index] = Slot { generation, epoch, quantize, slip, rate, ..Slot::new(now) };
        for slot in &mut self.slots {
            if slot.sync_to == Some(index) {
                slot.sync = SyncMode::Off;
                slot.sync_to = None;
            }
        }
        self.send(command, Some(deck), None, Op::Eject { deck: index });
    }

    fn deck_events(&mut self, now: Instant) {
        let (mut peaks, mut any) = ([None; DECKS], self.pads.any_loaded());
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
            let rows = (0..ROWS)
                .map(|row| {
                    let pair = [Telemetry::take_peak(&t.row_peak[row][0]), Telemetry::take_peak(&t.row_peak[row][1])];
                    self.levels.row[row] = pair[0].max(pair[1]);
                    RowMeter { row: Row::try_from(row as u8 + 1).expect("eight rows"), peak: peak(pair) }
                })
                .collect();
            self.emit(EventBody::Meter { master: peak(master), cue: peak(cue), decks: peaks.into_iter().flatten().collect(), rows: Some(rows) });
        }
    }

    fn deck_state(&self, index: usize, playing: bool) -> EventBody {
        let slot = &self.slots[index];
        let position = slot.position();
        let per_bar = slot.beats_per_bar as f64;
        let ratio = slot.ratio().clamp(0.5, 2.0);
        let beat = slot.grid.as_ref().map(|grid| grid.beat(position));
        let since_downbeat = beat.map(|beat| beat - slot.downbeat);
        let looping = slot.worker.as_ref().and_then(|w| w.shared.looping()).filter(|_| slot.grid.is_some()).map(|(start, end, active)| LoopState { active, start_beat: non_negative(slot.beat(start)), end_beat: non_negative(slot.beat(end)) });
        let trim = match self.settings.get(&(Kind::Trim, index, 0, 0)) {
            Some(ControlValue::Number(db)) => *db,
            _ => 0.0,
        };
        let shadow_beat = slot.shadow().and_then(|shadow| slot.grid.as_ref().map(|grid| non_negative(grid.beat(timeline::source(slot.edit.as_deref(), shadow).0))));
        let edit = slot.edit.as_ref().zip(slot.grid.as_ref()).map(|(edit, grid)| {
            let line = slot.line();
            let region = edit.region_at(line);
            EditState { region: region as u64, timeline_beat: non_negative(timeline::timeline_beat(Some(edit), grid, timeline::source(Some(edit), line).0, region)), timeline_beats: Positive::try_from(edit.beats() as u64).expect("an edit list has whole bars") }
        });
        EventBody::DeckState {
            deck: deck_of(index),
            epoch: slot.epoch,
            loaded: slot.worker.is_some(),
            playing,
            position_frame: position as u64,
            beat: beat.map(non_negative),
            bar: since_downbeat.map(|since| (since / per_bar).floor().max(0.0) as u64),
            step: since_downbeat.map(|since| Step::try_from((since.rem_euclid(per_bar) * 4.0) as u8).unwrap_or(Step::try_from(0).expect("zero is a step"))),
            bpm: slot.grid.as_ref().map(|_| Bpm::try_from((slot.bpm * ratio).clamp(20.0, 400.0)).expect("a clamped tempo is in range")),
            tempo_ratio: TempoRatio::try_from(ratio).expect("the ratio was clamped"),
            pitch_semitones: Semitones::try_from(slot.pitch).expect("pitch was validated"),
            keylock: slot.keylock,
            sync: slot.sync,
            sync_locked: self.sync_locked(index),
            looping,
            master: Some(self.snapshot().master == Some(index)),
            quantize: Some(slot.quantize),
            reverse: Some(slot.reverse),
            trim_db: Some(TrimDb::try_from(trim).expect("trim was validated")),
            slip: Some(SlipState { on: slot.slip, shadow_beat }),
            edit: Some(edit),
        }
    }

    fn output_events(&mut self, now: Instant) {
        let stats = self.stats();
        if stats.xruns() != self.last_xruns {
            self.last_xruns = stats.xruns();
            self.emit(EventBody::Xrun { count: stats.xruns(), late_count: stats.late, starved_count: stats.starved, worst_wake_ms: non_negative(stats.worst_wake_ms) });
        }
        if self.offline() {
            return;
        }
        if self.last_output.is_none_or(|last| now - last >= OUTPUT_STATE_EVERY) {
            self.last_output = Some(now);
            let info = self.info.clone();
            let device = info.host.is_some();
            let master = device.then(|| ActiveRoute { device_id: text(&info.device_id), name: text(&info.name), channel_pair: ChannelPair::try_from(0).expect("zero is a channel pair") });
            let lead = (!self.lead_ms.is_empty()).then(|| {
                let mut sorted = self.lead_ms.clone();
                sorted.sort_by(f64::total_cmp);
                non_negative(sorted[((sorted.len() as f64 * 0.95).ceil() as usize).clamp(1, sorted.len()) - 1])
            });
            let cue = self.cue.as_ref().map(|aux| aux.route.clone()).filter(|_| device);
            self.emit(EventBody::OutputState {
                host: info.host,
                mode: info.mode,
                master,
                cue,
                sample_rate: info.sample_rate,
                requested_frames: info.requested_frames,
                granted_frames: info.granted_frames,
                reported_latency_ms: non_negative(info.reported_latency_ms),
                measured_round_trip_ms: None,
                render_ahead_frames: TARGET_AHEAD as u64,
                load_lead_ms: lead,
                fallback_from: info.fallback_from.filter(|_| device).map(|(mode, reason)| FallbackFrom { mode, reason: text(&reason) }),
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
            | CommandBody::DeckCueSet { .. }
            | CommandBody::DeckSeek { .. }
            | CommandBody::DeckSync { .. }
            | CommandBody::DeckHotcueSet { .. }
            | CommandBody::DeckHotcueTrigger { .. }
            | CommandBody::DeckHotcueClear { .. }
            | CommandBody::DeckJog { .. }
            | CommandBody::DeckBeatgridShift { .. }
            | CommandBody::DeckBeatgridSetBpm { .. }
            | CommandBody::DeckBeatgridSetDownbeat { .. }
            | CommandBody::DeckBeatgridTap { .. }
            | CommandBody::DeckBeatgridScale { .. }
            | CommandBody::DeckBeatgridReset { .. }
            | CommandBody::DeckQuantize { .. }
            | CommandBody::DeckEditSet { .. }
            | CommandBody::DeckLoopSavedSet { .. }
            | CommandBody::DeckLoopRecall { .. }
            | CommandBody::ClockSourceSet { .. }
            | CommandBody::ClockTap
            | CommandBody::ClockNudge { .. }
            | CommandBody::ClipLoad { .. }
            | CommandBody::ClipUnload { .. }
            | CommandBody::ClipCapture { .. }
            | CommandBody::GridQuantize { .. }
            | CommandBody::FxCatalogQuery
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

