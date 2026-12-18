//! The pad grid as the audio callback plays it (docs/engine-protocol.md, Pad grid): eight rows of eight pads, at most
//! one playing and one queued per row, launched and stopped on the master clock.
//!
//! A pad's audio is in memory before it plays: the decoded clip and, for a clip that follows the clock's tempo, a copy
//! stretched to a tempo near the clock's, made by a worker (or, offline, right here at a pass start). The callback only
//! reads it, at the speed that keeps clip beats on clock beats, so a launch lands on its boundary to the sample and a
//! clip stays in phase whatever the tempo does. Nothing here allocates or frees: what it lets go of goes to `garbage`.
use crate::cache::{self, LoadError};
use crate::clock::Clock;
use crate::dsp::DjFilter;
use crate::mixer::{discard, Garbage};
use crate::protocol::{ErrorCode, LaunchMode, PadState, Quantize};
use mint_studio_mix::stretch::Stretcher;
use rtrb::Producer;
use std::path::Path;
use std::sync::Arc;

pub const ROWS: usize = 8;
pub const COLUMNS: usize = 8;
/// The longest clip, in seconds.
pub const MAX_CLIP_SECONDS: f64 = 120.0;
/// What all loaded pads may hold, counting each clip three times its length.
pub const BUDGET_SECONDS: f64 = 1800.0;
/// A copy within this fraction of the clock's tempo is close enough; the callback resamples the rest.
pub const SETTLED: f64 = 0.005;
/// A stretch stays within this factor of the clip's own tempo.
const MAX_STRETCH: f64 = 2.0;
/// The fade of a pad that ends before its clip does.
const FADE_SECONDS: f64 = 0.005;
const SMOOTHING: f32 = 0.004;

/// Audio at the engine's rate, interleaved stereo, that plays `bpm` beats per minute.
pub struct Take {
    pub bpm: f64,
    pub samples: Box<[f32]>,
}

impl Take {
    fn frames(&self) -> usize {
        self.samples.len() / 2
    }

    /// The frame `at` (fractional) by linear interpolation; silence outside.
    fn read(&self, at: f64) -> [f32; 2] {
        let whole = at.floor();
        let part = (at - whole) as f32;
        let i = whole as i64;
        let frames = self.frames() as i64;
        let get = |i: i64| if (0..frames).contains(&i) { [self.samples[i as usize * 2], self.samples[i as usize * 2 + 1]] } else { [0.0; 2] };
        let (a, b) = (get(i), get(i + 1));
        [a[0] + (b[0] - a[0]) * part, a[1] + (b[1] - a[1]) * part]
    }
}

/// A loaded pad as the callback holds it.
pub struct PadClip {
    pub generation: u64,
    pub decoded: Arc<Take>,
    pub beats: f64,
    pub mode: LaunchMode,
    pub follow: bool,
    pub gain: f32,
    /// The stretched copy it plays, when the clock's tempo is not the clip's own.
    pub copy: Option<Arc<Take>>,
    /// A newer copy, taken at the next pass start.
    pub fresh: Option<Arc<Take>>,
}

impl PadClip {
    /// What a pass plays: the copy, or the decoded clip.
    fn take(&self) -> &Arc<Take> {
        self.copy.as_ref().unwrap_or(&self.decoded)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ReportKind {
    State(PadState),
    /// The pad let go of its stretched copy (it stopped, or the copy came too late).
    CopyDropped,
}

/// A pad's state change, for `clip.state`.
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub row: usize,
    pub column: usize,
    pub kind: ReportKind,
    pub frame: u64,
    /// The pending start or stop, as a clock beat; NaN when none.
    pub at_beat: f64,
    /// Clip beats into the pass; NaN when not playing.
    pub position: f64,
}

struct Voice {
    column: usize,
    take: Arc<Take>,
    /// Clip beats into the pass.
    position: f64,
    /// The fade-out's gain and its step per frame; a voice that is not ending has step 0.
    fade: f32,
    step: f32,
}

struct Row {
    pads: [Option<Box<PadClip>>; COLUMNS],
    voice: Option<Voice>,
    /// A voice fading out after a switch or a stop.
    old: Option<Voice>,
    queued: Option<(usize, f64)>,
    stopping: Option<f64>,
    /// The frames of the current block the queued pad starts and the playing one stops at.
    start_at: Option<u64>,
    stop_at: Option<u64>,
    gain: f32,
    gain_level: f32,
    mute: bool,
    mute_level: f32,
    filter: DjFilter,
    cue: bool,
}

impl Row {
    fn new(rate: u32) -> Self {
        Self { pads: Default::default(), voice: None, old: None, queued: None, stopping: None, start_at: None, stop_at: None, gain: 1.0, gain_level: 1.0, mute: false, mute_level: 1.0, filter: DjFilter::new(rate), cue: false }
    }
}

/// Where the callback puts what it lets go of and what it reports.
pub struct Outlets<'a> {
    pub garbage: &'a mut Producer<Garbage>,
    pub reports: &'a mut Producer<Report>,
}

impl Outlets<'_> {
    fn take(&mut self, take: Arc<Take>) {
        discard(self.garbage, Garbage::Take(take));
    }

    fn pad(&mut self, pad: Box<PadClip>) {
        discard(self.garbage, Garbage::Pad(pad));
    }

    fn report(&mut self, report: Report) {
        // The control side empties this every poll; a full ring only loses a state event.
        self.reports.push(report).ok();
    }
}

pub struct Grid {
    rows: [Row; ROWS],
    rate: f64,
    fade_step: f32,
    /// Offline, a copy is stretched at a pass start, as the export rule says; live a worker makes them.
    blocking: bool,
}

/// The read speed in clip beats per frame of a pad at the clock's `slope` (beats per frame).
fn speed(pad: &PadClip, slope: f64, rate: f64) -> f64 {
    let own = pad.decoded.bpm / (60.0 * rate);
    if pad.follow {
        slope.clamp(own / MAX_STRETCH, own * MAX_STRETCH)
    } else {
        own
    }
}

/// Whether a take at `bpm` is close enough to `target`.
pub fn near(bpm: f64, target: f64) -> bool {
    ((bpm - target) / target).abs() <= SETTLED
}

/// The tempo a copy for a clip at `own` bpm is made at for a clock at `clock` bpm.
pub fn copy_tempo(own: f64, clock: f64) -> f64 {
    clock.clamp(own / MAX_STRETCH, own * MAX_STRETCH)
}

impl Grid {
    pub fn new(rate: u32, blocking: bool) -> Self {
        Self { rows: std::array::from_fn(|_| Row::new(rate)), rate: rate as f64, fade_step: (1.0 / (FADE_SECONDS * rate as f64)) as f32, blocking }
    }

    pub fn set_rate(&mut self, rate: u32, blocking: bool) {
        self.rate = rate as f64;
        self.fade_step = (1.0 / (FADE_SECONDS * rate as f64)) as f32;
        self.blocking = blocking;
        for row in &mut self.rows {
            row.filter = row.filter.retuned(rate);
        }
    }

    fn report(out: &mut Outlets, row: usize, column: usize, state: PadState, frame: u64, at_beat: Option<f64>, position: Option<f64>) {
        out.report(Report { row, column, kind: ReportKind::State(state), frame, at_beat: at_beat.unwrap_or(f64::NAN), position: position.unwrap_or(f64::NAN) });
    }

    /// Lets go of a pad's stretched copies once it is neither playing nor queued.
    fn drop_copies(&mut self, row: usize, column: usize, out: &mut Outlets) {
        let Some(pad) = self.rows[row].pads[column].as_mut() else { return };
        let (copy, fresh) = (pad.copy.take(), pad.fresh.take());
        let any = copy.is_some() || fresh.is_some();
        for take in [copy, fresh].into_iter().flatten() {
            out.take(take);
        }
        if any {
            out.report(Report { row, column, kind: ReportKind::CopyDropped, frame: 0, at_beat: f64::NAN, position: f64::NAN });
        }
    }

    /// Moves the row's playing voice to the fade; the column it played, if any.
    fn retire(&mut self, row: usize, out: &mut Outlets) -> Option<usize> {
        let step = self.fade_step;
        let r = &mut self.rows[row];
        r.stopping = None;
        r.stop_at = None;
        let mut voice = r.voice.take()?;
        voice.step = step;
        let column = voice.column;
        if let Some(old) = r.old.replace(voice) {
            out.take(old.take);
        }
        Some(column)
    }

    /// Ends the row's playing voice with the fade; the pad is loaded again unless it is queued.
    fn fade_out(&mut self, row: usize, frame: u64, out: &mut Outlets) {
        let Some(column) = self.retire(row, out) else { return };
        if self.rows[row].queued.is_none_or(|(queued, _)| queued != column) {
            Self::report(out, row, column, PadState::Loaded, frame, None, None);
            self.drop_copies(row, column, out);
        }
    }

    /// Starts `column` from clip beat 0 at `frame`; the row's playing pad fades out.
    fn start(&mut self, row: usize, column: usize, frame: u64, clock: &Clock, out: &mut Outlets) {
        self.rows[row].queued = None;
        self.rows[row].start_at = None;
        if let Some(previous) = self.retire(row, out).filter(|previous| *previous != column) {
            Self::report(out, row, previous, PadState::Loaded, frame, None, None);
            self.drop_copies(row, previous, out);
        }
        self.refresh(row, column, clock.bpm, out);
        let r = &mut self.rows[row];
        let Some(pad) = r.pads[column].as_ref() else { return };
        r.voice = Some(Voice { column, take: pad.take().clone(), position: 0.0, fade: 1.0, step: 0.0 });
        Self::report(out, row, column, PadState::Playing, frame, None, Some(0.0));
    }

    /// At a pass start: takes a fresh copy, and offline stretches one when the clock has moved away from it.
    fn refresh(&mut self, row: usize, column: usize, clock_bpm: f64, out: &mut Outlets) {
        let (blocking, rate) = (self.blocking, self.rate);
        let Some(pad) = self.rows[row].pads[column].as_mut() else { return };
        if let Some(fresh) = pad.fresh.take() {
            if let Some(old) = pad.copy.replace(fresh) {
                out.take(old);
            }
        }
        if blocking && pad.follow {
            let target = copy_tempo(pad.decoded.bpm, clock_bpm);
            if !near(pad.take().bpm, target) {
                let copy = if near(pad.decoded.bpm, target) { None } else { Some(Arc::new(stretch(&pad.decoded, pad.beats, target, rate as u32))) };
                if let Some(old) = std::mem::replace(&mut pad.copy, copy) {
                    out.take(old);
                }
            }
        }
    }

    pub fn load(&mut self, row: usize, column: usize, clip: Box<PadClip>, frame: u64, out: &mut Outlets) {
        self.unload(row, column, frame, out);
        self.rows[row].pads[column] = Some(clip);
    }

    pub fn unload(&mut self, row: usize, column: usize, frame: u64, out: &mut Outlets) {
        let r = &mut self.rows[row];
        if r.queued.is_some_and(|(queued, _)| queued == column) {
            r.queued = None;
            r.start_at = None;
        }
        if r.voice.as_ref().is_some_and(|voice| voice.column == column) {
            self.fade_out(row, frame, out);
        }
        if let Some(old) = self.rows[row].pads[column].take() {
            out.pad(old);
        }
    }

    /// A stretched copy from the worker; it waits for the pad's next pass start.
    pub fn copy(&mut self, row: usize, column: usize, generation: u64, take: Arc<Take>, out: &mut Outlets) {
        let r = &mut self.rows[row];
        let active = r.queued.is_some_and(|(queued, _)| queued == column) || r.voice.as_ref().is_some_and(|voice| voice.column == column);
        match r.pads[column].as_mut().filter(|pad| pad.generation == generation && active) {
            Some(pad) => {
                if let Some(old) = pad.fresh.replace(take) {
                    out.take(old);
                }
            }
            None => {
                out.take(take);
                out.report(Report { row, column, kind: ReportKind::CopyDropped, frame: 0, at_beat: f64::NAN, position: f64::NAN });
            }
        }
    }

    /// `clip.launch`. False for an empty pad.
    pub fn launch(&mut self, row: usize, column: usize, quantize: Quantize, release: bool, frame: u64, clock: &Clock, out: &mut Outlets) -> bool {
        let Some(mode) = self.rows[row].pads[column].as_ref().map(|pad| pad.mode) else { return false };
        let r = &self.rows[row];
        let playing = r.voice.as_ref().is_some_and(|voice| voice.column == column);
        let queued = r.queued.is_some_and(|(queued, _)| queued == column);
        if release {
            if mode == LaunchMode::Gate {
                if playing {
                    self.fade_out(row, frame, out);
                } else if queued {
                    self.rows[row].queued = None;
                    self.rows[row].start_at = None;
                    Self::report(out, row, column, PadState::Loaded, frame, None, None);
                    self.drop_copies(row, column, out);
                }
            }
            return true;
        }
        if playing && matches!(mode, LaunchMode::Oneshot | LaunchMode::Gate) {
            return true;
        }
        self.queue(row, column, quantize, frame, clock, out);
        true
    }

    fn queue(&mut self, row: usize, column: usize, quantize: Quantize, frame: u64, clock: &Clock, out: &mut Outlets) {
        let block_start = frame - frame % crate::render::BLOCK as u64;
        let r = &mut self.rows[row];
        r.stopping = None;
        r.stop_at = None;
        if let Some((previous, _)) = r.queued.take().filter(|(previous, _)| *previous != column) {
            Self::report(out, row, previous, PadState::Loaded, frame, None, None);
            self.drop_copies(row, previous, out);
        }
        match clock.boundary(clock.beat_at(frame), quantize) {
            None => self.start(row, column, frame, clock, out),
            Some(beat) => {
                let r = &mut self.rows[row];
                r.queued = Some((column, beat));
                r.start_at = clock.frame_in_block(block_start, beat).map(|at| at.max(frame));
                let playing = r.voice.as_ref().is_some_and(|voice| voice.column == column);
                let position = r.voice.as_ref().filter(|_| playing).map(|voice| voice.position);
                Self::report(out, row, column, if playing { PadState::Playing } else { PadState::Queued }, frame, Some(beat), position);
            }
        }
    }

    /// `column.launch`: every loaded pad of the column, as a press, on one boundary.
    pub fn launch_column(&mut self, column: usize, quantize: Quantize, frame: u64, clock: &Clock, out: &mut Outlets) {
        for row in 0..ROWS {
            if self.rows[row].pads[column].is_some() {
                self.launch(row, column, quantize, false, frame, clock, out);
            }
        }
    }

    /// `clip.stop` of the rows in `rows` (a bit per row).
    pub fn stop(&mut self, rows: u8, quantize: Quantize, frame: u64, clock: &Clock, out: &mut Outlets) {
        let block_start = frame - frame % crate::render::BLOCK as u64;
        let boundary = clock.boundary(clock.beat_at(frame), quantize);
        for row in (0..ROWS).filter(|row| rows >> row & 1 == 1) {
            if let Some((queued, _)) = self.rows[row].queued.take() {
                self.rows[row].start_at = None;
                let playing = self.rows[row].voice.as_ref().is_some_and(|voice| voice.column == queued);
                if !playing {
                    Self::report(out, row, queued, PadState::Loaded, frame, None, None);
                    self.drop_copies(row, queued, out);
                }
            }
            let Some(column) = self.rows[row].voice.as_ref().map(|voice| voice.column) else { continue };
            match boundary {
                None => self.fade_out(row, frame, out),
                Some(beat) => {
                    let r = &mut self.rows[row];
                    r.stopping = Some(beat);
                    r.stop_at = clock.frame_in_block(block_start, beat).map(|at| at.max(frame));
                    let position = r.voice.as_ref().map(|voice| voice.position);
                    Self::report(out, row, column, PadState::Stopping, frame, Some(beat), position);
                }
            }
        }
    }

    pub fn set_gain(&mut self, row: usize, gain: f32) {
        self.rows[row].gain = gain;
    }

    pub fn set_mute(&mut self, row: usize, on: bool) {
        self.rows[row].mute = on;
    }

    pub fn set_filter(&mut self, row: usize, value: f32) {
        self.rows[row].filter.set(value);
    }

    pub fn set_cue(&mut self, row: usize, on: bool) {
        self.rows[row].cue = on;
    }

    /// The start of a block: where in it the queued pads start and the stopping ones stop, and a clock jump of `jump`
    /// beats carries the pads that follow the clock with it.
    pub fn tick(&mut self, block_start: u64, clock: &Clock, jump: f64) {
        let rate = self.rate;
        for r in &mut self.rows {
            r.start_at = r.queued.and_then(|(_, beat)| clock.frame_in_block(block_start, beat));
            r.stop_at = r.stopping.and_then(|beat| clock.frame_in_block(block_start, beat));
            if jump == 0.0 {
                continue;
            }
            for voice in [&mut r.voice, &mut r.old].into_iter().flatten() {
                let Some(pad) = r.pads[voice.column].as_ref() else { continue };
                // Only a clip that keeps clock beats goes with the clock; one held at a stretch limit drifts anyway.
                if !pad.follow || speed(pad, clock.slope(), rate) != clock.slope() {
                    continue;
                }
                voice.position = match pad.mode {
                    LaunchMode::Loop | LaunchMode::Gate => (voice.position + jump).rem_euclid(pad.beats),
                    LaunchMode::Retrigger | LaunchMode::Oneshot => (voice.position + jump).clamp(0.0, pad.beats),
                };
            }
        }
    }

    /// Adds the rows to `master` (and the cued rows to `cue`) for the frames starting at engine frame `frame`, and
    /// raises `peaks` to each row's peak.
    pub fn render(&mut self, master: &mut [f32], mut cue: Option<&mut [f32]>, frame: u64, clock: &Clock, peaks: &mut [[f32; 2]; ROWS], out: &mut Outlets) {
        let frames = master.len() / 2;
        for row in 0..ROWS {
            if self.rows[row].voice.is_none() && self.rows[row].old.is_none() && self.rows[row].start_at.is_none() {
                continue;
            }
            for i in 0..frames {
                let now = frame + i as u64;
                if self.rows[row].stop_at.is_some_and(|at| at <= now) {
                    self.fade_out(row, now, out);
                }
                if let Some((column, _)) = self.rows[row].queued.filter(|_| self.rows[row].start_at.is_some_and(|at| at <= now)) {
                    self.start(row, column, now, clock, out);
                }
                let mut sum = self.voice(row, now, clock, out);
                let r = &mut self.rows[row];
                if let Some(old) = r.old.as_mut() {
                    if let Some(pad) = r.pads[old.column].as_ref() {
                        let sample = old.take.read(old.position * 60.0 * self.rate / old.take.bpm);
                        sum[0] += sample[0] * pad.gain * old.fade;
                        sum[1] += sample[1] * pad.gain * old.fade;
                        old.position += speed(pad, clock.slope(), self.rate);
                    }
                    old.fade -= old.step;
                    if old.fade <= 0.0 || r.pads[old.column].is_none() {
                        if let Some(done) = r.old.take() {
                            out.take(done.take);
                        }
                    }
                }
                r.gain_level += (r.gain - r.gain_level) * SMOOTHING;
                r.mute_level += ((if r.mute { 0.0 } else { 1.0 }) - r.mute_level) * SMOOTHING;
                let shaped = r.filter.process([sum[0] * r.gain_level, sum[1] * r.gain_level]);
                if r.cue {
                    if let Some(cue) = cue.as_deref_mut() {
                        cue[i * 2] += shaped[0];
                        cue[i * 2 + 1] += shaped[1];
                    }
                }
                let main = [shaped[0] * r.mute_level, shaped[1] * r.mute_level];
                master[i * 2] += main[0];
                master[i * 2 + 1] += main[1];
                peaks[row][0] = peaks[row][0].max(main[0].abs());
                peaks[row][1] = peaks[row][1].max(main[1].abs());
            }
        }
    }

    /// One frame of the row's playing voice, which moves on and ends or wraps at the end of its pass.
    fn voice(&mut self, row: usize, now: u64, clock: &Clock, out: &mut Outlets) -> [f32; 2] {
        let rate = self.rate;
        let r = &mut self.rows[row];
        let Some(voice) = r.voice.as_mut() else { return [0.0; 2] };
        let Some(pad) = r.pads[voice.column].as_ref() else { return [0.0; 2] };
        let sample = voice.take.read(voice.position * 60.0 * rate / voice.take.bpm);
        let gained = [sample[0] * pad.gain, sample[1] * pad.gain];
        voice.position += speed(pad, clock.slope(), rate);
        if voice.position < pad.beats {
            return gained;
        }
        let (column, mode, beats) = (voice.column, pad.mode, pad.beats);
        match mode {
            LaunchMode::Loop | LaunchMode::Gate => {
                let position = voice.position - beats;
                self.refresh(row, column, clock.bpm, out);
                let r = &mut self.rows[row];
                if let (Some(voice), Some(pad)) = (r.voice.as_mut(), r.pads[column].as_ref()) {
                    voice.position = position;
                    if !Arc::ptr_eq(&voice.take, pad.take()) {
                        let previous = std::mem::replace(&mut voice.take, pad.take().clone());
                        out.take(previous);
                    }
                }
                Self::report(out, row, column, PadState::Playing, now + 1, None, Some(position));
            }
            LaunchMode::Retrigger | LaunchMode::Oneshot => {
                if let Some(done) = self.rows[row].voice.take() {
                    out.take(done.take);
                }
                Self::report(out, row, column, PadState::Loaded, now + 1, None, None);
                self.drop_copies(row, column, out);
            }
        }
        gained
    }
}

/// Decodes a clip (wav or flac, any rate, mono or stereo) and cuts out its `beats` at `bpm` from `start_ms`, at the
/// engine's `rate`.
pub fn decode(path: &Path, bpm: f64, beats: f64, start_ms: f64, rate: u32) -> Result<Take, LoadError> {
    let seconds = beats * 60.0 / bpm;
    if seconds > MAX_CLIP_SECONDS {
        return Err(LoadError::new(ErrorCode::InvalidValue, format!("the clip lasts {seconds:.1} s, more than {MAX_CLIP_SECONDS} s")));
    }
    let decoded = cache::load_mix(path, rate)?;
    let [left, right] = &decoded.pcm[3];
    let start = (start_ms * rate as f64 / 1000.0).round() as usize;
    let length = (seconds * rate as f64).round() as usize;
    if start + length > left.len() {
        return Err(LoadError::new(ErrorCode::InvalidValue, format!("{} is shorter than the clip's {beats} beats at {bpm} bpm from {start_ms} ms", path.display())));
    }
    let samples = (start..start + length).flat_map(|i| [left[i], right[i]]).collect();
    Ok(Take { bpm, samples })
}

/// A copy of `clip` (which holds `beats` beats) stretched to play at `bpm`, pitch kept.
pub fn stretch(clip: &Take, beats: f64, bpm: f64, rate: u32) -> Take {
    let length = (beats * 60.0 * rate as f64 / bpm).round() as usize;
    let input = clip.frames();
    let speed = input as f64 / length.max(1) as f64;
    let channels: [Vec<f32>; 2] = [0, 1].map(|c| (0..input).map(|i| clip.samples[i * 2 + c]).collect());
    let window = |from: usize, count: usize| -> [Vec<f32>; 2] { [0, 1].map(|c| (from..from + count).map(|i| channels[c].get(i).copied().unwrap_or(0.0)).collect()) };
    let mut stretcher = Stretcher::new(rate as f32);
    let lead = stretcher.lead(speed as f32);
    let first = window(0, lead);
    stretcher.start([&first[0], &first[1]]);
    const STEP: usize = 512;
    let mut out = [vec![0.0f32; length], vec![0.0f32; length]];
    let (mut read, mut done) = (lead, 0);
    while done < length {
        let count = STEP.min(length - done);
        let until = (((done + count) as f64 * speed).round() as usize + lead).max(read);
        let input = window(read, until - read);
        let [left, right] = &mut out;
        stretcher.run([&input[0], &input[1]], [&mut left[done..done + count], &mut right[done..done + count]]);
        read = until;
        done += count;
    }
    Take { bpm, samples: (0..length).flat_map(|i| [out[0][i], out[1][i]]).collect() }
}
