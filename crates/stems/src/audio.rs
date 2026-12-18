//! Decoding (symphonia), resampling, hashing and encoding of PCM.
use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Arc;

use rubato::{FftFixedIn, Resampler};
use sha2::{Digest, Sha256};
use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::DecoderOptions;
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::error::SplitError;
use crate::registry::hex;
use crate::types::{AudioFormat, ErrorCode};

pub type Stereo = [Vec<f32>; 2];

/// Decoded stereo PCM.
#[derive(Debug, Clone)]
pub struct PcmBuffer {
    pub sample_rate: u32,
    pub channels: Stereo,
}

impl PcmBuffer {
    pub fn frames(&self) -> usize {
        self.channels[0].len()
    }

    pub fn duration_seconds(&self) -> f64 {
        self.frames() as f64 / f64::from(self.sample_rate)
    }

    /// SHA-256 of the interleaved little-endian f32 samples; the cache `track_hash`.
    pub fn content_hash(&self) -> String {
        let mut hasher = Sha256::new();
        let mut block = Vec::with_capacity(8 * 4096);
        for start in (0..self.frames()).step_by(4096) {
            block.clear();
            for i in start..(start + 4096).min(self.frames()) {
                block.extend_from_slice(&self.channels[0][i].to_le_bytes());
                block.extend_from_slice(&self.channels[1][i].to_le_bytes());
            }
            hasher.update(&block);
        }
        hex(&hasher.finalize())
    }
}

/// A track decoded and hashed once, shared by the split and other consumers (analysis) without decoding again.
#[derive(Debug)]
pub struct DecodedTrack {
    /// Stereo f32 at the file's own rate.
    pub pcm: PcmBuffer,
    /// [`PcmBuffer::content_hash`] of `pcm`: the stem cache's `track_hash`.
    pub track_hash: String,
}

/// Decodes and hashes a file once. Every crate decodes through this so the `track_hash` is identical everywhere.
pub fn decode_track(path: &Path) -> Result<Arc<DecodedTrack>, SplitError> {
    let pcm = decode_file(path)?;
    let track_hash = pcm.content_hash();
    Ok(Arc::new(DecodedTrack { pcm, track_hash }))
}

fn decode_failed(message: impl std::fmt::Display) -> SplitError {
    SplitError::new(ErrorCode::DecodeFailed, message.to_string())
}

/// Decodes any container/codec symphonia supports to stereo f32 at the file's own rate (mono is duplicated, extra channels dropped).
pub fn decode_file(path: &Path) -> Result<PcmBuffer, SplitError> {
    let file = File::open(path).map_err(|e| decode_failed(format!("{}: {e}", path.display())))?;
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let stream = MediaSourceStream::new(Box::new(file), Default::default());
    let probed = symphonia::default::get_probe()
        .format(&hint, stream, &FormatOptions::default(), &MetadataOptions::default())
        .map_err(|e| decode_failed(format!("{}: {e}", path.display())))?;
    let mut format = probed.format;
    let track = format.default_track().ok_or_else(|| decode_failed("no audio track"))?;
    let track_id = track.id;
    let mut decoder = symphonia::default::get_codecs().make(&track.codec_params, &DecoderOptions::default()).map_err(decode_failed)?;

    let mut sample_rate = track.codec_params.sample_rate;
    let declared_frames = track.codec_params.n_frames;
    let mut channels: Stereo = [Vec::new(), Vec::new()];
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(SymphoniaError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymphoniaError::ResetRequired) => break,
            Err(e) => return Err(decode_failed(e)),
        };
        if packet.track_id() != track_id {
            continue;
        }
        let decoded = match decoder.decode(&packet) {
            Ok(decoded) => decoded,
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(e) => return Err(decode_failed(e)),
        };
        let spec = *decoded.spec();
        sample_rate = Some(spec.rate);
        let count = spec.channels.count();
        let mut samples = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
        samples.copy_interleaved_ref(decoded);
        for frame in samples.samples().chunks_exact(count) {
            channels[0].push(frame[0]);
            channels[1].push(frame[if count > 1 { 1 } else { 0 }]);
        }
    }
    // Some decoders return the final block padded to full size; the container's declared length is authoritative.
    if let Some(frames) = declared_frames.and_then(|n| usize::try_from(n).ok()) {
        channels.iter_mut().for_each(|c| c.truncate(frames));
    }
    let sample_rate = sample_rate.ok_or_else(|| decode_failed("unknown sample rate"))?;
    if channels[0].is_empty() {
        return Err(decode_failed("no audio decoded"));
    }
    Ok(PcmBuffer { sample_rate, channels })
}

pub fn resample(input: &PcmBuffer, to: u32) -> Result<PcmBuffer, SplitError> {
    if input.sample_rate == to {
        return Ok(input.clone());
    }
    let fail = |e: &dyn std::fmt::Display| SplitError::new(ErrorCode::DecodeFailed, format!("resample: {e}"));
    let mut resampler = FftFixedIn::<f32>::new(input.sample_rate as usize, to as usize, 4096, 2, 2).map_err(|e| fail(&e))?;
    let delay = resampler.output_delay();
    let wanted = (input.frames() as u64 * u64::from(to) / u64::from(input.sample_rate)) as usize;
    let mut out: Stereo = [Vec::with_capacity(wanted + delay), Vec::with_capacity(wanted + delay)];
    let mut position = 0;
    while input.frames() - position >= resampler.input_frames_next() {
        let end = position + resampler.input_frames_next();
        let block = resampler.process(&[&input.channels[0][position..end], &input.channels[1][position..end]], None).map_err(|e| fail(&e))?;
        out[0].extend_from_slice(&block[0]);
        out[1].extend_from_slice(&block[1]);
        position = end;
    }
    // rubato rejects an empty partial block, which a frame count divisible by the chunk size leaves.
    if position < input.frames() {
        let tail = resampler.process_partial(Some(&[&input.channels[0][position..], &input.channels[1][position..]]), None).map_err(|e| fail(&e))?;
        out[0].extend_from_slice(&tail[0]);
        out[1].extend_from_slice(&tail[1]);
    }
    let flush = resampler.process_partial(None::<&[&[f32]]>, None).map_err(|e| fail(&e))?;
    out[0].extend_from_slice(&flush[0]);
    out[1].extend_from_slice(&flush[1]);
    for channel in &mut out {
        channel.drain(..delay.min(channel.len()));
        channel.resize(wanted, 0.0);
    }
    Ok(PcmBuffer { sample_rate: to, channels: out })
}

fn to_i16(sample: f32) -> i32 {
    (sample.clamp(-1.0, 1.0) * 32767.0).round() as i32
}

/// Writes 16-bit stereo.
pub fn write_stereo(path: &Path, audio: &Stereo, sample_rate: u32, format: AudioFormat) -> Result<(), SplitError> {
    let io = |e: &dyn std::fmt::Display| SplitError::cache_io(&path.display().to_string(), e);
    match format {
        AudioFormat::Wav => {
            let spec = hound::WavSpec { channels: 2, sample_rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
            let mut writer = hound::WavWriter::create(path, spec).map_err(|e| io(&e))?;
            for i in 0..audio[0].len() {
                writer.write_sample(to_i16(audio[0][i]) as i16).map_err(|e| io(&e))?;
                writer.write_sample(to_i16(audio[1][i]) as i16).map_err(|e| io(&e))?;
            }
            writer.finalize().map_err(|e| io(&e))
        }
        AudioFormat::Flac => {
            let bytes = encode_flac(audio, sample_rate).map_err(|e| io(&e))?;
            let mut file = File::create(path).map_err(|e| io(&e))?;
            file.write_all(&bytes).map_err(|e| io(&e))?;
            file.sync_all().map_err(|e| io(&e))
        }
    }
}

/// The largest block size up to 4096 whose last block is full or at least FLAC's minimum (64 frames), so the
/// stream holds exactly `frames` frames and every block but the last has the same size.
fn flac_block_size(frames: usize) -> usize {
    let min = flacenc::constant::MIN_BLOCK_SIZE;
    (min..=4096).rev().find(|b| frames % b == 0 || frames % b >= min).unwrap_or(4096)
}

/// 16-bit stereo FLAC holding exactly the given frames: no padded last block, STREAMINFO as libFLAC writes it.
fn encode_flac(audio: &Stereo, sample_rate: u32) -> Result<Vec<u8>, String> {
    use flacenc::component::{BitRepr, Stream};
    use flacenc::error::Verify;
    use flacenc::source::{Context, Fill, FrameBuf};
    let frames = audio[0].len();
    if frames < flacenc::constant::MIN_BLOCK_SIZE {
        return Err(format!("FLAC needs at least {} frames, got {frames}", flacenc::constant::MIN_BLOCK_SIZE));
    }
    let interleaved: Vec<i32> = (0..frames).flat_map(|i| [to_i16(audio[0][i]), to_i16(audio[1][i])]).collect();
    let config = flacenc::config::Encoder::default().into_verified().map_err(|e| format!("{e:?}"))?;
    let block = flac_block_size(frames);
    let mut stream = Stream::new(sample_rate as usize, 2, 16).map_err(|e| format!("{e:?}"))?;
    let mut buf = FrameBuf::with_size(2, block.min(frames)).map_err(|e| format!("{e:?}"))?;
    for (n, chunk) in interleaved.chunks(block * 2).enumerate() {
        if chunk.len() / 2 != buf.size() {
            buf = FrameBuf::with_size(2, chunk.len() / 2).map_err(|e| format!("{e:?}"))?;
        }
        buf.fill_interleaved(chunk).map_err(|e| format!("{e:?}"))?;
        let frame = flacenc::encode_fixed_size_frame(&config, &buf, n, stream.stream_info()).map_err(|e| format!("{e:?}"))?;
        stream.add_frame(frame);
    }
    // One context over the whole signal, so the MD5 covers exactly the written samples.
    let mut whole = Context::new(16, 2, frames);
    whole.fill_interleaved(&interleaved).map_err(|e| format!("{e:?}"))?;
    let mut sink = flacenc::bitsink::ByteSink::new();
    stream.write(&mut sink).map_err(|e| format!("{e:?}"))?;
    let mut bytes = sink.as_slice().to_vec();
    if bytes.len() < 42 || &bytes[0..4] != b"fLaC" || bytes[4] & 0x7f != 0 {
        return Err("no STREAMINFO block".into());
    }
    // STREAMINFO (bytes 8..42): in a fixed-block-size stream the minimum block size excludes the shorter last
    // block (RFC 9639); flacenc counts it, and decoders then refuse the stream or read it as variable-size.
    let max = [bytes[10], bytes[11]];
    bytes[8..10].copy_from_slice(&max);
    bytes[26..42].copy_from_slice(&whole.md5_digest());
    Ok(bytes)
}
