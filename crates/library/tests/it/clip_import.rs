//! `clips_import`: generated WAV and AIFF files stored losslessly as FLAC, tempo derivation and
//! refusals.

use crate::support::*;
use mint_studio_library::*;
use std::path::Path;
use symphonia::core::audio::SampleBuffer;
use symphonia::core::io::MediaSourceStream;

fn tone(i: usize, rate: u32, freq: f64, amp: f64) -> f64 {
    (i as f64 * freq * std::f64::consts::TAU / rate as f64).sin() * amp
}

/// Every interleaved sample of a FLAC file, as the decoder gives them (i32 full scale).
fn decode_flac(path: &Path) -> (Vec<i32>, u32, usize) {
    let mss = MediaSourceStream::new(Box::new(std::fs::File::open(path).unwrap()), Default::default());
    let mut hint = symphonia::core::probe::Hint::new();
    hint.with_extension("flac");
    let mut format = symphonia::default::get_probe().format(&hint, mss, &Default::default(), &Default::default()).unwrap().format;
    let params = format.default_track().unwrap().codec_params.clone();
    let mut decoder = symphonia::default::get_codecs().make(&params, &Default::default()).unwrap();
    let mut out = Vec::new();
    while let Ok(packet) = format.next_packet() {
        let buf = decoder.decode(&packet).unwrap();
        let mut s = SampleBuffer::<i32>::new(buf.capacity() as u64, *buf.spec());
        s.copy_interleaved_ref(buf);
        out.extend_from_slice(s.samples());
    }
    (out, params.sample_rate.unwrap(), params.channels.unwrap().count())
}

#[test]
fn a_24_bit_wav_is_stored_losslessly_as_flac() {
    let t = open();
    let path = t.dir.path().join("Riser 24.wav");
    let spec = hound::WavSpec { channels: 2, sample_rate: 48_000, bits_per_sample: 24, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(&path, spec).unwrap();
    let mut original = Vec::new();
    for i in 0..96_000 {
        for ch in 0..2 {
            let s = tone(i, 48_000, 220.0 * (ch + 1) as f64, 4_000_000.0) as i32;
            original.push(s);
            w.write_sample(s).unwrap();
        }
    }
    w.finalize().unwrap();
    let (_sub, events) = record(&t.lib);
    let clip = t.lib.clips_import(&ClipsImport { path: path.to_string_lossy().into_owned(), name: None, bpm: Some(120.0), beats: None }).unwrap();
    assert_eq!((clip.name.as_str(), clip.format, clip.origin, clip.imported_name.as_deref()), ("Riser 24", ClipFormat::Flac, ClipOrigin::Imported, Some("Riser 24.wav")));
    assert_eq!((clip.sample_rate, clip.channels, clip.frames, clip.bpm, clip.beats), (48_000, 2, 96_000, Some(120.0), Some(4.0)));
    assert_eq!(clip.file, format!("{}.flac", clip.uid));
    assert_schema("library-clip", &clip);
    let stored = t.lib.clip_store().join(&clip.file);
    let (samples, rate, channels) = decode_flac(&stored);
    assert_eq!((rate, channels), (48_000, 2));
    let got: Vec<i32> = samples.iter().map(|s| s >> 8).collect();
    assert_eq!(got.len(), original.len());
    assert!(got == original, "first difference at {:?}", got.iter().zip(&original).position(|(a, b)| a != b));
    assert_eq!(t.lib.clips_list().unwrap().clips.len(), 1);
    let done = events.lock().unwrap().iter().any(|e| matches!(e, LibraryEvent::Job { kind: JobKind::ClipImport, state: JobState::Done, .. }));
    assert!(done);
}

/// A mono 16-bit AIFF: FORM/AIFF with COMM and SSND, big-endian samples.
fn aiff(path: &Path, rate: u32, samples: &[i16]) {
    let mut comm = Vec::new();
    comm.extend_from_slice(&1u16.to_be_bytes());
    comm.extend_from_slice(&(samples.len() as u32).to_be_bytes());
    comm.extend_from_slice(&16u16.to_be_bytes());
    // 80-bit extended sample rate.
    let exp = 31 - rate.leading_zeros();
    comm.extend_from_slice(&((16383 + exp) as u16).to_be_bytes());
    comm.extend_from_slice(&((u64::from(rate)) << (63 - exp)).to_be_bytes());
    let mut ssnd = vec![0u8; 8];
    for s in samples {
        ssnd.extend_from_slice(&s.to_be_bytes());
    }
    let chunk = |id: &[u8], body: &[u8]| [id, &(body.len() as u32).to_be_bytes(), body].concat();
    let form = [b"AIFF".as_slice(), &chunk(b"COMM", &comm), &chunk(b"SSND", &ssnd)].concat();
    std::fs::write(path, chunk(b"FORM", &form)).unwrap();
}

#[test]
fn an_aiff_with_beats_gets_its_tempo_from_the_length() {
    let t = open();
    let path = t.dir.path().join("vox.aif");
    let samples: Vec<i16> = (0..88_200).map(|i| tone(i, 44_100, 330.0, 9000.0) as i16).collect();
    aiff(&path, 44_100, &samples);
    let clip = t.lib.clips_import(&ClipsImport { path: path.to_string_lossy().into_owned(), name: Some("Vox".into()), bpm: None, beats: Some(4.0) }).unwrap();
    assert_eq!((clip.name.as_str(), clip.channels, clip.frames, clip.bpm, clip.beats), ("Vox", 1, 88_200, Some(120.0), Some(4.0)));
    let (decoded, _, _) = decode_flac(&t.lib.clip_store().join(&clip.file));
    let got: Vec<i16> = decoded.iter().map(|s| (s >> 16) as i16).collect();
    assert_eq!(got.len(), samples.len());
    assert!(got == samples, "first difference at {:?}", got.iter().zip(&samples).position(|(a, b)| a != b));
}

#[test]
fn unusable_files_and_inputs_are_refused_and_leave_nothing() {
    let t = open();
    let wav = t.dir.path().join("ok.wav");
    let spec = hound::WavSpec { channels: 1, sample_rate: 44_100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(&wav, spec).unwrap();
    for i in 0..44_100 {
        w.write_sample(tone(i, 44_100, 440.0, 5000.0) as i16).unwrap();
    }
    w.finalize().unwrap();
    let surround = t.dir.path().join("six.wav");
    let spec = hound::WavSpec { channels: 6, ..spec };
    let mut w = hound::WavWriter::create(&surround, spec).unwrap();
    for _ in 0..6000 {
        w.write_sample(0i16).unwrap();
    }
    w.finalize().unwrap();
    let garbage = t.dir.path().join("noise.wav");
    std::fs::write(&garbage, audio_bytes(1, 4096)).unwrap();
    let ogg = t.dir.path().join("loop.ogg");
    std::fs::write(&ogg, audio_bytes(2, 4096)).unwrap();
    let p = |path: &Path| path.to_string_lossy().into_owned();
    let cases = [
        (ClipsImport { path: p(&wav), name: None, bpm: None, beats: None }, ErrorCode::InvalidArgument),
        (ClipsImport { path: p(&wav), name: None, bpm: Some(500.0), beats: None }, ErrorCode::InvalidArgument),
        (ClipsImport { path: p(&wav), name: Some(String::new()), bpm: Some(120.0), beats: None }, ErrorCode::InvalidArgument),
        (ClipsImport { path: p(&surround), name: None, bpm: Some(120.0), beats: None }, ErrorCode::InvalidArgument),
        (ClipsImport { path: p(&garbage), name: None, bpm: Some(120.0), beats: None }, ErrorCode::InvalidArgument),
        (ClipsImport { path: p(&ogg), name: None, bpm: Some(120.0), beats: None }, ErrorCode::InvalidArgument),
        (ClipsImport { path: "relative.wav".into(), name: None, bpm: Some(120.0), beats: None }, ErrorCode::InvalidArgument),
        (ClipsImport { path: p(&t.dir.path().join("absent.wav")), name: None, bpm: Some(120.0), beats: None }, ErrorCode::NotFound),
    ];
    for (input, code) in cases {
        assert_eq!(t.lib.clips_import(&input).unwrap_err().code, code, "{input:?}");
    }
    assert!(t.lib.clips_list().unwrap().clips.is_empty());
    let files: Vec<_> = std::fs::read_dir(t.lib.clip_store()).unwrap().filter_map(|e| e.ok()).filter(|e| e.path().is_file()).collect();
    assert!(files.is_empty(), "{files:?}");
    // One second at 120 BPM is two beats.
    let clip = t.lib.clips_import(&ClipsImport { path: p(&wav), name: None, bpm: Some(120.0), beats: None }).unwrap();
    assert_eq!(clip.beats, Some(2.0));
}
