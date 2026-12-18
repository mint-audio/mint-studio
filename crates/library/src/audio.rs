//! Reading format facts from file headers (no decoding): clip-store files, and the codec and
//! sample rate "Export for club" checks against what CDJs play.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AudioInfo {
    pub sample_rate: u32,
    pub channels: u8,
    pub frames: u64,
}

/// Sample rate, channels and length of a WAV or FLAC file, from its header.
pub(crate) fn probe(path: &Path) -> Option<AudioInfo> {
    let ext = path.extension()?.to_string_lossy().to_ascii_lowercase();
    match ext.as_str() {
        "wav" => {
            let reader = hound::WavReader::open(path).ok()?;
            let spec = reader.spec();
            Some(AudioInfo { sample_rate: spec.sample_rate, channels: u8::try_from(spec.channels).ok()?, frames: u64::from(reader.duration()) })
        }
        "flac" => flac_streaminfo(path),
        _ => None,
    }
}

/// FLAC: `fLaC`, then the STREAMINFO metadata block (always first).
fn flac_streaminfo(path: &Path) -> Option<AudioInfo> {
    let mut head = [0u8; 4 + 4 + 34];
    File::open(path).ok()?.read_exact(&mut head).ok()?;
    if &head[0..4] != b"fLaC" || head[4] & 0x7f != 0 {
        return None;
    }
    let info = &head[8..];
    // Bytes 10..18: 20 bits sample rate, 3 bits channels-1, 5 bits bps-1, 36 bits total samples.
    let packed = u64::from_be_bytes(info[10..18].try_into().ok()?);
    let sample_rate = (packed >> 44) as u32;
    let channels = (((packed >> 41) & 0x7) + 1) as u8;
    let frames = packed & 0xF_FFFF_FFFF;
    (sample_rate > 0).then_some(AudioInfo { sample_rate, channels, frames })
}

/// The codec of a music file, as far as players care.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Codec {
    Mp3,
    Aac,
    Alac,
    Wav,
    Aiff,
    Flac,
    /// OGG, Opus, WMA, APE, WavPack, DSD and anything unknown.
    Other,
}

/// The codec (by extension; MP4 files by their sample entry) and the sample rate when the header
/// gives it.
pub(crate) fn music_facts(path: &Path) -> (Codec, Option<u32>) {
    let ext = path.extension().map(|e| e.to_string_lossy().to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "mp3" => (Codec::Mp3, mp3_rate(path)),
        "wav" => (Codec::Wav, wav_rate(path)),
        "aif" | "aiff" | "aifc" => (Codec::Aiff, aiff_rate(path)),
        "flac" => (Codec::Flac, flac_streaminfo(path).map(|i| i.sample_rate)),
        "aac" => (Codec::Aac, adts_rate(path)),
        "m4a" | "mp4" | "m4p" | "alac" => match mp4_audio_entry(path) {
            Some((codec, rate)) => (codec, Some(rate)),
            None => (Codec::Aac, None),
        },
        _ => (Codec::Other, None),
    }
}

fn read_head(path: &Path, n: usize) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(n);
    File::open(path).ok()?.take(n as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

/// The first MPEG audio frame header after any ID3v2 tag.
fn mp3_rate(path: &Path) -> Option<u32> {
    let mut f = File::open(path).ok()?;
    let mut id3 = [0u8; 10];
    f.read_exact(&mut id3).ok()?;
    let skip = if &id3[0..3] == b"ID3" {
        let size = id3[6..10].iter().fold(0u64, |acc, b| (acc << 7) | u64::from(b & 0x7f));
        10 + size + if id3[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    };
    f.seek(SeekFrom::Start(skip)).ok()?;
    let mut buf = Vec::new();
    f.take(64 << 10).read_to_end(&mut buf).ok()?;
    buf.windows(4).find_map(|h| {
        if h[0] != 0xff || h[1] & 0xe0 != 0xe0 || (h[1] >> 1) & 3 == 0 || h[2] >> 4 == 0xf || h[2] >> 4 == 0 {
            return None;
        }
        let rates: [u32; 3] = match (h[1] >> 3) & 3 {
            3 => [44100, 48000, 32000],
            2 => [22050, 24000, 16000],
            0 => [11025, 12000, 8000],
            _ => return None,
        };
        rates.get(usize::from((h[2] >> 2) & 3)).copied()
    })
}

/// RIFF/WAVE: the `fmt ` chunk.
fn wav_rate(path: &Path) -> Option<u32> {
    let head = read_head(path, 1 << 16)?;
    if head.get(0..4)? != b"RIFF" || head.get(8..12)? != b"WAVE" {
        return None;
    }
    let mut at = 12;
    while at + 8 <= head.len() {
        let size = u32::from_le_bytes(head[at + 4..at + 8].try_into().ok()?) as usize;
        if &head[at..at + 4] == b"fmt " {
            return Some(u32::from_le_bytes(head.get(at + 12..at + 16)?.try_into().ok()?));
        }
        at += 8 + size + (size & 1);
    }
    None
}

/// AIFF/AIFC: the `COMM` chunk's 80-bit extended sample rate.
fn aiff_rate(path: &Path) -> Option<u32> {
    let head = read_head(path, 1 << 16)?;
    if head.get(0..4)? != b"FORM" || !matches!(head.get(8..12)?, b"AIFF" | b"AIFC") {
        return None;
    }
    let mut at = 12;
    while at + 8 <= head.len() {
        let size = u32::from_be_bytes(head[at + 4..at + 8].try_into().ok()?) as usize;
        if &head[at..at + 4] == b"COMM" {
            let ext = head.get(at + 16..at + 26)?;
            let exponent = (i32::from(ext[0] & 0x7f) << 8 | i32::from(ext[1])) - 16383;
            let mantissa = u64::from_be_bytes(ext[2..10].try_into().ok()?);
            return (0..=63).contains(&exponent).then(|| (mantissa >> (63 - exponent)) as u32);
        }
        at += 8 + size + (size & 1);
    }
    None
}

/// ADTS (raw `.aac`): the first frame header.
fn adts_rate(path: &Path) -> Option<u32> {
    const RATES: [u32; 13] = [96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350];
    let head = read_head(path, 1 << 16)?;
    head.windows(3).find(|h| h[0] == 0xff && h[1] & 0xf6 == 0xf0).and_then(|h| RATES.get(usize::from((h[2] >> 2) & 0xf)).copied())
}

/// MP4: the first audio sample entry under `moov/trak/mdia/minf/stbl/stsd` (`mp4a` or `alac`).
fn mp4_audio_entry(path: &Path) -> Option<(Codec, u32)> {
    let mut f = File::open(path).ok()?;
    let len = f.metadata().ok()?.len();
    let mut at = 0u64;
    // Find `moov` among the top-level boxes.
    let moov = loop {
        if at + 8 > len {
            return None;
        }
        f.seek(SeekFrom::Start(at)).ok()?;
        let mut h = [0u8; 16];
        f.read_exact(&mut h[..8]).ok()?;
        let mut size = u64::from(u32::from_be_bytes(h[0..4].try_into().ok()?));
        let mut header = 8;
        if size == 1 {
            f.read_exact(&mut h[8..16]).ok()?;
            size = u64::from_be_bytes(h[8..16].try_into().ok()?);
            header = 16;
        } else if size == 0 {
            size = len - at;
        }
        if size < header {
            return None;
        }
        if &h[4..8] == b"moov" {
            if size - header > 64 << 20 {
                return None;
            }
            let mut body = vec![0u8; (size - header) as usize];
            f.read_exact(&mut body).ok()?;
            break body;
        }
        at += size;
    };
    fn child<'a>(data: &'a [u8], name: &[u8]) -> Vec<&'a [u8]> {
        let mut out = Vec::new();
        let mut at = 0;
        while at + 8 <= data.len() {
            let size = u32::from_be_bytes([data[at], data[at + 1], data[at + 2], data[at + 3]]) as usize;
            if size < 8 || at + size > data.len() {
                break;
            }
            if &data[at + 4..at + 8] == name {
                out.push(&data[at + 8..at + size]);
            }
            at += size;
        }
        out
    }
    for trak in child(&moov, b"trak") {
        for mdia in child(trak, b"mdia") {
            for minf in child(mdia, b"minf") {
                for stbl in child(minf, b"stbl") {
                    for stsd in child(stbl, b"stsd") {
                        // version/flags, entry count, then sample entries.
                        let entry = stsd.get(8..)?;
                        let kind = entry.get(4..8)?;
                        let codec = match kind {
                            b"mp4a" => Codec::Aac,
                            b"alac" => Codec::Alac,
                            _ => continue,
                        };
                        // The entry's 16.16 rate cannot hold rates above 65535 Hz; ALAC's own
                        // config box (`alac` inside the entry) carries the real one.
                        let mut rate = u32::from_be_bytes(entry.get(32..36)?.try_into().ok()?) >> 16;
                        if codec == Codec::Alac {
                            let inner = entry.get(36..entry.len().min(u32::from_be_bytes(entry.get(0..4)?.try_into().ok()?) as usize))?;
                            // Version and flags, then ALACSpecificConfig with the rate at 20.
                            if let Some(r) = child(inner, b"alac").first().and_then(|c| c.get(24..28)).and_then(|b| b.try_into().ok()) {
                                rate = u32::from_be_bytes(r);
                            }
                        }
                        return Some((codec, rate));
                    }
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_wav_and_flac_headers() {
        let dir = tempfile::tempdir().unwrap();
        let wav = dir.path().join("a.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for i in 0..1000 {
            let s = ((i as f32 * 0.05).sin() * 8000.0) as i16;
            w.write_sample(s).unwrap();
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
        assert_eq!(probe(&wav), Some(AudioInfo { sample_rate: 44100, channels: 2, frames: 1000 }));

        // A hand-built STREAMINFO: 48 kHz, 1 channel, 16 bit, 96 000 samples.
        let mut flac = b"fLaC".to_vec();
        flac.extend_from_slice(&[0x80, 0, 0, 34]);
        let mut info = [0u8; 34];
        let packed: u64 = (48000u64 << 44) | (0u64 << 41) | (15u64 << 36) | 96000;
        info[10..18].copy_from_slice(&packed.to_be_bytes());
        flac.extend_from_slice(&info);
        let path = dir.path().join("b.flac");
        std::fs::write(&path, flac).unwrap();
        assert_eq!(probe(&path), Some(AudioInfo { sample_rate: 48000, channels: 1, frames: 96000 }));
    }

    fn bx(name: &[u8], body: &[u8]) -> Vec<u8> {
        let mut out = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        out.extend_from_slice(name);
        out.extend_from_slice(body);
        out
    }

    #[test]
    fn reads_codec_and_rate_of_every_cdj_format() {
        let dir = tempfile::tempdir().unwrap();
        let write = |name: &str, bytes: Vec<u8>| {
            let p = dir.path().join(name);
            std::fs::write(&p, bytes).unwrap();
            p
        };
        // MP3 behind an ID3v2 tag: MPEG-1, sample-rate index 1 = 48 kHz.
        let mut mp3 = b"ID3\x03\x00\x00\x00\x00\x00\x0a".to_vec();
        mp3.extend_from_slice(&[0u8; 10]);
        mp3.extend_from_slice(&[0xff, 0xfb, 0x94, 0x00]);
        mp3.extend_from_slice(&[0u8; 400]);
        assert_eq!(music_facts(&write("a.mp3", mp3)), (Codec::Mp3, Some(48000)));
        // WAV via hound at 96 kHz.
        let wav = dir.path().join("b.wav");
        let spec = hound::WavSpec { channels: 2, sample_rate: 96000, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
        let mut w = hound::WavWriter::create(&wav, spec).unwrap();
        for i in 0..200 {
            w.write_sample(i * 1000).unwrap();
        }
        w.finalize().unwrap();
        assert_eq!(music_facts(&wav), (Codec::Wav, Some(96000)));
        // AIFF: COMM with 44100 as an 80-bit extended float (0x400E AC44 0000 0000 0000).
        let mut comm = vec![0, 2, 0, 0, 0x10, 0, 0, 16];
        comm.extend_from_slice(&[0x40, 0x0e, 0xac, 0x44, 0, 0, 0, 0, 0, 0]);
        // IFF chunks: id, then big-endian size.
        let iff = |id: &[u8], body: &[u8]| [id, &(body.len() as u32).to_be_bytes(), body].concat();
        let form = [b"AIFF".as_slice(), &iff(b"COMM", &comm)].concat();
        assert_eq!(music_facts(&write("c.aiff", iff(b"FORM", &form))), (Codec::Aiff, Some(44100)));
        // M4A with an ALAC sample entry at 88.2 kHz, and one with AAC at 44.1 kHz.
        let m4a = |kind: &[u8], rate: u32| {
            // Sample entry body: reserved, data reference, reserved, channels, size, the 16.16
            // rate (0 when it does not fit), then for ALAC its config box.
            let mut entry = vec![0u8; 24];
            entry.extend_from_slice(&(if rate > 0xffff { 0 } else { rate << 16 }).to_be_bytes());
            if kind == b"alac" {
                let mut config = vec![0u8; 28];
                config[24..28].copy_from_slice(&rate.to_be_bytes());
                entry.extend(bx(b"alac", &config));
            }
            let mut stsd = vec![0, 0, 0, 0, 0, 0, 0, 1];
            stsd.extend(bx(kind, &entry));
            let tree = bx(b"trak", &bx(b"mdia", &bx(b"minf", &bx(b"stbl", &bx(b"stsd", &stsd)))));
            let mut file = bx(b"ftyp", b"M4A \0\0\0\0");
            file.extend(bx(b"mdat", &[0u8; 64]));
            file.extend(bx(b"moov", &tree));
            file
        };
        assert_eq!(music_facts(&write("d.m4a", m4a(b"alac", 88200))), (Codec::Alac, Some(88200)));
        assert_eq!(music_facts(&write("e.m4a", m4a(b"mp4a", 44100))), (Codec::Aac, Some(44100)));
        // ADTS: sampling index 3 = 48 kHz.
        assert_eq!(music_facts(&write("f.aac", vec![0xff, 0xf1, 0x4c, 0x80, 0, 0])), (Codec::Aac, Some(48000)));
        assert_eq!(music_facts(&write("g.ogg", vec![0; 16])), (Codec::Other, None));
    }
}
