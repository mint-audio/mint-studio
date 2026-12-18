//! Reads a stem cache entry (`docs/stems.md`), or decodes a whole mix for a deck whose stems are not split yet. The cache
//! is read-only here: `done` and `meta.json` are only read.
use crate::protocol::{ErrorCode, ModelId, TrackHash};
use serde::Deserialize;
use std::fs::File;
use std::path::{Path, PathBuf};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// The four stems as stereo pairs, in the order voice, drums, bass, rest, at the output's sample rate. A mix-only load
/// has its audio under `rest` and no samples in the other three.
pub struct Stems {
    pub frames: usize,
    pub pcm: [[Vec<f32>; 2]; 4],
}

#[derive(Debug)]
pub struct LoadError {
    pub code: ErrorCode,
    pub message: String,
}

impl LoadError {
    pub(crate) fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    fn invalid(message: impl Into<String>) -> Self {
        Self::new(ErrorCode::StemsMetaInvalid, message)
    }
}

impl std::fmt::Display for LoadError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for LoadError {}

#[derive(Deserialize)]
struct Meta {
    schema_version: u32,
    track_hash: String,
    model_id: String,
    layout: Layout,
    files: Vec<String>,
    sample_rate: u32,
    duration_seconds: f64,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "kebab-case")]
enum Layout {
    StereoPerStem,
    EightChannel,
}

pub fn entry_dir(cache: &Path, hash: &TrackHash, model: &ModelId) -> PathBuf {
    cache.join("stems").join(hash.as_str()).join(model.as_str())
}

/// Loads an entry and resamples it to `rate`, so the whole engine runs on one rate.
pub fn load(cache: &Path, hash: &TrackHash, model: &ModelId, rate: u32) -> Result<Stems, LoadError> {
    let dir = entry_dir(cache, hash, model);
    if !dir.join("done").is_file() {
        return Err(LoadError::new(ErrorCode::StemsNotReady, format!("no finished stems at {}", dir.display())));
    }
    let text = std::fs::read_to_string(dir.join("meta.json")).map_err(|e| LoadError::invalid(format!("meta.json: {e}")))?;
    let meta: Meta = serde_json::from_str(&text).map_err(|e| LoadError::invalid(format!("meta.json: {e}")))?;
    if meta.schema_version != 1 || meta.track_hash != hash.as_str() || meta.model_id != model.as_str() {
        return Err(LoadError::invalid("meta.json names another entry or schema version"));
    }
    let pairs = match (&meta.layout, meta.files.len()) {
        (Layout::StereoPerStem, 4) => {
            let mut pairs = Vec::new();
            for name in &meta.files {
                let mut file = decode(&dir.join(name)).map_err(Failure::in_cache)?;
                if file.channels.len() != 2 || file.rate != meta.sample_rate {
                    return Err(LoadError::invalid(format!("{name} is not stereo at {} Hz", meta.sample_rate)));
                }
                let right = file.channels.pop().unwrap_or_default();
                let left = file.channels.pop().unwrap_or_default();
                pairs.push([left, right]);
            }
            pairs
        }
        (Layout::EightChannel, 1) => {
            let file = decode(&dir.join(&meta.files[0])).map_err(Failure::in_cache)?;
            if file.channels.len() != 8 || file.rate != meta.sample_rate {
                return Err(LoadError::invalid(format!("{} does not have eight channels at {} Hz", meta.files[0], meta.sample_rate)));
            }
            let mut channels = file.channels.into_iter();
            let mut pairs = Vec::new();
            while let (Some(left), Some(right)) = (channels.next(), channels.next()) {
                pairs.push([left, right]);
            }
            pairs
        }
        _ => return Err(LoadError::invalid("the layout does not match the number of files")),
    };
    let frames = pairs[0][0].len();
    if pairs.iter().any(|pair| pair[0].len() != frames || pair[1].len() != frames) {
        return Err(LoadError::invalid("the stems differ in length"));
    }
    let wanted = meta.duration_seconds * meta.sample_rate as f64;
    if frames == 0 || (frames as f64 - wanted).abs() > meta.sample_rate as f64 / 10.0 {
        return Err(LoadError::invalid(format!("{frames} frames decoded for a duration of {} s", meta.duration_seconds)));
    }
    let Ok(pcm) = <[[Vec<f32>; 2]; 4]>::try_from(pairs) else {
        return Err(LoadError::invalid("four stems are needed"));
    };
    if meta.sample_rate == rate {
        return Ok(Stems { frames, pcm });
    }
    let pcm = pcm.map(|pair| pair.map(|channel| resample(&channel, meta.sample_rate, rate)));
    Ok(Stems { frames: pcm[0][0].len(), pcm })
}

/// Decodes a whole track (wav, flac, mp3, ogg vorbis, m4a/aac) as the one part of a mix-only deck, at `rate`.
pub fn load_mix(path: &Path, rate: u32) -> Result<Stems, LoadError> {
    let file = decode(path).map_err(Failure::in_mix)?;
    let mut channels = file.channels.into_iter();
    let (Some(left), right) = (channels.next(), channels.next()) else {
        return Err(LoadError::new(ErrorCode::FormatUnsupported, format!("{} has no audio channel", path.display())));
    };
    let right = right.unwrap_or_else(|| left.clone());
    if left.is_empty() {
        return Err(LoadError::new(ErrorCode::IoError, format!("{} holds no audio", path.display())));
    }
    let pair = if file.rate == rate { [left, right] } else { [resample(&left, file.rate, rate), resample(&right, file.rate, rate)] };
    let frames = pair[0].len();
    Ok(Stems { frames, pcm: [Default::default(), Default::default(), Default::default(), pair] })
}

const SINC_WIDTH: i64 = 16;
const SINC_PHASES: usize = 512;

/// Windowed-sinc conversion with a band limit at the lower of the two Nyquist rates.
fn resample(input: &[f32], from: u32, to: u32) -> Vec<f32> {
    let step = from as f64 / to as f64;
    let cutoff = step.recip().min(1.0);
    let taps = (2 * SINC_WIDTH) as usize;
    let table: Vec<f32> = (0..SINC_PHASES)
        .flat_map(|phase| {
            let fraction = phase as f64 / SINC_PHASES as f64;
            (0..taps).map(move |tap| {
                let x = (tap as i64 - SINC_WIDTH + 1) as f64 - fraction;
                let window = 0.5 + 0.5 * (std::f64::consts::PI * x / SINC_WIDTH as f64).cos();
                let arg = std::f64::consts::PI * x * cutoff;
                let sinc = if arg == 0.0 { 1.0 } else { arg.sin() / arg };
                (cutoff * sinc * window) as f32
            })
        })
        .collect();
    let frames = (input.len() as f64 / step) as usize;
    (0..frames)
        .map(|i| {
            let at = i as f64 * step;
            let base = at.floor() as i64;
            let phase = ((at - base as f64) * SINC_PHASES as f64) as usize;
            let kernel = &table[phase * taps..(phase + 1) * taps];
            (0..taps).map(|tap| usize::try_from(base + tap as i64 - SINC_WIDTH + 1).ok().and_then(|n| input.get(n)).map_or(0.0, |s| s * kernel[tap])).sum()
        })
        .collect()
}

struct Decoded {
    rate: u32,
    channels: Vec<Vec<f32>>,
}

/// Why a file did not decode.
enum Failure {
    /// It cannot be opened or read.
    Unreadable(String),
    /// It is not in a format the engine decodes.
    Unsupported(String),
    /// It is in such a format but broken.
    Broken(String),
}

impl Failure {
    /// Inside a cache entry anything but a missing file means the entry is damaged.
    fn in_cache(self) -> LoadError {
        match self {
            Failure::Unreadable(message) => LoadError::new(ErrorCode::IoError, message),
            Failure::Unsupported(message) | Failure::Broken(message) => LoadError::invalid(message),
        }
    }

    fn in_mix(self) -> LoadError {
        match self {
            Failure::Unreadable(message) | Failure::Broken(message) => LoadError::new(ErrorCode::IoError, message),
            Failure::Unsupported(message) => LoadError::new(ErrorCode::FormatUnsupported, message),
        }
    }
}

/// Decodes a whole file to f32, one vector per channel.
fn decode(path: &Path) -> Result<Decoded, Failure> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let file = File::open(path).map_err(|e| Failure::Unreadable(at(&e)))?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = symphonia::default::get_probe().format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default()).map_err(|e| Failure::Unsupported(at(&e)))?;
    let mut format = probed.format;
    let track = format.default_track().ok_or_else(|| Failure::Unsupported(format!("{} has no audio", path.display())))?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &Default::default()).map_err(|e| Failure::Unsupported(at(&e)))?;
    let mut rate = 0;
    let mut channels: Vec<Vec<f32>> = Vec::new();
    let mut samples: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(DecodeError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(DecodeError::IoError(e)) => return Err(Failure::Unreadable(at(&e))),
            Err(e) => return Err(Failure::Broken(at(&e))),
        };
        if packet.track_id() != id {
            continue;
        }
        let audio = match decoder.decode(&packet) {
            Ok(audio) => audio,
            // A damaged frame of a compressed stream is skipped, as players do.
            Err(DecodeError::DecodeError(_)) => continue,
            Err(e) => return Err(Failure::Broken(at(&e))),
        };
        let spec = *audio.spec();
        rate = spec.rate;
        let count = spec.channels.count();
        if channels.is_empty() {
            channels = vec![Vec::new(); count];
        }
        if count != channels.len() {
            return Err(Failure::Broken(format!("{} changes its channel count", path.display())));
        }
        let buffer = samples.get_or_insert_with(|| SampleBuffer::new(audio.capacity() as u64, spec));
        buffer.copy_interleaved_ref(audio);
        for frame in buffer.samples().chunks_exact(count) {
            for (channel, sample) in channels.iter_mut().zip(frame) {
                channel.push(*sample);
            }
        }
    }
    Ok(Decoded { rate, channels })
}
