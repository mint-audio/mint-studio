//! Render-ahead: one worker per deck time-stretches the four stems into a ring, and the audio callback only reads it.
//!
//! The worker renders in blocks of 64 frames. Everything that changes what a deck plays (tempo, ramps, loops, jumps)
//! is an [`Event`] keyed by a block of the deck's own frame counter, so the audio does not depend on how far ahead the
//! worker happens to be. A deck frame is a frame the callback has consumed since the deck's last load or seek.
//!
//! The worker also keeps slip's shadow playhead: while slip is on and something holds the playhead (a loop, a roll, a
//! held hot cue, reverse or censor), the shadow runs on as if nothing had happened, and playback returns to it when the
//! last of them lets go.
//!
//! With an edit list the worker plays its timeline: the playhead is a source frame and the region it is in, and the end
//! of a region is a join handled like a loop wrap (a new voice at the next region's start, the old one faded out over
//! the same 32 frames). Jumps, the shadow and beat jumps are on the timeline; loops wrap in source time inside their
//! region. Without an edit list the timeline is the source (see `edit`).
use crate::cache::Stems;
use crate::edit::{self, EditList};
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
/// Frames of the crossfade over a jump, a loop wrap or a join of the edit list.
pub const JOIN_FADE: usize = 32;
const FADE: f64 = JOIN_FADE as f64;
const NO_CUT: u16 = BLOCK as u16;
/// A jog bend changes the speed by at most this fraction (docs/engine-protocol.md, Jog).
const MAX_BEND: f64 = 0.1;

#[derive(Clone, Copy)]
pub struct Header {
    pub epoch: u64,
    /// Where in the source the block starts, in source frames.
    pub src_start: f64,
    /// How many source frames the block moves; negative while playing backwards.
    pub advance: f64,
    /// The frame at which the playhead jumps (a loop wrap), or `NO_CUT`, and where it lands.
    cut: u16,
    after: f64,
    /// Where slip's shadow playhead is at the block's start, on the timeline; NaN while nothing holds the playhead.
    shadow: f64,
    /// Where the block starts on the timeline, where the cut lands on it, and the timeline's length.
    line: f64,
    line_after: f64,
    end: f64,
}

/// Where a hot cue press lands: a timeline frame, or (quantized) where timeline beat `to` is at the phase of timeline
/// beat `from`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Landing {
    Frame(f64),
    Beats { from: f64, to: f64 },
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
    /// A jump to a timeline frame.
    Jump(f64),
    /// A quantized seek: the playhead (and slip's shadow) move by `to - from` timeline beats, keeping the beat phase. A
    /// `relative` one moves on from where a jump already waiting in the same block lands, so that beat jumps pressed
    /// within one beat add up; an absolute one lands on `to` whatever waits.
    BeatJump { from: f64, to: f64, relative: bool },
    /// A hot cue press while playing; with `hold`, slip returns from it when it is released.
    HotCue { landing: Landing, hold: bool },
    HotRelease,
    Slip(bool),
    Reverse(bool),
    Censor(bool),
}

/// What the control side, the worker and the callback tell each other without locks.
pub struct DeckShared {
    /// Source frames per output frame of the block the callback is playing; negative while playing backwards.
    velocity: AtomicU64,
    /// Frames ready for the callback, and the source position it is at; written by the callback.
    pub ahead: AtomicU64,
    position: AtomicU64,
    /// The callback's position on the timeline (the source position without an edit list).
    line: AtomicU64,
    /// Slip's shadow at the callback's position, on the timeline; NaN when there is none.
    shadow: AtomicU64,
    pub position_epoch: AtomicU64,
    loop_active: AtomicBool,
    loop_present: AtomicBool,
    loop_start: AtomicU64,
    loop_end: AtomicU64,
}

impl DeckShared {
    fn new() -> Self {
        Self {
            velocity: AtomicU64::new(1f64.to_bits()),
            ahead: AtomicU64::new(0),
            position: AtomicU64::new(0),
            line: AtomicU64::new(0),
            shadow: AtomicU64::new(f64::NAN.to_bits()),
            position_epoch: AtomicU64::new(0),
            loop_active: AtomicBool::new(false),
            loop_present: AtomicBool::new(false),
            loop_start: AtomicU64::new(0),
            loop_end: AtomicU64::new(0),
        }
    }

    /// Source frames per output frame, negative while playing backwards.
    pub fn velocity(&self) -> f64 {
        f64::from_bits(self.velocity.load(Relaxed))
    }

    pub fn position(&self) -> f64 {
        f64::from_bits(self.position.load(Relaxed))
    }

    /// Where the callback is on the timeline.
    pub fn line(&self) -> f64 {
        f64::from_bits(self.line.load(Relaxed))
    }

    /// Where slip's shadow playhead is on the timeline, as the callback has published it.
    pub fn shadow(&self) -> Option<f64> {
        Some(f64::from_bits(self.shadow.load(Relaxed))).filter(|shadow| !shadow.is_nan())
    }

    /// The loop the worker holds, as source frames: `(start, end, active)`.
    pub fn looping(&self) -> Option<(f64, f64, bool)> {
        self.loop_present.load(Relaxed).then(|| (f64::from_bits(self.loop_start.load(Relaxed)), f64::from_bits(self.loop_end.load(Relaxed)), self.loop_active.load(Relaxed)))
    }

    fn publish(&self, position: f64, line: f64, shadow: f64, epoch: u64) {
        self.position.store(position.to_bits(), Relaxed);
        self.line.store(line.to_bits(), Relaxed);
        self.shadow.store(shadow.to_bits(), Relaxed);
        self.position_epoch.store(epoch, Relaxed);
    }
}

/// Moves a deck's playhead and starts a new epoch, from the frame the callback has reached.
#[derive(Clone, Copy, Debug)]
pub struct Reposition {
    pub epoch: u64,
    /// The timeline frame the new epoch starts at.
    pub frame: f64,
    /// `None` for a seek, which drops the pending events, the loop and the ramp. `Some(blocks)` keeps them: the
    /// callback had played that many blocks of the old numbering, which the pending events are moved back by.
    pub keep: Option<u64>,
    /// Slip's shadow at the callback's position, on the timeline, which the new epoch carries on from.
    pub shadow: Option<f64>,
    /// An event to apply on the first block of the new epoch.
    pub then: Option<Event>,
}

enum WorkerMsg {
    Reposition(Reposition),
    /// `token` names the command the event belongs to, for `Cancel`.
    At { block: u64, token: u64, event: Event },
    /// Drops the events of this command that have not been rendered yet.
    Cancel(u64),
    /// A jog bend: source frames to move the playhead by, spread over the following blocks.
    Bend(f64),
    /// A new beat grid (or none) and the edit list on it: loops, rolls, beat jumps and joins use them from the next block.
    Grid(Option<Arc<BeatMap>>, Option<Arc<EditList>>),
    /// A new edit list (or none), and the new epoch that starts with it.
    Edit(Option<Arc<EditList>>, Reposition),
    /// The track's stems in place of the mix it plays, from the next block on.
    Stems(Arc<Stems>),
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
    pub fn reposition(&self, reposition: Reposition) {
        // A worker that has stopped is being torn down, so there is nobody left to tell.
        self.tx.send(WorkerMsg::Reposition(reposition)).ok();
    }

    /// Applies `event` at the first block that starts at or after deck frame `deck_frame`.
    pub fn event(&self, deck_frame: u64, token: u64, event: Event) {
        self.tx.send(WorkerMsg::At { block: deck_frame.div_ceil(BLOCK as u64), token, event }).ok();
    }

    /// Withdraws the command's events that are not rendered yet; the worker names the token on `withdrawn` if any were.
    pub fn cancel(&self, token: u64) {
        self.tx.send(WorkerMsg::Cancel(token)).ok();
    }

    pub fn bend(&self, frames: f64) {
        self.tx.send(WorkerMsg::Bend(frames)).ok();
    }

    pub fn set_grid(&self, grid: Option<Arc<BeatMap>>, edit: Option<Arc<EditList>>) {
        self.tx.send(WorkerMsg::Grid(grid, edit)).ok();
    }

    /// Plays a new edit list (or the track) from a new epoch.
    pub fn set_edit(&self, edit: Option<Arc<EditList>>, reposition: Reposition) {
        self.tx.send(WorkerMsg::Edit(edit, reposition)).ok();
    }

    /// Plays `stems` in place of the material the deck has, from the next block it renders, without moving the playhead.
    pub fn attach(&mut self, stems: Arc<Stems>) {
        self.stems = stems.clone();
        self.tx.send(WorkerMsg::Stems(stems)).ok();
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

    /// The tempo ratio of the block being played, whatever the direction.
    pub fn ratio(&self) -> f64 {
        self.velocity().abs()
    }

    /// Source frames per output frame of the block being played; negative while playing backwards.
    pub fn velocity(&self) -> f64 {
        self.header.advance / BLOCK as f64
    }

    /// The source frame the next frame comes from.
    pub fn position(&self) -> f64 {
        let velocity = self.velocity();
        // At the end of a block without a cut, `used` equals `NO_CUT`, and the block's own start still counts.
        if self.header.cut != NO_CUT && self.used >= self.header.cut as usize {
            self.header.after + (self.used - self.header.cut as usize) as f64 * velocity
        } else {
            self.header.src_start + self.used as f64 * velocity
        }
    }

    /// Where the next frame is on the timeline.
    pub fn line(&self) -> f64 {
        let velocity = self.velocity();
        if self.header.cut != NO_CUT && self.used >= self.header.cut as usize {
            self.header.line_after + (self.used - self.header.cut as usize) as f64 * velocity
        } else {
            self.header.line + self.used as f64 * velocity
        }
    }

    /// The timeline's length: the deck stops when it reaches it, or the timeline's start while playing backwards.
    pub fn end(&self) -> f64 {
        self.header.end
    }

    /// Slip's shadow at the next frame; NaN when there is none.
    fn shadow(&self) -> f64 {
        self.header.shadow + self.used as f64 * self.ratio()
    }

    pub fn publish(&mut self) {
        let waiting = self.headers.slots() * BLOCK;
        let ahead = waiting + BLOCK.saturating_sub(self.used);
        self.shared.ahead.store(ahead as u64, Relaxed);
        if self.header.epoch == self.epoch {
            self.shared.velocity.store(self.velocity().to_bits(), Relaxed);
        }
        if self.used < BLOCK {
            self.shared.publish(self.position(), self.line(), self.shadow(), self.epoch);
        } else if let Ok(header) = self.headers.peek() {
            if header.epoch == self.epoch {
                self.shared.publish(header.src_start, header.line, header.shadow, self.epoch);
            }
        } else if self.header.epoch == self.epoch {
            // The next block is not rendered yet; the playhead is at the end of the one just played.
            let (velocity, cut) = (self.velocity(), self.header.cut as f64);
            let (end, line) = if self.header.cut == NO_CUT { (self.header.src_start, self.header.line) } else { (self.header.after - cut * velocity, self.header.line_after - cut * velocity) };
            let moved = BLOCK as f64 * velocity;
            self.shared.publish(end + moved, line + moved, self.header.shadow + BLOCK as f64 * self.ratio(), self.epoch);
        }
    }
}

/// Starts a deck at timeline frame `line` of `edit` (or of the track without one).
pub fn spawn(stems: Arc<Stems>, grid: Option<Arc<BeatMap>>, edit: Option<Arc<EditList>>, out_rate: u32, epoch: u64, line: f64, inline: bool, withdrawn: Sender<u64>) -> (DeckWorker, DeckRing) {
    let (data_in, data_out) = RingBuffer::new(RING_BLOCKS * BLOCK * FRAME_FLOATS);
    let (header_in, header_out) = RingBuffer::new(RING_BLOCKS);
    let (tx, rx) = channel();
    let shared = Arc::new(DeckShared::new());
    let (frame, _) = edit::source(edit.as_deref(), line);
    let end = edit.as_ref().map_or(stems.frames as f64, |edit| edit.frames());
    let worker = Worker::new(stems.clone(), grid, edit, out_rate, Plumbing { shared: shared.clone(), data: data_in, headers: header_in, rx, withdrawn }, epoch, line);
    let ring = DeckRing {
        data: data_out,
        headers: header_out,
        block: vec![0.0; BLOCK * FRAME_FLOATS].into(),
        header: Header { epoch, src_start: frame, advance: BLOCK as f64, cut: NO_CUT, after: 0.0, shadow: f64::NAN, line, line_after: 0.0, end },
        used: BLOCK,
        epoch,
        shared: shared.clone(),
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
    /// The block the ramp starts on; before the first block of the epoch after a reposition that kept it.
    start_block: i64,
}

#[derive(Clone, Copy)]
struct Loop {
    start: f64,
    end: f64,
    beats: f64,
    active: bool,
}

/// A loop roll, and the loop it took the place of.
struct Roll {
    before: Option<Loop>,
}

struct Scratch {
    input: [Vec<f32>; 2],
    output: [Vec<f32>; 2],
}

/// One stretcher per stem that has audio, following one position in one direction.
struct Voice {
    rate: f64,
    stretchers: [Option<Stretcher>; 4],
    /// The next source frame the stretchers read; it moves down while playing backwards.
    read: i64,
    lead: i64,
    factor: f64,
    backwards: bool,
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
    grid: Option<Arc<BeatMap>>,
    edit: Option<Arc<EditList>>,
    out_rate: f64,
    shared: Arc<DeckShared>,
    data: Producer<f32>,
    headers: Producer<Header>,
    rx: Receiver<WorkerMsg>,
    withdrawn: Sender<u64>,
    epoch: u64,
    /// The next block's number on the deck's frame counter, where it starts in the source and the edit list's region
    /// it is in (0 without one).
    block: u64,
    position: f64,
    region: usize,
    /// Events not applied yet: the block, the command's token and the event.
    timeline: Vec<(u64, u64, Event)>,
    ratio: f64,
    ramp: Option<Ramp>,
    keylock: bool,
    pitch: f64,
    looping: Option<Loop>,
    roll: Option<Roll>,
    slip: bool,
    reverse: bool,
    censor: bool,
    /// A hot cue is held while slip is on.
    hot_hold: bool,
    /// Where the playhead would be on the timeline had nothing held it.
    shadow: Option<f64>,
    /// Source frames a jog bend still has to move the playhead by.
    bend: f64,
    /// A timeline frame to jump to at the next block.
    jump: Option<f64>,
    voice: Option<Voice>,
    /// A voice that is fading out, how far its fade starts from the next block's start, where it is, and the material it
    /// reads (the deck's own, or the mix it played before its stems were attached).
    old: Option<(Voice, f64, f64, Arc<Stems>)>,
    scratch: Scratch,
    block_buf: Vec<f32>,
    old_buf: Vec<f32>,
}

impl Voice {
    fn new(stems: &Stems, rate: f64, position: f64, speed: f64, factor: f64, backwards: bool, input: &mut [Vec<f32>; 2]) -> Self {
        let tonality = (8000.0 / rate) as f32;
        let mut stretchers = std::array::from_fn(|stem| (!stems.pcm[stem][0].is_empty()).then(|| Stretcher::new(rate as f32)));
        let mut lead = 1;
        for stretcher in stretchers.iter_mut().flatten() {
            stretcher.set_transpose(factor as f32, tonality);
            lead = stretcher.lead(speed as f32) as i64;
        }
        let read = position.round() as i64;
        for (stem, stretcher) in stretchers.iter_mut().enumerate() {
            if let Some(stretcher) = stretcher {
                slice(&stems.pcm[stem], read, lead as usize, backwards, input);
                stretcher.start([&input[0], &input[1]]);
            }
        }
        Self { rate, stretchers, read: if backwards { read - lead } else { read + lead }, lead, factor, backwards }
    }

    /// Renders one block that starts at `position` and moves `distance` source frames in the voice's direction.
    fn render(&mut self, stems: &Stems, position: f64, distance: f64, factor: f64, scratch: &mut Scratch, block: &mut [f32]) {
        if factor != self.factor {
            let tonality = (8000.0 / self.rate) as f32;
            for stretcher in self.stretchers.iter_mut().flatten() {
                stretcher.set_transpose(factor as f32, tonality);
            }
            self.factor = factor;
        }
        let Scratch { input, output } = scratch;
        let (until, count) = if self.backwards {
            let until = ((position - distance).round() as i64 - self.lead).min(self.read);
            (until, (self.read - until) as usize)
        } else {
            let until = ((position + distance).round() as i64 + self.lead).max(self.read);
            (until, (until - self.read) as usize)
        };
        for (stem, stretcher) in self.stretchers.iter_mut().enumerate() {
            let Some(stretcher) = stretcher else { continue };
            slice(&stems.pcm[stem], self.read, count, self.backwards, input);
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
    fn new(stems: Arc<Stems>, grid: Option<Arc<BeatMap>>, edit: Option<Arc<EditList>>, out_rate: u32, plumbing: Plumbing, epoch: u64, line: f64) -> Self {
        let Plumbing { shared, data, headers, rx, withdrawn } = plumbing;
        let (position, region) = edit::source(edit.as_deref(), line);
        Self {
            stems,
            grid,
            edit,
            out_rate: out_rate as f64,
            shared,
            data,
            headers,
            rx,
            withdrawn,
            epoch,
            block: 0,
            position,
            region,
            timeline: Vec::new(),
            ratio: 1.0,
            ramp: None,
            keylock: true,
            pitch: 0.0,
            looping: None,
            roll: None,
            slip: false,
            reverse: false,
            censor: false,
            hot_hold: false,
            shadow: None,
            bend: 0.0,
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
            WorkerMsg::Reposition(to) => self.reposition(to),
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
            WorkerMsg::Bend(frames) => self.bend += frames,
            WorkerMsg::Grid(grid, edit) => {
                self.grid = grid;
                self.edit = edit;
                self.region = self.edit.as_ref().map_or(0, |edit| self.region.min(edit.len() - 1));
            }
            WorkerMsg::Edit(edit, to) => {
                self.edit = edit;
                self.reposition(to);
            }
            WorkerMsg::Stems(stems) => {
                // The next block starts a voice on the stems where the playhead is, crossfaded from the mix: the two are
                // the same sound, time-aligned, so nothing moves and nothing is heard but the switch of material.
                let material = std::mem::replace(&mut self.stems, stems);
                if let Some(previous) = self.voice.take() {
                    self.old = Some((previous, 0.0, self.position, material));
                }
            }
            WorkerMsg::Stop => return false,
        }
        true
    }

    fn reposition(&mut self, to: Reposition) {
        self.epoch = to.epoch;
        (self.position, self.region) = self.place(to.frame);
        self.voice = None;
        self.old = None;
        self.jump = None;
        self.bend = 0.0;
        match to.keep {
            Some(played) => {
                // The callback is `played` blocks into the old numbering, which is where the new epoch's block 0 is.
                for (block, _, _) in &mut self.timeline {
                    *block = block.saturating_sub(played);
                }
                if let Some(ramp) = &mut self.ramp {
                    ramp.start_block -= played as i64;
                }
                self.shadow = to.shadow.or(self.shadow.map(|_| to.frame));
            }
            None => {
                self.timeline.clear();
                self.ramp = None;
                self.looping = None;
                self.roll = None;
                self.hot_hold = false;
                self.shadow = to.shadow.filter(|_| self.holding() && self.slipping());
            }
        }
        self.block = 0;
        if let Some(event) = to.then {
            self.timeline.insert(0, (0, 0, event));
        }
        self.publish_loop();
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

    /// The source frame and region of a timeline frame.
    fn place(&self, line: f64) -> (f64, usize) {
        edit::source(self.edit.as_deref(), line)
    }

    /// Where source frame `frame` of `region` is on the timeline.
    fn line(&self, frame: f64, region: usize) -> f64 {
        edit::timeline(self.edit.as_deref(), frame, region)
    }

    /// The timeline beat of source frame `frame` of `region`.
    fn timeline_beat(&self, grid: &BeatMap, frame: f64, region: usize) -> f64 {
        edit::timeline_beat(self.edit.as_deref(), grid, frame, region)
    }

    /// The timeline frame of a timeline beat.
    fn at_beat(&self, grid: &BeatMap, beat: f64) -> f64 {
        edit::at_timeline_beat(self.edit.as_deref(), grid, beat)
    }

    /// The timeline's length: the edit list's, or the track's.
    fn end(&self) -> f64 {
        self.edit.as_ref().map_or(self.stems.frames as f64, |edit| edit.frames())
    }

    /// The frame `beats` beats after `start`; without a grid nothing moves.
    fn beats_to_end(&self, start: f64, beats: f64) -> f64 {
        self.grid.as_ref().map_or(start, |grid| grid.at(grid.beat(start) + beats))
    }

    /// Whether something holds the playhead away from where the track would be.
    fn holding(&self) -> bool {
        self.looping.is_some_and(|l| l.active) || self.reverse || self.censor || self.hot_hold
    }

    /// Whether slip is on, by `deck.slip` or forced by a roll or censor.
    fn slipping(&self) -> bool {
        self.slip || self.censor || self.roll.is_some()
    }

    /// Starts the shadow when a hold begins under slip, and returns to it when the last hold ends.
    fn settle_slip(&mut self) {
        match self.shadow {
            Some(shadow) if !self.holding() => {
                self.jump = Some(shadow);
                self.shadow = None;
            }
            Some(_) if !self.slipping() => self.shadow = None,
            None if self.holding() && self.slipping() => self.shadow = Some(self.line(self.position, self.region)),
            _ => {}
        }
    }

    fn apply_events(&mut self) {
        let mut any = false;
        while self.timeline.first().is_some_and(|(block, _, _)| *block <= self.block) {
            let (_, _, event) = self.timeline.remove(0);
            self.apply(event);
            any = true;
        }
        if any {
            self.settle_slip();
            self.publish_loop();
        }
    }

    fn apply(&mut self, event: Event) {
        match event {
            Event::Tempo(ratio) => {
                self.ratio = ratio;
                self.ramp = None;
            }
            Event::Ramp { to, frames, curve } => self.ramp = Some(Ramp { from: self.ratio, to, frames: frames as f64, curve, start_block: self.block as i64 }),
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
                if let Some(l) = self.looping {
                    let beats = (l.beats * factor).clamp(0.0625, 64.0);
                    self.looping = Some(Loop { end: self.beats_to_end(l.start, beats), beats, ..l });
                }
            }
            Event::LoopMove(beats) => {
                if let Some(l) = self.looping {
                    self.looping = Some(Loop { start: self.beats_to_end(l.start, beats), end: self.beats_to_end(l.end, beats), ..l });
                }
            }
            Event::LoopRoll { beats, on: true } => {
                let Some(grid) = self.grid.clone() else { return };
                // The roll starts on the last multiple of its size at or before where the track is, and never before beat 0.
                let anchor = grid.beat(self.shadow.map_or(self.position, |shadow| self.place(shadow).0));
                let first = ((anchor / beats).floor() * beats).max(0.0);
                if self.roll.is_none() {
                    self.roll = Some(Roll { before: self.looping.take() });
                }
                self.looping = Some(Loop { start: grid.at(first), end: grid.at(first + beats), beats, active: true });
            }
            Event::LoopRoll { on: false, .. } => {
                if let Some(roll) = self.roll.take() {
                    self.looping = roll.before.map(|l| Loop { active: false, ..l });
                }
            }
            Event::LoopClear => self.looping = None,
            Event::Jump(frame) => self.jump = Some(frame),
            Event::BeatJump { from, to, relative } => {
                let Some(grid) = self.grid.clone() else { return };
                let moved = to - from;
                let (frame, region) = self.jump.filter(|_| relative).map_or((self.position, self.region), |line| self.place(line));
                self.jump = Some(self.at_beat(&grid, to + self.timeline_beat(&grid, frame, region) - from));
                self.shadow = self.shadow.map(|shadow| {
                    let (frame, region) = self.place(shadow);
                    self.at_beat(&grid, self.timeline_beat(&grid, frame, region) + moved)
                });
            }
            Event::HotCue { landing, hold } => {
                if hold && self.slipping() && self.shadow.is_none() {
                    self.shadow = Some(self.line(self.position, self.region));
                }
                self.hot_hold |= hold;
                self.jump = match (landing, self.grid.clone()) {
                    (Landing::Frame(line), _) => Some(line),
                    (Landing::Beats { from, to }, Some(grid)) => Some(self.at_beat(&grid, to + self.timeline_beat(&grid, self.position, self.region) - from)),
                    (Landing::Beats { .. }, None) => None,
                };
            }
            Event::HotRelease => self.hot_hold = false,
            Event::Slip(on) => self.slip = on,
            Event::Reverse(on) => self.reverse = on,
            Event::Censor(on) => self.censor = on,
        }
    }

    /// The ratio of the block about to render. A ramp moves in steps of one block, each at the ratio of its middle.
    fn step_ratio(&mut self) -> f64 {
        if let Some(ramp) = &self.ramp {
            let elapsed = (self.block as i64 - ramp.start_block) as f64 * BLOCK as f64;
            if elapsed >= ramp.frames {
                self.ratio = ramp.to;
                self.ramp = None;
            } else {
                let t = ((elapsed + BLOCK as f64 / 2.0) / ramp.frames).clamp(0.0, 1.0);
                let shaped = match ramp.curve {
                    RampCurve::Linear => t,
                    RampCurve::Smooth => t * t * (3.0 - 2.0 * t),
                };
                self.ratio = ramp.from + (ramp.to - ramp.from) * shaped;
            }
        }
        self.ratio
    }

    /// Where an active loop wraps within the block, for a block moving `velocity` source frames per frame. With an edit
    /// list a loop wraps only while the playhead is in a region that holds it.
    fn wrap(&self, velocity: f64) -> Option<(usize, f64)> {
        let l = self.looping.as_ref().filter(|l| l.active && l.end > l.start && self.edit.as_ref().is_none_or(|edit| edit.holds(self.region, l.start, l.end)))?;
        let length = l.end - l.start;
        let speed = velocity.abs();
        if velocity >= 0.0 {
            let k = ((l.end - self.position) / speed).ceil().max(0.0);
            (k < BLOCK as f64).then(|| (k as usize, l.start + (self.position + k * velocity - l.end).rem_euclid(length)))
        } else {
            // Backwards, a loop wraps at its start, back to its end.
            let k = ((self.position - l.start) / speed).ceil().max(0.0);
            (k < BLOCK as f64).then(|| (k as usize, l.end - (l.start - (self.position + k * velocity)).rem_euclid(length)))
        }
    }

    /// Where the playhead leaves its region within the block for the next one (the previous one backwards): the frame,
    /// the source frame it lands on and that region. None without an edit list and at the timeline's ends.
    fn join(&self, velocity: f64) -> Option<(usize, f64, usize)> {
        let edit = self.edit.as_ref()?;
        let span = edit.span(self.region);
        let speed = velocity.abs();
        if velocity >= 0.0 {
            let next = Some(self.region + 1).filter(|next| *next < edit.len())?;
            let k = ((span.end - self.position) / speed).ceil().max(0.0);
            (k < BLOCK as f64).then(|| (k as usize, edit.span(next).start + (self.position + k * velocity - span.end), next))
        } else {
            let previous = self.region.checked_sub(1)?;
            let k = ((self.position - span.start) / speed).ceil().max(0.0);
            (k < BLOCK as f64).then(|| (k as usize, edit.span(previous).end - (span.start - (self.position + k * velocity)), previous))
        }
    }

    /// Past the end of an edit list's timeline (its start while playing backwards) the source goes on, but the deck's
    /// track does not: from the frame the block reaches it, the block fades out over the crossfade's 32 frames, as a join
    /// into silence. The callback pauses the deck there.
    fn fade_at_the_ends(&mut self, header: &Header, velocity: f64) {
        let (from, line) = if header.cut == NO_CUT { (0, header.line) } else { (header.cut as usize, header.line_after) };
        let left = if velocity >= 0.0 { header.end - line } else { line };
        // Before the block when the timeline ended in an earlier one, where the fade goes on or is over.
        let stop = from as f64 + (left / velocity.abs()).ceil();
        if stop >= BLOCK as f64 {
            return;
        }
        for i in stop.max(0.0) as usize..BLOCK {
            let weight = (1.0 - (i as f64 - stop) / FADE).max(0.0) as f32;
            for sample in &mut self.block_buf[i * FRAME_FLOATS..(i + 1) * FRAME_FLOATS] {
                *sample *= weight;
            }
        }
    }

    fn render_block(&mut self) {
        self.apply_events();
        let speed = self.step_ratio();
        let backwards = self.reverse || self.censor;
        let base = BLOCK as f64 * speed;
        let limit = base * MAX_BEND;
        let bend = self.bend.clamp(-limit, limit);
        self.bend -= bend;
        let advance = if backwards { bend - base } else { base + bend };
        let velocity = advance / BLOCK as f64;
        let factor = (if self.keylock { 1.0 } else { speed }) * 2f64.powf(self.pitch / 12.0);
        // Where the playhead jumps within this block, and to which source frame of which region: a jump, a loop wrap or
        // a join, at most one of them per block (a join the block holds after another cut comes in the next block).
        let jump = self.jump.take().map(|line| self.place(line));
        let mut landing = jump.map(|(frame, region)| (0usize, frame, region)).or_else(|| self.wrap(velocity).map(|(k, frame)| (k, frame, self.region))).or_else(|| self.join(velocity));
        if landing.is_none() && self.voice.as_ref().is_some_and(|voice| voice.backwards != backwards) {
            // A change of direction starts a new voice where the playhead is.
            landing = Some((0, self.position, self.region));
        }
        let start_of_block = self.position;
        let mut voice_position = start_of_block;
        let (line, end) = (self.line(start_of_block, self.region), self.end());
        let mut header = Header { epoch: self.epoch, src_start: start_of_block, advance, cut: NO_CUT, after: 0.0, shadow: self.shadow.unwrap_or(f64::NAN), line, line_after: 0.0, end };
        if let Some((k, frame, region)) = landing {
            voice_position = frame - k as f64 * velocity;
            let fresh = Voice::new(&self.stems, self.out_rate, voice_position, speed, factor, backwards, &mut self.scratch.input);
            if let Some(previous) = self.voice.replace(fresh) {
                self.old = Some((previous, k as f64, start_of_block, self.stems.clone()));
            }
            if k == 0 {
                header.src_start = frame;
                header.line = self.line(frame, region);
            } else {
                header.cut = k as u16;
                header.after = frame;
                header.line_after = self.line(frame, region);
            }
        }
        let distance = advance.abs();
        let voice = self.voice.get_or_insert_with(|| Voice::new(&self.stems, self.out_rate, start_of_block, speed, factor, backwards, &mut self.scratch.input));
        voice.render(&self.stems, voice_position, distance, factor, &mut self.scratch, &mut self.block_buf);
        if let Some((old, fade_at, old_position, material)) = &mut self.old {
            old.render(material, *old_position, distance, factor, &mut self.scratch, &mut self.old_buf);
            for i in 0..BLOCK {
                let weight = (1.0 - (i as f64 - *fade_at) / FADE).clamp(0.0, 1.0) as f32;
                for j in 0..FRAME_FLOATS {
                    let at = i * FRAME_FLOATS + j;
                    self.block_buf[at] += (self.old_buf[at] - self.block_buf[at]) * weight;
                }
            }
            *fade_at -= BLOCK as f64;
            *old_position += if old.backwards { -distance } else { distance };
            if *fade_at + FADE <= 0.0 {
                self.old = None;
            }
        }
        if self.edit.is_some() {
            self.fade_at_the_ends(&header, velocity);
        }
        self.position = match landing {
            Some((k, frame, region)) => {
                self.region = region;
                frame + (BLOCK - k) as f64 * velocity
            }
            None => start_of_block + advance,
        };
        if let Some(shadow) = &mut self.shadow {
            *shadow += base;
        }
        self.block += 1;
        // The rings have room because the worker only renders while fewer than `TARGET_AHEAD` frames wait.
        self.data.push_entire_slice(&self.block_buf).ok();
        self.headers.push(header).ok();
    }
}

/// Copies `count` frames of a stem from `start` on, forwards or (backwards) down from it, with silence outside the stem.
fn slice(pair: &[Vec<f32>; 2], start: i64, count: usize, backwards: bool, into: &mut [Vec<f32>; 2]) {
    let step = if backwards { -1 } else { 1 };
    for (source, target) in pair.iter().zip(into.iter_mut()) {
        target.clear();
        target.extend((0..count as i64).map(|i| usize::try_from(start + i * step).ok().and_then(|at| source.get(at)).copied().unwrap_or(0.0)));
    }
}
