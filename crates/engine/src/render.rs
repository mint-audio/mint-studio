//! Render-ahead: one worker per deck time-stretches the four stems into a ring, and the audio callback only reads it.
//!
//! The worker renders in blocks of 64 frames. Everything that changes what a deck plays (tempo, ramps, loops, jumps)
//! is an [`Event`] keyed by a block of the deck's own frame counter, so the audio does not depend on how far ahead the
//! worker happens to be. A deck frame is a frame the callback has consumed since the deck's last load or seek.
use crate::cache::Stems;
use crate::protocol::RampCurve;
use mint_studio_mix::stretch::Stretcher;
use mint_studio_mix::track::BeatMap;
use rtrb::{Consumer, Producer, RingBuffer};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering::Relaxed};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Frames in one rendered block, and the step of tempo ramps and of the event timeline.
pub const BLOCK: usize = 64;
/// The worker keeps this many frames ready ahead of the callback (docs/engine-protocol.md).
pub const TARGET_AHEAD: usize = 4096;
const RING_BLOCKS: usize = 128;
/// Four stems of left and right.
pub const FRAME_FLOATS: usize = 8;
/// Frames of the crossfade over a jump or a loop wrap.
const FADE: f64 = 32.0;
const NO_CUT: u16 = BLOCK as u16;

#[derive(Clone, Copy)]
pub struct Header {
    pub epoch: u64,
    /// Where in the source the block starts, in source frames.
    pub src_start: f64,
    /// How many source frames the block consumes.
    pub advance: f64,
    /// The frame at which the playhead jumps (a loop wrap), or `NO_CUT`, and where it lands.
    cut: u16,
    after: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Event {
    Tempo(f64),
    Ramp { to: f64, frames: u64, curve: RampCurve },
    Keylock(bool),
    Pitch(f64),
    LoopSet { beats: f64, start: Option<f64>, enable: bool },
    LoopActive(bool),
    LoopResize(f64),
    LoopMove(f64),
    LoopRoll { beats: f64, on: bool },
    LoopClear,
    Jump(f64),
}

/// What the control side, the worker and the callback tell each other without locks.
pub struct DeckShared {
    /// The tempo ratio of the block the callback is playing.
    ratio: AtomicU64,
    /// Frames ready for the callback, and the source position it is at; written by the callback.
    pub ahead: AtomicU64,
    position: AtomicU64,
    pub position_epoch: AtomicU64,
    loop_active: AtomicBool,
    loop_present: AtomicBool,
    loop_start: AtomicU64,
    loop_end: AtomicU64,
}

impl DeckShared {
    fn new() -> Self {
        Self {
            ratio: AtomicU64::new(1f64.to_bits()),
            ahead: AtomicU64::new(0),
            position: AtomicU64::new(0),
            position_epoch: AtomicU64::new(0),
            loop_active: AtomicBool::new(false),
            loop_present: AtomicBool::new(false),
            loop_start: AtomicU64::new(0),
            loop_end: AtomicU64::new(0),
        }
    }

    pub fn ratio(&self) -> f64 {
        f64::from_bits(self.ratio.load(Relaxed))
    }

    pub fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Relaxed))
    }

    /// The loop the worker holds, as source frames: `(start, end, active)`.
    pub fn looping(&self) -> Option<(f64, f64, bool)> {
        self.loop_present.load(Relaxed).then(|| (f64::from_bits(self.loop_start.load(Relaxed)), f64::from_bits(self.loop_end.load(Relaxed)), self.loop_active.load(Relaxed)))
    }

    fn publish(&self, position: f64, epoch: u64) {
        self.position.store(position.to_bits(), Relaxed);
        self.position_epoch.store(epoch, Relaxed);
    }
}

enum WorkerMsg {
    /// Renders from this source frame on, in this epoch; deck frame 0 is the first frame rendered.
    Seek { epoch: u64, frame: f64 },
    /// `token` names the command the event belongs to, for `Cancel`.
    At { block: u64, token: u64, event: Event },
    /// Drops the events of this command that have not been rendered yet.
    Cancel(u64),
    Stop,
}

/// The control side of a deck: the worker and its timeline.
pub struct DeckWorker {
    pub shared: Arc<DeckShared>,
    pub stems: Arc<Stems>,
    tx: Sender<WorkerMsg>,
    thread: Option<JoinHandle<()>>,
}

impl DeckWorker {
    pub fn seek(&self, epoch: u64, frame: f64) {
        // A worker that has stopped is being torn down, so there is nobody left to tell.
        self.tx.send(WorkerMsg::Seek { epoch, frame }).ok();
    }

    /// Applies `event` at the first block that starts at or after deck frame `deck_frame`.
    pub fn event(&self, deck_frame: u64, token: u64, event: Event) {
        self.tx.send(WorkerMsg::At { block: deck_frame.div_ceil(BLOCK as u64), token, event }).ok();
    }

    /// Withdraws the command's events that are not rendered yet; the worker names the token on `withdrawn` if any were.
    pub fn cancel(&self, token: u64) {
        self.tx.send(WorkerMsg::Cancel(token)).ok();
    }
}

impl Drop for DeckWorker {
    fn drop(&mut self) {
        self.tx.send(WorkerMsg::Stop).ok();
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

/// The callback side of a deck: the rendered blocks.
pub struct DeckRing {
    data: Consumer<f32>,
    headers: Consumer<Header>,
    block: Box<[f32]>,
    header: Header,
    used: usize,
    pub epoch: u64,
    pub shared: Arc<DeckShared>,
    pub frames: usize,
    /// An offline deck renders its blocks when they are asked for, which makes the audio exact.
    inline: Option<Arc<Mutex<Worker>>>,
}

impl DeckRing {
    pub fn is_inline(&self) -> bool {
        self.inline.is_some()
    }

    /// Drops what is rendered for older epochs.
    pub fn set_epoch(&mut self, epoch: u64) {
        self.epoch = epoch;
        self.used = BLOCK;
    }

    /// Makes the next frame of this epoch available, if the worker has rendered it.
    pub fn fill(&mut self) -> bool {
        if self.used < BLOCK {
            return true;
        }
        loop {
            while let Ok(&header) = self.headers.peek() {
                if header.epoch > self.epoch {
                    return false;
                }
                self.headers.pop().ok();
                if self.data.pop_entire_slice(&mut self.block).is_err() {
                    return false;
                }
                if header.epoch == self.epoch {
                    self.header = header;
                    self.used = 0;
                    return true;
                }
            }
            match &self.inline {
                Some(worker) => worker.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).pump(),
                None => return false,
            }
        }
    }

    /// The eight samples of the next frame; call `fill` first.
    pub fn frame(&self) -> &[f32] {
        &self.block[self.used * FRAME_FLOATS..(self.used + 1) * FRAME_FLOATS]
    }

    pub fn advance(&mut self) {
        self.used += 1;
    }

    /// The tempo ratio of the block being played.
    pub fn ratio(&self) -> f64 {
        self.header.advance / BLOCK as f64
    }

    /// The source frame the next frame comes from.
    pub fn position(&self) -> f64 {
        let ratio = self.ratio();
        if self.used >= self.header.cut as usize {
            self.header.after + (self.used - self.header.cut as usize) as f64 * ratio
        } else {
            self.header.src_start + self.used as f64 * ratio
        }
    }

    pub fn publish(&mut self) {
        let waiting = self.headers.slots() * BLOCK;
        let ahead = waiting + BLOCK.saturating_sub(self.used);
        self.shared.ahead.store(ahead as u64, Relaxed);
        if self.header.epoch == self.epoch {
            self.shared.ratio.store(self.ratio().to_bits(), Relaxed);
        }
        if self.used < BLOCK {
            self.shared.publish(self.position(), self.epoch);
        } else if let Ok(header) = self.headers.peek() {
            if header.epoch == self.epoch {
                self.shared.publish(header.src_start, self.epoch);
            }
        } else if self.header.epoch == self.epoch {
            // The next block is not rendered yet; the playhead is at the end of the one just played.
            let end = if self.header.cut == NO_CUT { self.header.src_start } else { self.header.after - self.header.cut as f64 * self.ratio() };
            self.shared.publish(end + BLOCK as f64 * self.ratio(), self.epoch);
        }
    }
}

pub fn spawn(stems: Arc<Stems>, grid: Arc<BeatMap>, out_rate: u32, epoch: u64, frame: f64, inline: bool, withdrawn: Sender<u64>) -> (DeckWorker, DeckRing) {
    let (data_in, data_out) = RingBuffer::new(RING_BLOCKS * BLOCK * FRAME_FLOATS);
    let (header_in, header_out) = RingBuffer::new(RING_BLOCKS);
    let (tx, rx) = channel();
    let shared = Arc::new(DeckShared::new());
    let worker = Worker::new(stems.clone(), grid, out_rate, Plumbing { shared: shared.clone(), data: data_in, headers: header_in, rx, withdrawn }, epoch, frame);
    let ring = DeckRing {
        data: data_out,
        headers: header_out,
        block: vec![0.0; BLOCK * FRAME_FLOATS].into(),
        header: Header { epoch, src_start: frame, advance: BLOCK as f64, cut: NO_CUT, after: 0.0 },
        used: BLOCK,
        epoch,
        shared: shared.clone(),
        frames: stems.frames,
        inline: None,
    };
    if inline {
        let worker = Arc::new(Mutex::new(worker));
        return (DeckWorker { shared, stems, tx, thread: None }, DeckRing { inline: Some(worker), ..ring });
    }
    let thread = std::thread::Builder::new()
        .name("deck-render".into())
        .spawn(move || {
            let mut worker = worker;
            loop {
                if !worker.drain() {
                    return;
                }
                if worker.wants_block() {
                    worker.render_block();
                } else if !worker.wait(Duration::from_millis(1)) {
                    return;
                }
            }
        })
        .expect("a deck worker thread starts");
    (DeckWorker { shared, stems, tx, thread: Some(thread) }, ring)
}

struct Ramp {
    from: f64,
    to: f64,
    frames: f64,
    curve: RampCurve,
    start_block: u64,
}

struct Loop {
    start: f64,
    end: f64,
    beats: f64,
    active: bool,
}

struct Scratch {
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
}

/// Four stretchers following one position.
struct Voice {
    rate: f64,
    stretchers: [Stretcher; 4],
    read: i64,
    lead: i64,
    factor: f64,
}

struct Plumbing {
    shared: Arc<DeckShared>,
    data: Producer<f32>,
    headers: Producer<Header>,
    rx: Receiver<WorkerMsg>,
    withdrawn: Sender<u64>,
}

pub struct Worker {
    stems: Arc<Stems>,
    grid: Arc<BeatMap>,
    out_rate: f64,
    shared: Arc<DeckShared>,
    data: Producer<f32>,
    headers: Producer<Header>,
    rx: Receiver<WorkerMsg>,
    withdrawn: Sender<u64>,
    epoch: u64,
    /// The next block's number on the deck's frame counter, and where it starts in the source.
    block: u64,
    position: f64,
    /// Events not applied yet: the block, the command's token and the event.
    timeline: Vec<(u64, u64, Event)>,
    ratio: f64,
    ramp: Option<Ramp>,
    keylock: bool,
    pitch: f64,
    looping: Option<Loop>,
    /// Where the playhead would be without the loop roll.
    shadow: Option<f64>,
    jump: Option<f64>,
    voice: Option<Voice>,
    /// A voice that is fading out, how far its fade starts from the next block's start, and where it is.
    old: Option<(Voice, f64, f64)>,
    scratch: Scratch,
    block_buf: Vec<f32>,
    old_buf: Vec<f32>,
}

impl Voice {
    fn new(stems: &Stems, rate: f64, position: f64, speed: f64, factor: f64, input: &mut [Vec<f32>; 2]) -> Self {
        let tonality = (8000.0 / rate) as f32;
        let mut stretchers = [(); 4].map(|_| Stretcher::new(rate as f32));
        for stretcher in &mut stretchers {
            stretcher.set_transpose(factor as f32, tonality);
        }
        let lead = stretchers[0].lead(speed as f32) as i64;
        let read = position.round() as i64;
        for (stem, stretcher) in stretchers.iter_mut().enumerate() {
            slice(&stems.pcm[stem], read, lead as usize, input);
            stretcher.start([&input[0], &input[1]]);
        }
        Self { rate, stretchers, read: read + lead, lead, factor }
    }

    /// Renders one block that starts at `position` and moves `advance` source frames.
    fn render(&mut self, stems: &Stems, position: f64, advance: f64, factor: f64, scratch: &mut Scratch, block: &mut [f32]) {
        if factor != self.factor {
            let tonality = (8000.0 / self.rate) as f32;
            for stretcher in &mut self.stretchers {
                stretcher.set_transpose(factor as f32, tonality);
            }
            self.factor = factor;
        }
        let Scratch { input, output } = scratch;
        let until = ((position + advance).round() as i64 + self.lead).max(self.read);
        let count = (until - self.read) as usize;
        for (stem, stretcher) in self.stretchers.iter_mut().enumerate() {
            slice(&stems.pcm[stem], self.read, count, input);
            let [left, right] = &mut *output;
            stretcher.run([&input[0], &input[1]], [left, right]);
            for i in 0..BLOCK {
                block[i * FRAME_FLOATS + stem * 2] = output[0][i];
                block[i * FRAME_FLOATS + stem * 2 + 1] = output[1][i];
            }
        }
        self.read = until;
    }
}

impl Worker {
    fn new(stems: Arc<Stems>, grid: Arc<BeatMap>, out_rate: u32, plumbing: Plumbing, epoch: u64, position: f64) -> Self {
        let Plumbing { shared, data, headers, rx, withdrawn } = plumbing;
        Self {
            stems,
            grid,
            out_rate: out_rate as f64,
            shared,
            data,
            headers,
            rx,
            withdrawn,
            epoch,
            block: 0,
            position,
            timeline: Vec::new(),
            ratio: 1.0,
            ramp: None,
            keylock: true,
            pitch: 0.0,
            looping: None,
            shadow: None,
            jump: None,
            voice: None,
            old: None,
            scratch: Scratch { input: Default::default(), output: [vec![0.0; BLOCK], vec![0.0; BLOCK]] },
            block_buf: vec![0.0; BLOCK * FRAME_FLOATS],
            old_buf: vec![0.0; BLOCK * FRAME_FLOATS],
        }
    }

    /// Handles what the control side has sent; false once the worker is told to stop.
    fn drain(&mut self) -> bool {
        loop {
            match self.rx.try_recv() {
                Ok(msg) => {
                    if !self.handle(msg) {
                        return false;
                    }
                }
                Err(TryRecvError::Empty) => return true,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
    }

    fn wait(&mut self, timeout: Duration) -> bool {
        match self.rx.recv_timeout(timeout) {
            Ok(msg) => self.handle(msg),
            Err(RecvTimeoutError::Timeout) => true,
            Err(RecvTimeoutError::Disconnected) => false,
        }
    }

    fn handle(&mut self, msg: WorkerMsg) -> bool {
        match msg {
            WorkerMsg::Seek { epoch, frame } => {
                self.epoch = epoch;
                self.position = frame;
                self.block = 0;
                self.timeline.clear();
                self.voice = None;
                self.old = None;
                self.jump = None;
                self.shadow = None;
                self.ramp = None;
                self.looping = None;
                self.publish_loop();
            }
            WorkerMsg::At { block, token, event } => {
                let at = self.timeline.partition_point(|(b, _, _)| *b <= block);
                self.timeline.insert(at, (block, token, event));
            }
            WorkerMsg::Cancel(token) => {
                let before = self.timeline.len();
                self.timeline.retain(|(_, of, _)| *of != token);
                if self.timeline.len() < before {
                    // Nobody listens once the engine is gone.
                    self.withdrawn.send(token).ok();
                }
            }
            WorkerMsg::Stop => return false,
        }
        true
    }

    /// Renders one block for the inline mode.
    fn pump(&mut self) {
        self.drain();
        self.render_block();
    }

    fn wants_block(&self) -> bool {
        (RING_BLOCKS - self.headers.slots()) * BLOCK < TARGET_AHEAD
    }

    fn publish_loop(&self) {
        let s = &self.shared;
        s.loop_present.store(self.looping.is_some(), Relaxed);
        if let Some(l) = &self.looping {
            s.loop_start.store(l.start.to_bits(), Relaxed);
            s.loop_end.store(l.end.to_bits(), Relaxed);
            s.loop_active.store(l.active, Relaxed);
        }
    }

    fn beats_to_end(&self, start: f64, beats: f64) -> f64 {
        self.grid.at(self.grid.beat(start) + beats)
    }

    fn apply_events(&mut self) {
        while self.timeline.first().is_some_and(|(block, _, _)| *block <= self.block) {
            let (_, _, event) = self.timeline.remove(0);
            match event {
                Event::Tempo(ratio) => {
                    self.ratio = ratio;
                    self.ramp = None;
                }
                Event::Ramp { to, frames, curve } => self.ramp = Some(Ramp { from: self.ratio, to, frames: frames as f64, curve, start_block: self.block }),
                Event::Keylock(on) => self.keylock = on,
                Event::Pitch(semitones) => self.pitch = semitones,
                Event::LoopSet { beats, start, enable } => {
                    let start = start.unwrap_or(self.position);
                    self.looping = Some(Loop { start, end: self.beats_to_end(start, beats), beats, active: enable });
                }
                Event::LoopActive(on) => {
                    if let Some(l) = &mut self.looping {
                        l.active = on;
                    }
                }
                Event::LoopResize(factor) => {
                    if let Some(l) = &self.looping {
                        let (start, beats) = (l.start, (l.beats * factor).clamp(0.0625, 64.0));
                        let end = self.beats_to_end(start, beats);
                        self.looping = self.looping.take().map(|l| Loop { end, beats, ..l });
                    }
                }
                Event::LoopMove(beats) => {
                    if let Some(l) = &self.looping {
                        let (start, end) = (self.beats_to_end(l.start, beats), self.beats_to_end(l.end, beats));
                        self.looping = self.looping.take().map(|l| Loop { start, end, ..l });
                    }
                }
                Event::LoopRoll { beats, on: true } => {
                    self.shadow = Some(self.position);
                    let start = self.position;
                    self.looping = Some(Loop { start, end: self.beats_to_end(start, beats), beats, active: true });
                }
                Event::LoopRoll { on: false, .. } => {
                    self.looping = None;
                    if let Some(shadow) = self.shadow.take() {
                        self.jump = Some(shadow);
                    }
                }
                Event::LoopClear => self.looping = None,
                Event::Jump(frame) => self.jump = Some(frame),
            }
            self.publish_loop();
        }
    }

    /// The ratio of the block about to render. A ramp moves in steps of one block, each at the ratio of its middle.
    fn step_ratio(&mut self) -> f64 {
        if let Some(ramp) = &self.ramp {
            let elapsed = (self.block - ramp.start_block) as f64 * BLOCK as f64;
            if elapsed >= ramp.frames {
                self.ratio = ramp.to;
                self.ramp = None;
            } else {
                let t = ((elapsed + BLOCK as f64 / 2.0) / ramp.frames).min(1.0);
                let shaped = match ramp.curve {
                    RampCurve::Linear => t,
                    RampCurve::Smooth => t * t * (3.0 - 2.0 * t),
                };
                self.ratio = ramp.from + (ramp.to - ramp.from) * shaped;
            }
        }
        self.ratio
    }

    fn render_block(&mut self) {
        self.apply_events();
        let speed = self.step_ratio();
        let advance = BLOCK as f64 * speed;
        let factor = (if self.keylock { 1.0 } else { speed }) * 2f64.powf(self.pitch / 12.0);
        // Where the playhead jumps within this block, and to which source frame.
        let mut landing = self.jump.take().map(|frame| (0usize, frame));
        if landing.is_none() {
            if let Some(l) = self.looping.as_ref().filter(|l| l.active && l.end > l.start) {
                let crossing = ((l.end - self.position) / speed).ceil().max(0.0);
                if crossing < BLOCK as f64 {
                    let k = crossing as usize;
                    let over = (self.position + k as f64 * speed - l.end).rem_euclid(l.end - l.start);
                    landing = Some((k, l.start + over));
                }
            }
        }
        let start_of_block = self.position;
        let (mut voice_position, mut header) = (start_of_block, Header { epoch: self.epoch, src_start: start_of_block, advance, cut: NO_CUT, after: 0.0 });
        if let Some((k, frame)) = landing {
            voice_position = frame - k as f64 * speed;
            let fresh = Voice::new(&self.stems, self.out_rate, voice_position, speed, factor, &mut self.scratch.input);
            if let Some(previous) = self.voice.replace(fresh) {
                self.old = Some((previous, k as f64, start_of_block));
            }
            if k == 0 {
                header.src_start = frame;
            } else {
                header.cut = k as u16;
                header.after = frame;
            }
        }
        let scratch_voice = self.voice.get_or_insert_with(|| Voice::new(&self.stems, self.out_rate, start_of_block, speed, factor, &mut self.scratch.input));
        scratch_voice.render(&self.stems, voice_position, advance, factor, &mut self.scratch, &mut self.block_buf);
        if let Some((old, fade_at, old_position)) = &mut self.old {
            old.render(&self.stems, *old_position, advance, factor, &mut self.scratch, &mut self.old_buf);
            for i in 0..BLOCK {
                let weight = (1.0 - (i as f64 - *fade_at) / FADE).clamp(0.0, 1.0) as f32;
                for j in 0..FRAME_FLOATS {
                    let at = i * FRAME_FLOATS + j;
                    self.block_buf[at] += (self.old_buf[at] - self.block_buf[at]) * weight;
                }
            }
            *fade_at -= BLOCK as f64;
            *old_position += advance;
            if *fade_at + FADE <= 0.0 {
                self.old = None;
            }
        }
        self.position = match landing {
            Some((k, frame)) => frame + (BLOCK - k) as f64 * speed,
            None => start_of_block + advance,
        };
        if let Some(shadow) = &mut self.shadow {
            *shadow += advance;
        }
        self.block += 1;
        // The rings have room because the worker only renders while fewer than `TARGET_AHEAD` frames wait.
        self.data.push_entire_slice(&self.block_buf).ok();
        self.headers.push(header).ok();
    }
}

/// Copies `count` frames of a stem from `start`, with silence outside the stem.
fn slice(pair: &[Vec<f32>; 2], start: i64, count: usize, into: &mut [Vec<f32>; 2]) {
    for (source, target) in pair.iter().zip(into.iter_mut()) {
        target.clear();
        target.extend((0..count as i64).map(|i| usize::try_from(start + i).ok().and_then(|at| source.get(at)).copied().unwrap_or(0.0)));
    }
}
