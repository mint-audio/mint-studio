//! Reading finished stems cache entries (`<cache>/stems/<h>/<model>/` with `done`): the voice stem for `has_voice` and
//! all four stems for the stems waveform. Analysis never writes there.
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use mint_studio_stems::cache::{Cache as StemsCache, DONE};
use mint_studio_stems::types::{CacheMeta, Layout};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::{AnalysisError, ErrorCode};

/// The order of the stem files of a stereo-per-stem entry and of the channel pairs of an eight-channel one.
pub const STEMS: usize = 4;

/// A finished stems entry.
pub struct Entry {
    pub model_id: String,
    pub dir: PathBuf,
    pub meta: CacheMeta,
    /// When `done` was written.
    pub done_at: SystemTime,
}

pub fn entry(cache_root: &Path, track_hash: &str, model_id: &str) -> Option<Entry> {
    let stems = StemsCache::new(cache_root);
    let meta = stems.lookup(track_hash, model_id)?;
    let dir = stems.entry_dir(track_hash, model_id);
    let done_at = fs::metadata(dir.join(DONE)).and_then(|m| m.modified()).ok()?;
    Some(Entry { model_id: model_id.to_owned(), dir, meta, done_at })
}

/// The finished entry of the track whose `done` is newest.
pub fn newest(cache_root: &Path, track_hash: &str) -> Option<Entry> {
    let models = fs::read_dir(cache_root.join("stems").join(track_hash)).ok()?;
    models
        .flatten()
        .filter_map(|model| entry(cache_root, track_hash, model.file_name().to_str()?))
        .max_by(|a, b| a.done_at.cmp(&b.done_at).then_with(|| b.model_id.cmp(&a.model_id)))
}

impl Entry {
    /// Decodes the entry's stems and gives every frame's mono sum `(L + R) / 2` of each stem (0 voice, 1 drums, 2 bass,
    /// 3 rest) to `each(stem, frame, value)`, stopping after `stems` stems. Returns the files' sample rate.
    pub fn read(&self, stems: usize, mut each: impl FnMut(usize, u64, f32)) -> Result<u32, AnalysisError> {
        let broken = |message: &str| AnalysisError::new(ErrorCode::DecodeFailed, format!("{}: {message}", self.dir.display()));
        let mut rate = None;
        match self.meta.layout {
            Layout::StereoPerStem => {
                if self.meta.files.len() != STEMS {
                    return Err(broken("meta.json does not list four stem files"));
                }
                for (stem, name) in self.meta.files.iter().enumerate().take(stems) {
                    rate = Some(decode_pairs(&self.dir.join(checked_name(name).ok_or_else(|| broken("bad stem file name"))?), 1, |_, frame, v| each(stem, frame, v))?);
                }
            }
            Layout::EightChannel => {
                let name = self.meta.files.first().and_then(|n| checked_name(n)).ok_or_else(|| broken("meta.json lists no stem file"))?;
                rate = Some(decode_pairs(&self.dir.join(name), stems, &mut each)?);
            }
        }
        rate.ok_or_else(|| broken("no stem was read"))
    }
}

/// A file name inside the entry, never a path out of it.
fn checked_name(name: &str) -> Option<&str> {
    (!name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\\'])).then_some(name)
}

/// Decodes `path` and gives the mono sum of each of its first `pairs` channel pairs, frame by frame.
fn decode_pairs(path: &Path, pairs: usize, mut each: impl FnMut(usize, u64, f32)) -> Result<u32, AnalysisError> {
    let failed = |e: &dyn std::fmt::Display| AnalysisError::new(ErrorCode::DecodeFailed, format!("{}: {e}", path.display()));
    let file = File::open(path).map_err(|e| failed(&e))?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(&hint, MediaSourceStream::new(Box::new(file), Default::default()), &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| failed(&e))?;
    let mut format = probed.format;
    let track = format.default_track().ok_or_else(|| failed(&"no audio track"))?;
    let (track_id, mut rate, declared) = (track.id, track.codec_params.sample_rate, track.codec_params.n_frames);
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &Default::default()).map_err(|e| failed(&e))?;
    let mut frame = 0u64;
    let mut samples: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymphoniaError::ResetRequired) => break,
            Err(e) => return Err(failed(&e)),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(failed(&e)),
        };
        let spec = *decoded.spec();
        rate = Some(spec.rate);
        let channels = spec.channels.count();
        let buffer = match &mut samples {
            Some(buffer) if buffer.capacity() >= decoded.capacity() * channels => buffer,
            slot => slot.insert(SampleBuffer::new(decoded.capacity() as u64, spec)),
        };
        buffer.copy_interleaved_ref(decoded);
        for chunk in buffer.samples().chunks_exact(channels) {
            // The container's declared length is authoritative over a padded final block.
            if declared.is_some_and(|n| frame >= n) {
                break;
            }
            for pair in 0..pairs.min(channels.div_ceil(2)) {
                let left = chunk[pair * 2];
                let right = chunk.get(pair * 2 + 1).copied().unwrap_or(left);
                each(pair, frame, (left + right) * 0.5);
            }
            frame += 1;
        }
    }
    rate.ok_or_else(|| failed(&"unknown sample rate"))
}
