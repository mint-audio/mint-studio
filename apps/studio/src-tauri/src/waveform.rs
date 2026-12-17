//! Per-stem waveform summaries of a stem cache entry, for the decks' scrolling and overview waveforms.
//!
//! The stem cache is read-only here (`docs/stems.md`): summaries are written beside it, under the app's own data folder.
//! The wire format is little endian: `u32` format version (1), `u32` bin count, `f32` bins per second, then for each stem in
//! the order voice, drums, bass, rest: `bins` peak bytes and `bins` RMS bytes, each the linear level × 255 of one bin.
use std::fs::File;
use std::path::{Path, PathBuf};

use mint_studio_stems::cache::Cache;
use mint_studio_stems::types::Layout;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

pub const FORMAT_VERSION: u32 = 1;
pub const BINS_PER_SECOND: f32 = 100.0;
const STEMS: usize = 4;
const HEADER: usize = 12;

#[derive(Debug, serde::Serialize, PartialEq)]
pub struct WaveformError {
    /// `invalid_params`, `stems_not_ready` or `io_error`.
    pub code: &'static str,
    pub message: String,
}

fn error(code: &'static str, message: impl Into<String>) -> WaveformError {
    WaveformError { code, message: message.into() }
}

/// Hash and model id become path segments, so only their documented alphabets pass.
fn checked(track_hash: &str, model_id: &str) -> Result<(), WaveformError> {
    let hash_ok = !track_hash.is_empty() && track_hash.len() <= 128 && track_hash.bytes().all(|b| b.is_ascii_hexdigit());
    let model_ok = !model_id.is_empty()
        && model_id.len() <= 64
        && model_id != "."
        && model_id != ".."
        && model_id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"+._-".contains(&b));
    if hash_ok && model_ok {
        Ok(())
    } else {
        Err(error("invalid_params", "not a stem cache reference"))
    }
}

/// Accumulates peak and mean square per bin for one stem.
struct Summary {
    frames_per_bin: f64,
    peak: Vec<f32>,
    square: Vec<f64>,
    count: Vec<u32>,
}

impl Summary {
    fn new(sample_rate: u32) -> Self {
        Summary { frames_per_bin: f64::from(sample_rate) / f64::from(BINS_PER_SECOND), peak: Vec::new(), square: Vec::new(), count: Vec::new() }
    }

    fn push(&mut self, frame: usize, value: f32) {
        let bin = (frame as f64 / self.frames_per_bin) as usize;
        if bin >= self.peak.len() {
            self.peak.resize(bin + 1, 0.0);
            self.square.resize(bin + 1, 0.0);
            self.count.resize(bin + 1, 0);
        }
        self.peak[bin] = self.peak[bin].max(value.abs());
        self.square[bin] += f64::from(value) * f64::from(value);
        self.count[bin] += 1;
    }
}

/// Decodes `path` and folds each channel pair (stereo per stem: one pair; eight channels: four pairs) into `summaries[first..]`.
fn summarise(path: &Path, summaries: &mut [Summary], first: usize) -> Result<(), WaveformError> {
    let io = |e: &dyn std::fmt::Display| error("io_error", format!("{}: {e}", path.display()));
    let file = File::open(path).map_err(|e| io(&e))?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, MediaSourceStream::new(Box::new(file), Default::default()), &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| io(&e))?;
    let mut format = probed.format;
    let track = format.default_track().ok_or_else(|| io(&"no audio track"))?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &Default::default()).map_err(|e| io(&e))?;
    let mut frame = 0usize;
    let mut samples: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(DecodeError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(io(&e)),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = decoder.decode(&packet).map_err(|e| io(&e))?;
        let spec = *decoded.spec();
        let channels = spec.channels.count();
        let buffer = match &mut samples {
            Some(buffer) if buffer.capacity() >= decoded.capacity() * channels => buffer,
            slot => slot.insert(SampleBuffer::new(decoded.capacity() as u64, spec)),
        };
        buffer.copy_interleaved_ref(decoded);
        for chunk in buffer.samples().chunks_exact(channels) {
            for (pair, summary) in summaries[first..].iter_mut().enumerate().take(channels.div_ceil(2)) {
                let left = chunk[pair * 2];
                let right = chunk.get(pair * 2 + 1).copied().unwrap_or(left);
                summary.push(frame, (left + right) * 0.5);
            }
            frame += 1;
        }
    }
    Ok(())
}

fn level(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn encode(summaries: &[Summary]) -> Vec<u8> {
    let bins = summaries.iter().map(|s| s.peak.len()).max().unwrap_or(0);
    let mut out = Vec::with_capacity(HEADER + bins * STEMS * 2);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&(bins as u32).to_le_bytes());
    out.extend_from_slice(&BINS_PER_SECOND.to_le_bytes());
    for summary in summaries {
        out.extend((0..bins).map(|bin| level(f64::from(summary.peak.get(bin).copied().unwrap_or(0.0)))));
        out.extend((0..bins).map(|bin| match summary.count.get(bin) {
            Some(&n) if n > 0 => level((summary.square[bin] / f64::from(n)).sqrt()),
            _ => 0,
        }));
    }
    out
}

/// The summary of a finished cache entry, computed once and kept in `store`.
pub fn waveform(cache_dir: &Path, store: &Path, track_hash: &str, model_id: &str) -> Result<Vec<u8>, WaveformError> {
    checked(track_hash, model_id)?;
    let saved = store.join(format!("{track_hash}-{model_id}.v{FORMAT_VERSION}.bin"));
    if let Ok(bytes) = std::fs::read(&saved) {
        if bytes.len() >= HEADER {
            return Ok(bytes);
        }
    }
    let cache = Cache::new(cache_dir);
    let meta = cache.lookup(track_hash, model_id).ok_or_else(|| error("stems_not_ready", "the stems of this track are not split yet"))?;
    let dir: PathBuf = cache.entry_dir(track_hash, model_id);
    let mut summaries: Vec<Summary> = (0..STEMS).map(|_| Summary::new(meta.sample_rate)).collect();
    match meta.layout {
        Layout::StereoPerStem => {
            if meta.files.len() != STEMS {
                return Err(error("io_error", "meta.json does not list four stem files"));
            }
            for (at, name) in meta.files.iter().enumerate() {
                summarise(&dir.join(name), &mut summaries, at)?;
            }
        }
        Layout::EightChannel => {
            let name = meta.files.first().ok_or_else(|| error("io_error", "meta.json lists no stem file"))?;
            summarise(&dir.join(name), &mut summaries, 0)?;
        }
    }
    let bytes = encode(&summaries);
    std::fs::create_dir_all(store).and_then(|()| std::fs::write(&saved, &bytes)).map_err(|e| error("io_error", format!("{}: {e}", saved.display())))?;
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use mint_studio_stems::types::{AudioFormat, CacheMeta, Provider};

    const HASH: &str = "ab12";
    const MODEL: &str = "htdemucs";

    fn write_wav(path: &Path, channels: u16, frames: usize, value: impl Fn(usize, u16) -> f32) {
        let spec = hound::WavSpec { channels, sample_rate: 44_100, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
        let mut writer = hound::WavWriter::create(path, spec).unwrap();
        for frame in 0..frames {
            for channel in 0..channels {
                writer.write_sample(value(frame, channel)).unwrap();
            }
        }
        writer.finalize().unwrap();
    }

    fn entry(root: &Path, layout: Layout, files: Vec<String>) -> PathBuf {
        let dir = root.join("cache").join("stems").join(HASH).join(MODEL);
        std::fs::create_dir_all(&dir).unwrap();
        let meta = CacheMeta {
            schema_version: 1, track_hash: HASH.into(), model_id: MODEL.into(), model_version: None, model_sha256: "0".repeat(64), layout,
            format: AudioFormat::Wav, files, decode_sample_rate: 44_100, sample_rate: 44_100, duration_seconds: 1.0, provider: Provider::Cpu,
            device: "Test CPU".into(), ort_version: "1.32.0".into(), hop_percent: 75, split_seconds: 1.0, rtf: 1.0, created_at: "2026-01-01T00:00:00Z".into(),
        };
        std::fs::write(dir.join("meta.json"), serde_json::to_vec(&meta).unwrap()).unwrap();
        std::fs::write(dir.join("done"), "").unwrap();
        dir
    }

    fn parse(bytes: &[u8]) -> (usize, Vec<Vec<u8>>) {
        assert_eq!(u32::from_le_bytes(bytes[0..4].try_into().unwrap()), FORMAT_VERSION);
        let bins = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
        assert_eq!(f32::from_le_bytes(bytes[8..12].try_into().unwrap()), BINS_PER_SECOND);
        assert_eq!(bytes.len(), HEADER + bins * STEMS * 2);
        (bins, bytes[HEADER..].chunks(bins).map(<[u8]>::to_vec).collect())
    }

    #[test]
    fn stereo_stems_summarise_per_stem_and_are_kept() {
        let root = crate::testutil::scratch_dir("waveform-stereo");
        let files: Vec<String> = ["voice", "drums", "bass", "rest"].iter().map(|s| format!("{s}.wav")).collect();
        let dir = entry(&root, Layout::StereoPerStem, files.clone());
        // One second: voice silent, drums full scale, bass half, rest a quarter.
        for (at, file) in files.iter().enumerate() {
            let level = [0.0, 1.0, 0.5, 0.25][at];
            write_wav(&dir.join(file), 2, 44_100, |frame, _| if frame % 2 == 0 { level } else { -level });
        }
        let store = root.join("waveforms");
        let bytes = waveform(&root.join("cache"), &store, HASH, MODEL).unwrap();
        let (bins, lanes) = parse(&bytes);
        assert_eq!(bins, 100);
        let (voice, drums, bass) = (&lanes[0], &lanes[2], &lanes[4]);
        assert!(voice.iter().all(|&v| v == 0));
        assert!(drums.iter().all(|&v| v == 255));
        assert!(bass.iter().all(|&v| v == 128));
        let drums_rms = &lanes[3];
        assert!(drums_rms.iter().all(|&v| v == 255), "a full-scale square wave has full RMS");
        // A second call reads the saved summary, even with the cache entry gone.
        std::fs::remove_dir_all(root.join("cache")).unwrap();
        assert_eq!(waveform(&root.join("cache"), &store, HASH, MODEL).unwrap(), bytes);
    }

    #[test]
    fn an_eight_channel_entry_splits_into_four_pairs() {
        let root = crate::testutil::scratch_dir("waveform-eight");
        let dir = entry(&root, Layout::EightChannel, vec!["stems.wav".into()]);
        write_wav(&dir.join("stems.wav"), 8, 4_410, |_, channel| [0.0, 0.0, 1.0, 1.0, 0.0, 0.0, 0.5, 0.5][channel as usize]);
        let (bins, lanes) = parse(&waveform(&root.join("cache"), &root.join("waveforms"), HASH, MODEL).unwrap());
        assert_eq!(bins, 10);
        assert_eq!((lanes[0][0], lanes[2][0], lanes[4][0], lanes[6][0]), (0, 255, 0, 128));
    }

    #[test]
    fn unfinished_entries_and_odd_references_are_refused() {
        let root = crate::testutil::scratch_dir("waveform-refused");
        let cache = root.join("cache");
        assert_eq!(waveform(&cache, &root, HASH, MODEL).unwrap_err().code, "stems_not_ready");
        assert_eq!(waveform(&cache, &root, "../etc", MODEL).unwrap_err().code, "invalid_params");
        assert_eq!(waveform(&cache, &root, HASH, "..").unwrap_err().code, "invalid_params");
        assert_eq!(waveform(&cache, &root, HASH, "a/b").unwrap_err().code, "invalid_params");
    }
}
