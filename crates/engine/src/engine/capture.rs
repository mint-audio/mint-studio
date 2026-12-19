//! Recording the master to a file, and exporting a script offline.
use super::*;
use crate::backend::Offline;
use hound::{SampleFormat as WavFormat, WavSpec, WavWriter};
use std::fs::File;
use std::io::BufWriter;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64};
use std::thread::JoinHandle;

/// Samples the recorder's ring holds, about three seconds.
const RECORD_RING: usize = 1 << 18;
const PROGRESS_EVERY: Duration = Duration::from_secs(1);
/// Frames an export renders between two looks at the cancel flag.
const EXPORT_CHUNK: usize = 4096;

type Wav = WavWriter<BufWriter<File>>;

struct Settings {
    directory: PathBuf,
    bit_depth: u8,
}

#[derive(Default)]
struct Written {
    samples: AtomicU64,
    failed: Mutex<Option<String>>,
    finished: AtomicBool,
}

struct Recorder {
    path: PathBuf,
    bit_depth: u8,
    written: Arc<Written>,
    thread: Option<JoinHandle<()>>,
    stopping: bool,
    last: Option<Instant>,
}

pub(super) struct ExportSpec {
    pub id: Id,
    pub path: PathBuf,
    pub format: AudioFormat,
    pub rate: u32,
    pub bits: u8,
    pub frames: u64,
    pub script: Vec<Command>,
}

enum ExportMessage {
    Progress(String, f64),
    Done(String, PathBuf, u64),
    Failed(String, String),
}

struct Export {
    cancel: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

pub(super) struct Capture {
    settings: Settings,
    recorder: Option<Recorder>,
    exports: HashMap<String, Export>,
    messages: Sender<ExportMessage>,
    inbox: Receiver<ExportMessage>,
}

impl Default for Capture {
    fn default() -> Self {
        let (messages, inbox) = channel();
        Self { settings: Settings { directory: PathBuf::from("."), bit_depth: 24 }, recorder: None, exports: HashMap::new(), messages, inbox }
    }
}

impl Capture {
    pub(super) fn recording(&self) -> bool {
        self.recorder.as_ref().is_some_and(|recorder| !recorder.stopping)
    }
}

fn wav_spec(rate: u32, bits: u8) -> WavSpec {
    WavSpec { channels: 2, sample_rate: rate, bits_per_sample: bits as u16, sample_format: if bits == 32 { WavFormat::Float } else { WavFormat::Int } }
}

fn write_sample(writer: &mut Wav, sample: f32, bits: u8) -> Result<(), hound::Error> {
    match bits {
        16 => writer.write_sample((sample.clamp(-1.0, 1.0) * 32767.0).round() as i16),
        24 => writer.write_sample((sample.clamp(-1.0, 1.0) * 8_388_607.0).round() as i32),
        _ => writer.write_sample(sample),
    }
}

/// Drains the ring into the file until the mixer lets go of the ring.
fn write_ring(mut writer: Wav, mut ring: Consumer<f32>, bits: u8, written: Arc<Written>) {
    let mut result = Ok(());
    'drain: loop {
        let waiting = ring.slots();
        if waiting == 0 {
            if ring.is_abandoned() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        for _ in 0..waiting {
            if let Err(e) = write_sample(&mut writer, ring.pop().unwrap_or(0.0), bits) {
                result = Err(e);
                break 'drain;
            }
        }
        written.samples.fetch_add(waiting as u64, Relaxed);
    }
    if let Err(e) = result.and(writer.finalize()) {
        *locked(&written.failed) = Some(e.to_string());
    }
    written.finished.store(true, Relaxed);
}

impl Engine {
    pub(super) fn recording(&self) -> bool {
        self.capture.recording()
    }

    pub(super) fn record_configure(&mut self, command: &Command, directory: Option<&NonEmpty>, format: Option<AudioFormat>, bit_depth: Option<BitDepth>) {
        if format == Some(AudioFormat::Flac) {
            return self.fail(command, ErrorCode::FormatUnsupported, "flac recording is not supported; wav is".into());
        }
        if let Some(directory) = directory {
            self.capture.settings.directory = directory.as_str().into();
        }
        if let Some(bits) = bit_depth {
            self.capture.settings.bit_depth = bits.get();
        }
        self.ack(command);
    }

    pub(super) fn record_start(&mut self, command: &Command, path: Option<&NonEmpty>) {
        if self.capture.recorder.is_some() {
            return self.fail(command, ErrorCode::RecordFailed, "a recording is already running".into());
        }
        let settings = &self.capture.settings;
        let path = path.map_or_else(
            || {
                let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |since| since.as_secs());
                // A name the engine chooses never replaces a file that is there.
                (1..)
                    .map(|n| settings.directory.join(if n == 1 { format!("mint-studio-{stamp}.wav") } else { format!("mint-studio-{stamp}-{n}.wav") }))
                    .find(|path| !path.exists())
                    .expect("some numbered name is free")
            },
            |path| path.as_str().into(),
        );
        let bits = settings.bit_depth;
        let writer = match WavWriter::create(&path, wav_spec(self.rate, bits)) {
            Ok(writer) => writer,
            Err(e) => return self.fail(command, ErrorCode::RecordFailed, format!("cannot write {}: {e}", path.display())),
        };
        let (producer, ring) = RingBuffer::new(RECORD_RING);
        let written = Arc::new(Written::default());
        let shared = written.clone();
        let thread = std::thread::Builder::new().name("recorder".into()).spawn(move || write_ring(writer, ring, bits, shared)).expect("the recorder thread starts");
        self.capture.recorder = Some(Recorder { path, bit_depth: bits, written, thread: Some(thread), stopping: false, last: None });
        self.send(command, None, None, Op::Record(Some(producer)));
    }

    pub(super) fn record_stop(&mut self, command: &Command) {
        match self.capture.recorder.as_mut() {
            Some(recorder) if !recorder.stopping => {
                recorder.stopping = true;
                self.send(command, None, None, Op::Record(None));
            }
            _ => self.ack(command),
        }
    }

    pub(super) fn export_start(&mut self, command: &Command, spec: ExportSpec) {
        if spec.format == AudioFormat::Flac {
            return self.fail(command, ErrorCode::FormatUnsupported, "flac export is not supported; wav is".into());
        }
        let key = spec.id.as_str().to_owned();
        if self.capture.exports.contains_key(&key) {
            return self.fail(command, ErrorCode::InvalidValue, format!("export {key} is already running"));
        }
        let (cache, registry, messages, cancel) = (self.cache.clone(), self.registry.clone(), self.capture.messages.clone(), Arc::new(AtomicBool::new(false)));
        let flag = cancel.clone();
        let thread = std::thread::Builder::new()
            .name("export".into())
            .spawn(move || {
                let id = spec.id.as_str().to_owned();
                let message = match render_export(cache, registry, &spec, &messages, &flag) {
                    Ok(frames) => ExportMessage::Done(id, spec.path.clone(), frames),
                    Err(reason) => {
                        // The partial file is of no use to anyone.
                        std::fs::remove_file(&spec.path).ok();
                        ExportMessage::Failed(id, reason)
                    }
                };
                // The engine being gone is the only way this fails, and then nobody waits for the export.
                messages.send(message).ok();
            })
            .expect("the export thread starts");
        self.capture.exports.insert(key, Export { cancel, thread: Some(thread) });
        self.ack(command);
    }

    pub(super) fn export_cancel(&mut self, command: &Command, id: &Id) {
        match self.capture.exports.get(id.as_str()) {
            Some(export) => {
                export.cancel.store(true, Relaxed);
                self.ack(command);
            }
            None => self.fail(command, ErrorCode::InvalidValue, format!("there is no running export {}", id.as_str())),
        }
    }

    pub(super) fn capture_events(&mut self, now: Instant) {
        self.record_events(now);
        while let Ok(message) = self.capture.inbox.try_recv() {
            match message {
                ExportMessage::Progress(id, fraction) => self.emit(EventBody::ExportProgress { export_id: Id::try_from(id).expect("the id came from an export"), fraction: Unit::try_from(fraction.clamp(0.0, 1.0)).expect("the fraction was clamped") }),
                ExportMessage::Done(id, path, frames) => {
                    self.finish_export(&id);
                    self.emit(EventBody::ExportDone { export_id: Id::try_from(id).expect("the id came from an export"), path: text(&path.to_string_lossy()), frames: Positive::try_from(frames.max(1)).expect("the frames are positive") });
                }
                ExportMessage::Failed(id, reason) => {
                    self.finish_export(&id);
                    self.errors += 1;
                    self.emit(EventBody::Error { seq: None, client: None, code: ErrorCode::ExportFailed, message: text(&reason), deck: None, export_id: Id::try_from(id).ok(), row: None, column: None });
                }
            }
        }
    }

    fn finish_export(&mut self, id: &str) {
        if let Some(thread) = self.capture.exports.remove(id).and_then(|mut export| export.thread.take()) {
            thread.join().ok();
        }
    }

    fn record_events(&mut self, now: Instant) {
        let Some(recorder) = self.capture.recorder.as_mut() else { return };
        let (frames, failed, finished) = (recorder.written.samples.load(Relaxed) / 2, locked(&recorder.written.failed).clone(), recorder.written.finished.load(Relaxed));
        let (path, bytes) = (text(&recorder.path.to_string_lossy()), frames * 2 * recorder.bit_depth as u64 / 8);
        let state = if failed.is_some() {
            RecordState::Failed
        } else if finished {
            RecordState::Stopped
        } else if recorder.last.is_none_or(|last| now - last >= PROGRESS_EVERY) {
            recorder.last = Some(now);
            RecordState::Recording
        } else {
            return;
        };
        if state != RecordState::Recording {
            if let Some(thread) = recorder.thread.take() {
                thread.join().ok();
            }
            self.capture.recorder = None;
        }
        if let Some(reason) = failed {
            self.errors += 1;
            self.emit(EventBody::Error { seq: None, client: None, code: ErrorCode::RecordFailed, message: text(&reason), deck: None, export_id: None, row: None, column: None });
            self.raw(None, Op::Record(None));
        }
        self.emit(EventBody::RecordProgress { state, path, frames, bytes });
    }
}

/// Renders the script on an offline engine of its own, so a live set and an export of the same script sound alike.
fn render_export(cache: PathBuf, registry: Arc<Mutex<Registry>>, spec: &ExportSpec, messages: &Sender<ExportMessage>, cancel: &AtomicBool) -> Result<u64, String> {
    let request = StreamRequest { sample_rate: spec.rate, ..StreamRequest::default() };
    let mut engine = Engine::open_shared(EngineConfig { cache, request }, Box::new(Offline), registry).map_err(|e| e.message)?;
    engine.cue_tap = None;
    engine.raw(None, Op::CueSink(None));
    // A render plays its decks at their own level: through the crossfader, not on the live default sides, where the
    // centred constant-power curve would take 3 dB off every deck. A script that wants sides assigns them.
    for deck in 0..crate::mixer::DECKS {
        engine.raw(None, Op::Xfade { deck, side: Side::Center });
    }
    let mut writer = WavWriter::create(&spec.path, wav_spec(spec.rate, spec.bits)).map_err(|e| format!("cannot write {}: {e}", spec.path.display()))?;
    let id = spec.id.as_str().to_owned();
    let mut done = 0u64;
    let mut advance = |engine: &mut Engine, until: u64, done: &mut u64| -> Result<(), String> {
        while *done < until {
            if cancel.load(Relaxed) {
                return Err("the export was cancelled".into());
            }
            let count = (until - *done).min(EXPORT_CHUNK as u64) as usize;
            let samples = engine.render(count).ok_or("the offline engine cannot render")?;
            write_samples(&mut writer, &samples, spec.bits, &spec.path)?;
            *done += count as u64;
            messages.send(ExportMessage::Progress(id.clone(), *done as f64 / spec.frames as f64)).ok();
        }
        Ok(())
    };
    for command in &spec.script {
        let at = match command.at {
            Some(At::Frame(at)) => at.frame.max(done),
            _ => done,
        };
        if at >= spec.frames {
            break;
        }
        advance(&mut engine, at, &mut done)?;
        let mut command = command.clone();
        if matches!(command.at, Some(At::Frame(_))) {
            command.at = None;
        }
        engine.handle(command);
        for event in engine.poll() {
            if let EventBody::Error { message, .. } = event.body {
                return Err(message.as_str().to_owned());
            }
        }
    }
    advance(&mut engine, spec.frames, &mut done)?;
    writer.finalize().map_err(|e| format!("cannot finish {}: {e}", spec.path.display()))?;
    Ok(done)
}

fn write_samples(writer: &mut Wav, samples: &[f32], bits: u8, path: &Path) -> Result<(), String> {
    samples.iter().try_for_each(|sample| write_sample(writer, *sample, bits)).map_err(|e| format!("cannot write {}: {e}", path.display()))
}
