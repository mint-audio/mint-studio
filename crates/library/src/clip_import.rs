//! `clips_import`: decodes a WAV, AIFF, FLAC or MP3 file and stores it in the clip store as FLAC
//! (`<uid>.flac`), as an imported clip (docs/library.md, Clips).

use crate::clips::{check_musical, load_clip};
use crate::error::{invalid, not_found, ErrorCode, LibraryError, Result};
use crate::jobs;
use crate::types::*;
use crate::util::{clip_chars, new_uid, now_ms};
use crate::Library;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::Write;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

/// Longest clip accepted: 256 beats at 20 BPM.
const MAX_SECONDS: u64 = 768;

/// `clips_import` input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClipsImport {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpm: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub beats: Option<f64>,
}

/// Decoded audio: interleaved samples at `bits` per sample.
struct Decoded {
    samples: Vec<i32>,
    channels: usize,
    sample_rate: u32,
    bits: usize,
}

fn unreadable(path: &Path, e: impl std::fmt::Display) -> LibraryError {
    LibraryError::new(ErrorCode::InvalidArgument, format!("{} is not readable audio: {e}", path.display()))
}

fn decode(path: &Path) -> Result<Decoded> {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    if !matches!(ext.as_str(), "wav" | "aif" | "aiff" | "flac" | "mp3") {
        return invalid("clips are imported from WAV, AIFF, FLAC or MP3");
    }
    let file = fs::File::open(path)?;
    let mut hint = Hint::new();
    hint.with_extension(&ext);
    let probed = symphonia::default::get_probe()
        .format(&hint, MediaSourceStream::new(Box::new(file), Default::default()), &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| unreadable(path, e))?;
    let mut format = probed.format;
    let track = format.tracks().iter().find(|t| t.codec_params.codec != CODEC_TYPE_NULL).ok_or_else(|| unreadable(path, "no audio track"))?;
    let id = track.id;
    let params = track.codec_params.clone();
    let channels = params.channels.map(|c| c.count()).ok_or_else(|| unreadable(path, "unknown channel count"))?;
    if !(1..=2).contains(&channels) {
        return invalid("a clip is mono or stereo");
    }
    let sample_rate = params.sample_rate.ok_or_else(|| unreadable(path, "unknown sample rate"))?;
    if !(8000..=192_000).contains(&sample_rate) {
        return invalid("a clip is 8-192 kHz");
    }
    let bits = if params.bits_per_sample.is_some_and(|b| b > 16) { 24 } else { 16 };
    let max = MAX_SECONDS as usize * sample_rate as usize * channels;
    let mut decoder = symphonia::default::get_codecs().make(&params, &DecoderOptions::default()).map_err(|e| unreadable(path, e))?;
    let mut samples: Vec<i32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(DecodeError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(e) => return Err(unreadable(path, e)),
        };
        if packet.track_id() != id {
            continue;
        }
        let buf = match decoder.decode(&packet) {
            Ok(b) => b,
            // A damaged frame is skipped, as players do.
            Err(DecodeError::DecodeError(_)) => continue,
            Err(e) => return Err(unreadable(path, e)),
        };
        let mut out = SampleBuffer::<i32>::new(buf.capacity() as u64, *buf.spec());
        out.copy_interleaved_ref(buf);
        let shift = 32 - bits;
        samples.extend(out.samples().iter().map(|s| s >> shift));
        if samples.len() > max {
            return invalid(format!("a clip is at most {MAX_SECONDS} s long"));
        }
    }
    if samples.len() / channels < flacenc::constant::MIN_BLOCK_SIZE {
        return invalid("the file holds no audio (or under 64 frames)");
    }
    Ok(Decoded { samples, channels, sample_rate, bits })
}

/// A block size near 4096 whose last block is either full or at least FLAC's 64-sample minimum,
/// so the file holds exactly the clip's frames (no padded tail to loop over).
fn block_size(frames: usize) -> usize {
    let min = flacenc::constant::MIN_BLOCK_SIZE;
    (min..=4096).rev().find(|b| frames % b == 0 || frames % b >= min).unwrap_or(4096)
}

fn encode_flac(audio: &Decoded, dest: &Path) -> Result<()> {
    use flacenc::component::{BitRepr, Stream};
    use flacenc::error::Verify;
    use flacenc::source::{Fill, FrameBuf};
    let fail = |e: String| LibraryError::new(ErrorCode::IoFailed, format!("cannot encode FLAC: {e}"));
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| fail(format!("{e:?}")))?;
    let ch = audio.channels;
    let frames = audio.samples.len() / ch;
    let block = block_size(frames);
    let mut stream = Stream::new(audio.sample_rate as usize, ch, audio.bits).map_err(|e| fail(format!("{e:?}")))?;
    let mut buf = FrameBuf::with_size(ch, block).map_err(|e| fail(format!("{e:?}")))?;
    for (n, chunk) in audio.samples.chunks(block * ch).enumerate() {
        if chunk.len() / ch != buf.size() {
            buf = FrameBuf::with_size(ch, chunk.len() / ch).map_err(|e| fail(format!("{e:?}")))?;
        }
        buf.fill_interleaved(chunk).map_err(|e| fail(format!("{e:?}")))?;
        let frame = flacenc::encode_fixed_size_frame(&config, &buf, n, stream.stream_info()).map_err(|e| fail(format!("{e:?}")))?;
        stream.add_frame(frame);
    }
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| fail(format!("{e:?}")))?;
    let mut bytes = sink.as_slice().to_vec();
    // A fixed-block-size stream: STREAMINFO's minimum block size excludes the shorter last block
    // (RFC 9639), as libFLAC writes it; flacenc counts it, which decoders read as variable.
    if bytes.len() < 10 || &bytes[0..4] != b"fLaC" || bytes[4] & 0x7f != 0 {
        return Err(fail("no STREAMINFO block".into()));
    }
    bytes[8..10].copy_from_slice(&(block as u16).to_be_bytes());
    let part = dest.with_extension("flac.part");
    let mut file = fs::File::create(&part)?;
    file.write_all(&bytes)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&part, dest)?;
    Ok(())
}

/// `bpm` and `beats` from whichever the caller gave, over the clip's length.
pub(crate) fn tempo(bpm: Option<f64>, beats: Option<f64>, seconds: f64) -> Result<(f64, f64)> {
    match (bpm, beats) {
        (Some(b), Some(n)) => Ok((b, n)),
        (Some(b), None) => Ok((b, ((b * seconds / 60.0) * 4.0).round() / 4.0)),
        (None, Some(n)) => Ok((n * 60.0 / seconds, n)),
        (None, None) => invalid("give bpm or beats (or the analysis tempo) for an imported clip"),
    }
}

fn import(lib: &Library, input: &ClipsImport) -> Result<Clip> {
    let path = Path::new(&input.path);
    if !path.is_absolute() {
        return invalid("path is absolute");
    }
    if !path.is_file() {
        return not_found(format!("no file {}", input.path));
    }
    if let Some(name) = &input.name {
        if name.is_empty() || name.chars().count() > 64 {
            return invalid("clip names are 1-64 characters");
        }
    }
    if input.bpm.is_none() && input.beats.is_none() {
        return invalid("give bpm or beats (or the analysis tempo) for an imported clip");
    }
    let audio = decode(path)?;
    let frames = (audio.samples.len() / audio.channels) as u64;
    let (bpm, beats) = tempo(input.bpm, input.beats, frames as f64 / f64::from(audio.sample_rate))?;
    check_musical(bpm, beats, 0.0)?;
    let uid = new_uid();
    let file = format!("{uid}.flac");
    let dest = lib.paths().clips.join(&file);
    encode_flac(&audio, &dest)?;
    let original = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let stem = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let name = input.name.clone().unwrap_or_else(|| clip_chars(if stem.is_empty() { "Clip" } else { &stem }, 64));
    let stored = lib.transaction(|tx| {
        tx.conn().execute(
            "INSERT INTO clips (uid, name, colour, file, format, sample_rate, channels, frames, bpm, beats, start_ms, beats_per_bar, origin, imported_name, gain_db, created_at)
             VALUES (?1, ?2, NULL, ?3, 'flac', ?4, ?5, ?6, ?7, ?8, 0, 4, 'imported', ?9, 0, ?10)",
            params![uid, name, file, audio.sample_rate, audio.channels as i64, frames as i64, bpm, beats, original, now_ms()],
        )?;
        tx.area(Area::Clips);
        load_clip(tx, &uid)
    });
    if stored.is_err() {
        // Nothing refers to the file: do not leave it in the store.
        let _ = fs::remove_file(&dest);
    }
    stored
}

impl Library {
    /// `clips_import`: decodes `path` (WAV, AIFF, FLAC, MP3; mono or stereo) and stores it as
    /// `clips/<uid>.flac`. `bpm` or `beats` is required; the other is derived from the length.
    /// Reported as a `clip_import` job. Not available inside a transaction.
    pub fn clips_import(&self, input: &ClipsImport) -> Result<Clip> {
        let ctl = jobs::begin(self, JobKind::ClipImport, &input.path, None)?;
        let result = import(self, input);
        match &result {
            Ok(_) => jobs::finish(self, &ctl, JobState::Done, None, None),
            Err(e) => jobs::finish(self, &ctl, JobState::Failed, None, Some(e.clone())),
        }
        result
    }
}
