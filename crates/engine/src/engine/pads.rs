//! The pad grid from the control side (features `pad_grid` and `clip_capture`): loading and capturing clips, the pad
//! memory budget, launches and stops, the rows, `clip.state`, and the stretch worker that keeps the copies of the clips
//! that follow the clock near its tempo.
use super::*;
use crate::pads::{self as grid_pads, near, PadClip, Report, ReportKind, Take, BUDGET_SECONDS, COLUMNS, MAX_CLIP_SECONDS, ROWS};
use crate::render::JOIN_FADE;
use hound::{SampleFormat as WavFormat, WavSpec, WavWriter};
use std::path::Path;

/// The clock's tempo counts as settled once it has stayed within 0.5 % for this long.
const SETTLE_SECONDS: f64 = 0.25;

/// A clip a pad holds, as the control side knows it.
struct Held {
    clip: ClipRef,
    mode: LaunchMode,
    follow: bool,
    beats: f64,
    seconds: f64,
    generation: u64,
    decoded: Arc<Take>,
}

#[derive(Default)]
struct Pad {
    held: Option<Held>,
    state: Option<PadState>,
    /// A load or capture on its way, by generation, and its length in seconds.
    loading: Option<(u64, f64)>,
    /// The tempo of the copy the callback holds or has been sent, and of one being stretched.
    copy: Option<f64>,
    wanted: Option<f64>,
}

impl Pad {
    fn state(&self) -> PadState {
        if self.held.is_none() {
            PadState::Empty
        } else {
            self.state.unwrap_or(PadState::Loaded)
        }
    }

    fn busy(&self) -> bool {
        matches!(self.state(), PadState::Queued | PadState::Playing | PadState::Stopping)
    }

    /// What the pad counts against the budget: the clip coming in, else the one it holds.
    fn seconds(&self) -> f64 {
        self.loading.map(|(_, seconds)| seconds).or(self.held.as_ref().map(|held| held.seconds)).unwrap_or(0.0)
    }
}

/// What a finished load or capture brings.
enum Arrival {
    Load { clip: ClipRef, mode: LaunchMode, follow: bool },
    Capture { deck: Deck, stems: Vec<Stem>, clip: ClipRef, mode: LaunchMode, launch: bool, regions: Vec<SourceSpan>, frames: u64 },
}

pub(super) struct Done {
    row: usize,
    column: usize,
    generation: u64,
    seq: u64,
    client: Client,
    arrival: Arrival,
    take: Result<Take, LoadError>,
}

struct Job {
    row: usize,
    column: usize,
    generation: u64,
    decoded: Arc<Take>,
    beats: f64,
    bpm: f64,
}

/// The worker that stretches copies, one at a time.
struct Stretcher {
    jobs: Sender<Job>,
    made: Receiver<(usize, usize, u64, Arc<Take>)>,
    _thread: std::thread::JoinHandle<()>,
}

pub(super) struct PadSide {
    pads: [[Pad; COLUMNS]; ROWS],
    pub quantize: Quantize,
    generation: u64,
    done_tx: Sender<Done>,
    done_rx: Receiver<Done>,
    stretcher: Option<Stretcher>,
    /// The tempo the clock has stayed near, and since which engine frame.
    settle: (f64, u64),
}

impl Default for PadSide {
    fn default() -> Self {
        let (done_tx, done_rx) = channel();
        Self { pads: Default::default(), quantize: Quantize::Bar, generation: 0, done_tx, done_rx, stretcher: None, settle: (crate::clock::START_BPM, 0) }
    }
}

impl PadSide {
    pub fn state(&self, row: usize, column: usize) -> PadState {
        self.pads[row][column].state()
    }

    pub fn any_loaded(&self) -> bool {
        self.pads.iter().flatten().any(|pad| pad.held.is_some())
    }

    /// Whether any pad holds a clip or has a load or capture on its way, at the engine's current rate.
    pub fn any_occupied(&self) -> bool {
        self.pads.iter().flatten().any(|pad| pad.held.is_some() || pad.loading.is_some())
    }

    /// The pad memory, in seconds, if `row`/`column` were to hold a clip of `seconds`.
    fn budget_with(&self, row: usize, column: usize, seconds: f64) -> f64 {
        let others: f64 = self.pads.iter().enumerate().flat_map(|(r, pads)| pads.iter().enumerate().map(move |(c, pad)| ((r, c), pad))).filter(|(at, _)| *at != (row, column)).map(|(_, pad)| pad.seconds()).sum();
        3.0 * (others + seconds)
    }
}

/// Puts the calling thread below the deck render workers, which run at normal priority, so a stretch never delays a
/// deck's block. On Linux the nice value is per thread.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn lower_priority() {
    // SAFETY: setpriority on the calling thread (who = 0) with a nice value in range has no memory effects. A refusal
    // leaves the thread at normal priority, which only costs the deck workers headroom.
    unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, STRETCH_NICE) };
}

/// The nice value of the stretch worker on Linux.
#[cfg(any(target_os = "linux", target_os = "android"))]
const STRETCH_NICE: i32 = 10;

#[cfg(target_vendor = "apple")]
fn lower_priority() {
    // SAFETY: sets the calling thread's QoS class; it has no memory effects.
    unsafe { libc::pthread_set_qos_class_self_np(libc::qos_class_t::QOS_CLASS_UTILITY, 0) };
}

#[cfg(windows)]
fn lower_priority() {
    use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    // SAFETY: the pseudo handle of the calling thread is always valid. A refusal leaves it at normal priority.
    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL).ok() };
}

fn stretch_worker(rate: u32) -> Stretcher {
    let (jobs, inbox) = channel::<Job>();
    let (out, made) = channel();
    let thread = std::thread::Builder::new()
        .name("pad-stretch".into())
        .spawn(move || {
            lower_priority();
            while let Ok(job) = inbox.recv() {
                let take = grid_pads::stretch(&job.decoded, job.beats, job.bpm, rate);
                if out.send((job.row, job.column, job.generation, Arc::new(take))).is_err() {
                    return;
                }
            }
        })
        .expect("the stretch worker starts");
    Stretcher { jobs, made, _thread: thread }
}

/// A stereo wav of 32-bit floats.
fn write_wav(path: &Path, rate: u32, samples: &[f32]) -> Result<(), String> {
    let spec = WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 32, sample_format: WavFormat::Float };
    let mut writer = WavWriter::create(path, spec).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    for sample in samples {
        writer.write_sample(*sample).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    writer.finalize().map_err(|e| format!("cannot finish {}: {e}", path.display()))
}

impl Engine {
    pub(super) fn pad_error(&mut self, seq: Option<u64>, client: Option<Client>, code: ErrorCode, message: &str, row: usize, column: usize) {
        self.errors += 1;
        let (row, column) = (Row::try_from(row as u8 + 1).ok(), Column::try_from(column as u8 + 1).ok());
        self.emit(EventBody::Error { seq, client, code, message: text(message), deck: None, export_id: None, row, column });
    }

    fn clip_state(&mut self, row: usize, column: usize, frame: u64, at_beat: Option<f64>, position: Option<f64>, seq: Option<u64>) {
        let pad = &self.pads.pads[row][column];
        let state = pad.state();
        let held = pad.held.as_ref();
        let body = EventBody::ClipState {
            row: Row::try_from(row as u8 + 1).expect("eight rows"),
            column: Column::try_from(column as u8 + 1).expect("eight columns"),
            state,
            mode: held.map(|held| held.mode),
            beats: held.map(|held| non_negative(held.beats)),
            follow_tempo: held.map(|held| held.follow),
            at_beat: at_beat.filter(|beat| beat.is_finite()).map(non_negative),
            position_beats: position.filter(|beats| beats.is_finite()).map(non_negative),
            seq,
        };
        self.events.push(Event { frame, body });
    }

    /// Checks that a pad may take a new clip of `seconds`; reports why not.
    fn admit(&mut self, command: &Command, row: usize, column: usize, seconds: f64) -> bool {
        if self.pads.pads[row][column].busy() {
            self.pad_error(Some(command.seq), Some(command.client), ErrorCode::PadBusy, "the pad is queued, playing or stopping", row, column);
            return false;
        }
        if seconds > MAX_CLIP_SECONDS {
            self.pad_error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, &format!("the clip lasts {seconds:.1} s, more than {MAX_CLIP_SECONDS} s"), row, column);
            return false;
        }
        if self.pads.budget_with(row, column, seconds) > BUDGET_SECONDS {
            self.pad_error(Some(command.seq), Some(command.client), ErrorCode::PadMemory, &format!("the pads would hold more than {BUDGET_SECONDS} s"), row, column);
            return false;
        }
        true
    }

    /// Runs `work` on a worker (offline: here and now) and hands its result to `finish_pad`.
    fn pad_work(&mut self, row: usize, column: usize, seconds: f64, command: &Command, arrival: Arrival, work: impl FnOnce() -> Result<Take, LoadError> + Send + 'static) {
        self.pads.generation += 1;
        let generation = self.pads.generation;
        self.pads.pads[row][column].loading = Some((generation, seconds));
        self.ack(command);
        let (seq, client) = (command.seq, command.client);
        if self.offline() {
            let take = work();
            return self.finish_pad(Done { row, column, generation, seq, client, arrival, take });
        }
        let tx = self.pads.done_tx.clone();
        std::thread::spawn(move || {
            let take = work();
            // The engine being gone is the only way this fails, and then nobody waits for the clip.
            tx.send(Done { row, column, generation, seq, client, arrival, take }).ok();
        });
    }

    pub(super) fn clip_load(&mut self, command: &Command, row: Row, column: Column, clip: &ClipRef, mode: Option<LaunchMode>, follow: Option<bool>) {
        let (row, column) = (row.get() as usize - 1, column.get() as usize - 1);
        let (bpm, beats) = (clip.bpm.get(), clip.beats.get());
        let seconds = beats * 60.0 / bpm;
        if !self.admit(command, row, column, seconds) {
            return;
        }
        let (path, start_ms, rate) = (PathBuf::from(clip.path.as_str()), clip.start_ms.map_or(0.0, NonNegative::get), self.rate);
        let arrival = Arrival::Load { clip: clip.clone(), mode: mode.unwrap_or(LaunchMode::Loop), follow: follow.unwrap_or(true) };
        self.pad_work(row, column, seconds, command, arrival, move || grid_pads::decode(&path, bpm, beats, start_ms, rate));
    }

    pub(super) fn finish_pad(&mut self, done: Done) {
        let Done { row, column, generation, seq, client, arrival, take } = done;
        let pad = &mut self.pads.pads[row][column];
        if pad.loading.is_none_or(|(waiting, _)| waiting != generation) {
            return;
        }
        pad.loading = None;
        let take = match take {
            Ok(take) => take,
            Err(e) => return self.pad_error(Some(seq), Some(client), e.code, &e.message, row, column),
        };
        if pad.busy() {
            return self.pad_error(Some(seq), Some(client), ErrorCode::PadBusy, "the pad was launched while its new clip was loading", row, column);
        }
        let (clip, mode, follow) = match &arrival {
            Arrival::Load { clip, mode, follow } => (clip.clone(), *mode, *follow),
            Arrival::Capture { clip, mode, .. } => (clip.clone(), *mode, true),
        };
        let decoded = Arc::new(take);
        let (beats, seconds) = (clip.beats.get(), clip.beats.get() * 60.0 / clip.bpm.get());
        let gain = db_gain(clip.gain_db.map_or(0.0, TrimDb::get));
        let held = Held { clip: clip.clone(), mode, follow, beats, seconds, generation, decoded: decoded.clone() };
        let rt = Box::new(PadClip { generation, decoded, beats, mode, follow, gain, copy: None, fresh: None });
        if !self.raw(None, Op::PadLoad { row, column, clip: rt }) {
            return self.pad_error(Some(seq), Some(client), ErrorCode::QueueFull, "the audio thread is not reading commands", row, column);
        }
        let pad = &mut self.pads.pads[row][column];
        *pad = Pad { held: Some(held), ..Pad::default() };
        if let Arrival::Capture { deck, stems, clip, launch, regions, frames, .. } = arrival {
            let (row_of, column_of) = (Row::try_from(row as u8 + 1).expect("eight rows"), Column::try_from(column as u8 + 1).expect("eight columns"));
            self.emit(EventBody::ClipCaptured { seq, client, deck, row: row_of, column: column_of, stems, clip, source_regions: regions, frames: Positive::try_from(frames.max(1)).expect("a capture has frames") });
            let frame = self.frame();
            self.clip_state(row, column, frame, None, None, Some(seq));
            if launch {
                let quantize = self.pads.quantize;
                self.want_copy(row, column, self.snapshot().bpm);
                self.raw(None, Op::Launch { row, column, quantize, release: false });
            }
            return;
        }
        let frame = self.frame();
        self.clip_state(row, column, frame, None, None, Some(seq));
    }

    pub(super) fn clip_unload(&mut self, command: &Command, row: Row, column: Column) {
        let (row, column) = (row.get() as usize - 1, column.get() as usize - 1);
        let pad = &mut self.pads.pads[row][column];
        if pad.busy() {
            return self.pad_error(Some(command.seq), Some(command.client), ErrorCode::PadBusy, "the pad is queued, playing or stopping", row, column);
        }
        pad.loading = None;
        if pad.held.is_none() {
            return self.ack(command);
        }
        *pad = Pad::default();
        self.raw(None, Op::PadUnload { row, column });
        self.ack(command);
        let frame = self.frame();
        self.clip_state(row, column, frame, None, None, None);
    }

    /// The quantize of a launch or stop: none with `at`, which fires exactly then.
    fn launch_quantize(&self, quantize: Option<Quantize>, at: Option<u64>) -> Quantize {
        if at.is_some() {
            Quantize::Off
        } else {
            quantize.unwrap_or(self.pads.quantize)
        }
    }

    pub(super) fn clip_launch(&mut self, command: &Command, row: Row, column: Column, quantize: Option<Quantize>, action: Option<PressAction>, at: Option<u64>) {
        let (r, c) = (row.get() as usize - 1, column.get() as usize - 1);
        if self.pads.pads[r][c].held.is_none() {
            return self.pad_error(Some(command.seq), Some(command.client), ErrorCode::PadEmpty, "the pad holds no clip", r, c);
        }
        let release = action == Some(PressAction::Release);
        if !release {
            self.want_copy(r, c, self.snapshot().bpm);
        }
        let quantize = self.launch_quantize(quantize, at);
        self.send_pad(command, (row, column), at, Op::Launch { row: r, column: c, quantize, release });
        let pad = &mut self.pads.pads[r][c];
        if !release && at.is_none() && pad.state() == PadState::Loaded {
            // Busy from now on for loads and captures, before the callback has said so.
            pad.state = Some(PadState::Queued);
        }
    }

    pub(super) fn column_launch(&mut self, command: &Command, column: Column, quantize: Option<Quantize>, at: Option<u64>) {
        let c = column.get() as usize - 1;
        let bpm = self.snapshot().bpm;
        for r in 0..ROWS {
            if self.pads.pads[r][c].held.is_some() {
                self.want_copy(r, c, bpm);
            }
        }
        let quantize = self.launch_quantize(quantize, at);
        self.send(command, None, at, Op::ColumnLaunch { column: c, quantize });
    }

    pub(super) fn clip_stop(&mut self, command: &Command, row: Option<Row>, quantize: Option<Quantize>, at: Option<u64>) {
        let rows = row.map_or(u8::MAX, |row| 1 << (row.get() - 1));
        let quantize = self.launch_quantize(quantize, at);
        self.send(command, None, at, Op::Stop { rows, quantize });
    }

    /// Asks for a copy of a pad that follows the clock at the clock's `bpm` unless it has one near it already.
    fn want_copy(&mut self, row: usize, column: usize, bpm: f64) {
        let pad = &self.pads.pads[row][column];
        let Some(held) = pad.held.as_ref().filter(|held| held.follow) else { return };
        let target = grid_pads::copy_tempo(held.clip.bpm.get(), bpm);
        let has = pad.copy.unwrap_or(held.clip.bpm.get());
        if near(has, target) || pad.wanted.is_some_and(|wanted| near(wanted, target)) || self.offline() {
            return;
        }
        let (generation, decoded, beats, own) = (held.generation, held.decoded.clone(), held.beats, held.clip.bpm.get());
        if near(own, target) {
            // The decoded clip is the copy for its own tempo.
            self.pads.pads[row][column].copy = Some(own);
            self.raw(None, Op::PadCopy { row, column, generation, take: decoded });
            return;
        }
        self.pads.pads[row][column].wanted = Some(target);
        let rate = self.rate;
        let stretcher = self.pads.stretcher.get_or_insert_with(|| stretch_worker(rate));
        // The worker lives as long as the engine.
        stretcher.jobs.send(Job { row, column, generation, decoded, beats, bpm: target }).ok();
    }

    pub(super) fn grid_quantize(&mut self, command: &Command, value: Quantize) {
        self.pads.quantize = value;
        self.ack(command);
    }

    /// What the callback reported of the pads, the finished loads and captures, and the copies the worker made.
    pub(super) fn pad_events(&mut self) {
        while let Ok(done) = self.pads.done_rx.try_recv() {
            self.finish_pad(done);
        }
        while let Ok(report) = self.reports.pop() {
            self.pad_report(report);
        }
        let made: Vec<_> = self.pads.stretcher.as_ref().map(|s| s.made.try_iter().collect()).unwrap_or_default();
        for (row, column, generation, take) in made {
            let pad = &mut self.pads.pads[row][column];
            if pad.held.as_ref().is_none_or(|held| held.generation != generation) || !pad.busy() {
                pad.wanted = None;
                continue;
            }
            pad.wanted = None;
            pad.copy = Some(take.bpm);
            self.raw(None, Op::PadCopy { row, column, generation, take });
        }
        self.settle_copies();
    }

    fn pad_report(&mut self, report: Report) {
        let Report { row, column, kind, frame, at_beat, position } = report;
        let pad = &mut self.pads.pads[row][column];
        match kind {
            ReportKind::CopyDropped => pad.copy = None,
            ReportKind::State(state) => {
                if pad.held.is_none() {
                    return;
                }
                pad.state = Some(state);
                self.clip_state(row, column, frame, Some(at_beat), Some(position), None);
            }
        }
    }

    /// Once the clock's tempo has settled, the playing and queued pads that follow it get a copy at that tempo.
    fn settle_copies(&mut self) {
        let (bpm, now) = (self.snapshot().bpm, self.frame());
        if !near(self.pads.settle.0, bpm) {
            self.pads.settle = (bpm, now);
            return;
        }
        if ((now - self.pads.settle.1) as f64) < SETTLE_SECONDS * self.rate as f64 {
            return;
        }
        for row in 0..ROWS {
            for column in 0..COLUMNS {
                if self.pads.pads[row][column].busy() {
                    self.want_copy(row, column, bpm);
                }
            }
        }
    }

    /// `clip.capture`: copies bars (or the active loop) of a deck's source into a pad and a file.
    pub(super) fn clip_capture(&mut self, command: &Command, capture: Capture) {
        let Capture { deck, stems, bars, row, column, path, mode, launch } = capture;
        let Some(index) = self.loaded(command, deck) else { return };
        let (r, c) = (row.get() as usize - 1, column.get() as usize - 1);
        let slot = &self.slots[index];
        let Some(grid) = slot.grid.clone() else {
            return self.pad_error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "a deck without a beat grid has no bars to capture", r, c);
        };
        if slot.mix_only && stems.is_some() {
            return self.error(Some(command.seq), Some(command.client), ErrorCode::StemsNotReady, "the deck plays the unsplit mix, which has no stems", Some(deck));
        }
        let playhead = self.predicted(index, self.frame());
        let line = self.predicted_line(index, self.frame());
        let slot = &self.slots[index];
        let edit = slot.edit.clone();
        // A loop counts while the playhead is in it, and with an edit list in a region that holds it.
        let looping = slot
            .worker
            .as_ref()
            .and_then(|w| w.shared.looping())
            .filter(|(start, end, active)| *active && *start <= playhead && playhead < *end && edit.as_ref().is_none_or(|edit| edit.holds(edit.region_at(line), *start, *end)));
        let spans: Vec<(u64, u64)> = match (looping, &edit) {
            (Some((start, end, _)), _) => {
                let (from, to) = (grid.beat(start), grid.beat(end));
                if (from - from.round()).abs() > 1e-3 || (to - from - (to - from).round()).abs() > 1e-3 || from.round() < 0.0 {
                    return self.pad_error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, "the active loop does not start on a beat or is not whole beats long", r, c);
                }
                vec![(from.round() as u64, (to - from).round() as u64)]
            }
            (None, None) => {
                let per_bar = slot.beats_per_bar as f64;
                let since = (grid.beat(playhead) - slot.downbeat) / per_bar;
                let end = slot.downbeat + (since + 1e-9).floor() * per_bar;
                let first = end - bars.get() as f64 * per_bar;
                if first < 0.0 {
                    return self.pad_error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, &format!("there are not {} bars before the playhead", bars.get()), r, c);
                }
                vec![(first as u64, bars.get() as u64 * slot.beats_per_bar as u64)]
            }
            (None, Some(edit)) => {
                // The edited timeline starts on a downbeat, so its bars count from timeline beat 0.
                let per_bar = slot.beats_per_bar as u64;
                let since = slot.line_beat(line).expect("checked above") / per_bar as f64;
                let end = (since + 1e-9).floor() as u64 * per_bar;
                let Some(first) = end.checked_sub(bars.get() as u64 * per_bar) else {
                    return self.pad_error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, &format!("there are not {} bars before the playhead", bars.get()), r, c);
                };
                edit.spans_between(first, end)
            }
        };
        let beats = spans.iter().map(|(_, beats)| *beats as f64).sum::<f64>();
        let worker = slot.worker.as_ref().expect("a loaded deck has a worker");
        let stems_held = worker.stems.clone();
        let ranges: Vec<(usize, usize)> = spans.iter().map(|&(first, beats)| (grid.at(first as f64).round().max(0.0) as usize, (grid.at((first + beats) as f64).round() as usize).min(stems_held.frames))).collect();
        let frames = ranges.iter().map(|(from, to)| to.saturating_sub(*from)).sum::<usize>();
        let rate = self.rate;
        let seconds = frames as f64 / rate as f64;
        let bpm = beats * 60.0 / seconds;
        let (Ok(bpm_of), Ok(beats_of), Ok(path_of)) = (Bpm::try_from(bpm), ClipBeats::try_from(beats), ClipPath::try_from(path.as_str().to_owned())) else {
            return self.pad_error(Some(command.seq), Some(command.client), ErrorCode::InvalidValue, &format!("{beats} beats in {seconds:.2} s are not a clip"), r, c);
        };
        if !self.admit(command, r, c, seconds) {
            return;
        }
        let mix_only = self.slots[index].mix_only;
        let chosen: Vec<Stem> = if mix_only { Vec::new() } else { stems.unwrap_or_else(|| Stem::ALL.to_vec()) };
        let parts: Vec<usize> = if mix_only { vec![3] } else { chosen.iter().map(|stem| stem.index()).collect() };
        let clip = ClipRef { path: path_of, bpm: bpm_of, beats: beats_of, start_ms: None, gain_db: None };
        let regions = spans.iter().map(|&(source_beat, beats)| SourceSpan { source_beat, beats: Positive::try_from(beats).expect("at least one beat") }).collect();
        let arrival = Arrival::Capture { deck, stems: chosen, clip, mode: mode.unwrap_or(LaunchMode::Loop), launch: launch.unwrap_or(false), regions, frames: frames as u64 };
        let file = PathBuf::from(path.as_str());
        self.pad_work(r, c, seconds, command, arrival, move || {
            let frame = |i: usize| [0, 1].map(|side| parts.iter().map(|part| stems_held.pcm[*part][side].get(i).copied().unwrap_or(0.0)).sum::<f32>());
            let samples = joined(&ranges, frame);
            write_wav(&file, rate, &samples).map_err(|message| LoadError::new(ErrorCode::IoError, message))?;
            Ok(Take { bpm, samples: samples.into() })
        });
    }
}

/// The frames of `ranges` one after another. Each join is crossfaded as a deck plays it: over 32 frames from the join
/// on, what follows the previous range in the source fades out under the next range.
fn joined(ranges: &[(usize, usize)], frame: impl Fn(usize) -> [f32; 2]) -> Vec<f32> {
    let mut samples = Vec::with_capacity(ranges.iter().map(|(from, to)| to.saturating_sub(*from) * 2).sum());
    let mut previous: Option<usize> = None;
    for &(from, to) in ranges {
        let at = samples.len();
        samples.extend((from..to).flat_map(&frame));
        if let Some(end) = previous {
            for j in 0..JOIN_FADE.min(to.saturating_sub(from)) {
                let weight = 1.0 - j as f32 / JOIN_FADE as f32;
                let old = frame(end + j);
                for side in 0..2 {
                    let sample = &mut samples[at + j * 2 + side];
                    *sample += (old[side] - *sample) * weight;
                }
            }
        }
        previous = Some(to);
    }
    samples
}

/// The fields of `clip.capture`.
pub(super) struct Capture {
    pub deck: Deck,
    pub stems: Option<Vec<Stem>>,
    pub bars: Bars,
    pub row: Row,
    pub column: Column,
    pub path: WavPath,
    pub mode: Option<LaunchMode>,
    pub launch: Option<bool>,
}

#[cfg(all(test, any(target_os = "linux", target_os = "android")))]
mod tests {
    use super::*;

    #[test]
    fn the_stretch_worker_runs_below_the_threads_that_start_it() {
        // SAFETY: getpriority on the calling thread reads its nice value.
        let nice = || unsafe { libc::getpriority(libc::PRIO_PROCESS, 0) };
        let before = nice();
        let worker = std::thread::spawn(move || {
            lower_priority();
            nice()
        })
        .join()
        .unwrap();
        // The nice value is set, not added; a thread already nicer than that keeps its own.
        assert_eq!(worker, before.max(STRETCH_NICE));
        assert_eq!(nice(), before, "only the worker's thread is lowered");
    }
}
