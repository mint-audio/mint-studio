//! Generated audio for the tests: drum patterns at known tempi, chord progressions in known keys, reference sines.
use std::f64::consts::TAU;
use std::fs;
use std::path::PathBuf;
use std::sync::Arc;

use jsonschema::{Resource, Validator};
use serde_json::Value;

use mint_studio_stems::audio::{DecodedTrack, PcmBuffer, Stereo};

pub const RATE: u32 = 44_100;

/// A deterministic noise source.
pub struct Noise(u32);

impl Noise {
    pub fn new(seed: u32) -> Self {
        Self(seed)
    }

    pub fn next(&mut self) -> f32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0
    }
}

pub fn silence(seconds: f64, rate: u32) -> Stereo {
    let n = (seconds * f64::from(rate)) as usize;
    [vec![0.0; n], vec![0.0; n]]
}

/// Adds a kick drum (a falling sine with a click) at `at` seconds.
pub fn kick(sound: &mut Stereo, rate: u32, at: f64, gain: f32) {
    let start = (at * f64::from(rate)).round() as usize;
    let length = (0.25 * f64::from(rate)) as usize;
    let mut phase = 0.0f64;
    for i in 0..length.min(sound[0].len().saturating_sub(start)) {
        let t = i as f64 / f64::from(rate);
        let hz = 50.0 + 120.0 * (-t * 30.0).exp();
        phase += TAU * hz / f64::from(rate);
        let value = (phase.sin() * (-t * 14.0).exp()) as f32 * gain;
        sound[0][start + i] += value;
        sound[1][start + i] += value;
    }
}

/// Adds a short noise burst (a closed hi-hat) at `at` seconds.
pub fn hat(sound: &mut Stereo, rate: u32, at: f64, gain: f32, noise: &mut Noise) {
    let start = (at * f64::from(rate)).round() as usize;
    let length = (0.04 * f64::from(rate)) as usize;
    let mut previous = 0.0f32;
    for i in 0..length.min(sound[0].len().saturating_sub(start)) {
        let t = i as f32 / rate as f32;
        let white = noise.next();
        // A first difference keeps it bright.
        let value = (white - previous) * 0.5 * (-t * 120.0).exp() * gain;
        previous = white;
        sound[0][start + i] += value;
        sound[1][start + i] += value;
    }
}

/// Adds a sustained note with a few harmonics between two times.
pub fn note(sound: &mut Stereo, rate: u32, hz: f64, from: f64, to: f64, gain: f32) {
    let (a, b) = ((from * f64::from(rate)) as usize, ((to * f64::from(rate)) as usize).min(sound[0].len()));
    let fade = (0.01 * f64::from(rate)) as usize;
    for i in a..b {
        let t = i as f64 / f64::from(rate);
        let edge = ((i - a).min(b - 1 - i) as f64 / fade as f64).min(1.0);
        let value: f64 = (1..=4).map(|h| (TAU * hz * f64::from(h) * t).sin() / f64::from(h * h)).sum();
        let value = (value * edge * 0.6) as f32 * gain;
        sound[0][i] += value;
        sound[1][i] += value;
    }
}

pub fn midi_hz(note: i32) -> f64 {
    440.0 * 2f64.powf(f64::from(note - 69) / 12.0)
}

/// Kicks on every beat from `first` seconds, louder on the first beat of each 4-beat bar, hats between beats.
/// Returns the sound and the true beat times.
pub fn drums(bpm: f64, seconds: f64, first: f64, rate: u32) -> (Stereo, Vec<f64>) {
    drums_in_bars(4, bpm, seconds, first, rate)
}

/// `drums` with bars of `bar` beats.
pub fn drums_in_bars(bar: usize, bpm: f64, seconds: f64, first: f64, rate: u32) -> (Stereo, Vec<f64>) {
    let mut sound = silence(seconds, rate);
    let mut noise = Noise::new(11);
    let period = 60.0 / bpm;
    let beats: Vec<f64> = (0..).map(|k| first + f64::from(k) * period).take_while(|t| *t < seconds - 0.3).collect();
    for (k, &at) in beats.iter().enumerate() {
        kick(&mut sound, rate, at, if k % bar == 0 { 0.9 } else { 0.6 });
        hat(&mut sound, rate, at + period / 2.0, 0.25, &mut noise);
    }
    (sound, beats)
}

/// A metronome: a 1.5 kHz click every beat from `first` seconds, louder on the first beat of each 4-beat bar.
/// Returns the sound and the true beat times.
pub fn clicks(bpm: f64, seconds: f64, first: f64, rate: u32) -> (Stereo, Vec<f64>) {
    let mut sound = silence(seconds, rate);
    let period = 60.0 / bpm;
    let beats: Vec<f64> = (0..).map(|k| first + f64::from(k) * period).take_while(|t| *t < seconds - 0.1).collect();
    let length = (0.02 * f64::from(rate)) as usize;
    for (k, &at) in beats.iter().enumerate() {
        let start = (at * f64::from(rate)).round() as usize;
        let gain = if k % 4 == 0 { 0.8 } else { 0.5 };
        for i in 0..length.min(sound[0].len() - start) {
            let t = i as f64 / f64::from(rate);
            let value = ((TAU * 1500.0 * t).sin() * (-t * 300.0).exp() * gain) as f32;
            sound[0][start + i] += value;
            sound[1][start + i] += value;
        }
    }
    (sound, beats)
}

pub const BLOCKS_BPM: f64 = 124.0;
pub const BLOCKS_FIRST: f64 = 0.5;

/// Three 16-bar blocks at 124 bpm from 0.5 s: quiet kicks, then loud kicks with hats and a held chord, then quiet kicks.
pub fn blocks(rate: u32) -> Stereo {
    let period = 60.0 / BLOCKS_BPM;
    let mut sound = silence(BLOCKS_FIRST + 192.0 * period + 1.0, rate);
    let mut noise = Noise::new(5);
    for k in 0..192 {
        let at = BLOCKS_FIRST + f64::from(k) * period;
        let loud = (64..128).contains(&k);
        let gain = match (loud, k % 4 == 0) {
            (true, true) => 0.9,
            (true, false) => 0.7,
            (false, true) => 0.35,
            (false, false) => 0.2,
        };
        kick(&mut sound, rate, at, gain);
        if loud {
            hat(&mut sound, rate, at + period / 2.0, 0.4, &mut noise);
            hat(&mut sound, rate, at + period / 4.0, 0.15, &mut noise);
            if k % 4 == 0 {
                for n in [33, 45, 52, 57] {
                    note(&mut sound, rate, midi_hz(n), at, at + 4.0 * period, 0.5);
                }
            }
        }
    }
    sound
}

/// Block chords (root in the bass, triad above), `seconds_each` per chord, repeated to fill `seconds`.
/// Chords are MIDI note lists.
pub fn progression(chords: &[&[i32]], seconds_each: f64, seconds: f64, rate: u32) -> Stereo {
    let mut sound = silence(seconds, rate);
    let mut at = 0.0;
    let mut i = 0;
    while at + seconds_each <= seconds {
        for &n in chords[i % chords.len()] {
            note(&mut sound, rate, midi_hz(n), at, at + seconds_each, 0.12);
        }
        at += seconds_each;
        i += 1;
    }
    sound
}

/// A stereo sine with a peak of `peak_db` dBFS on each channel.
pub fn sine(hz: f64, peak_db: f64, seconds: f64, rate: u32) -> Stereo {
    let amplitude = 10f64.powf(peak_db / 20.0);
    let one: Vec<f32> = (0..(seconds * f64::from(rate)) as usize).map(|i| (amplitude * (TAU * hz * i as f64 / f64::from(rate)).sin()) as f32).collect();
    [one.clone(), one]
}

pub fn decoded(channels: Stereo, sample_rate: u32) -> Arc<DecodedTrack> {
    let pcm = PcmBuffer { sample_rate, channels };
    let track_hash = pcm.content_hash();
    Arc::new(DecodedTrack { pcm, track_hash })
}

pub fn add(into: &mut Stereo, other: &Stereo) {
    for (a, b) in into.iter_mut().zip(other) {
        for (x, y) in a.iter_mut().zip(b) {
            *x += y;
        }
    }
}

/// Writes 32-bit float stereo WAV.
pub fn write_wav(path: &std::path::Path, sound: &Stereo, rate: u32) {
    let spec = hound::WavSpec { channels: 2, sample_rate: rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for (l, r) in sound[0].iter().zip(&sound[1]) {
        writer.write_sample(*l).unwrap();
        writer.write_sample(*r).unwrap();
    }
    writer.finalize().unwrap();
}

/// Writes 16-bit WAV with one file channel per slice (one for mono).
pub fn write_wav16(path: &std::path::Path, channels: &[&[f32]], rate: u32) {
    let spec = hound::WavSpec { channels: channels.len() as u16, sample_rate: rate, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut writer = hound::WavWriter::create(path, spec).unwrap();
    for i in 0..channels[0].len() {
        for channel in channels {
            writer.write_sample((channel[i].clamp(-1.0, 1.0) * f32::from(i16::MAX)).round() as i16).unwrap();
        }
    }
    writer.finalize().unwrap();
}

pub fn schemas() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas")
}

pub fn schema(name: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(schemas().join(format!("{name}.schema.json"))).unwrap()).unwrap()
}

/// A validator of `schemas/<name>.schema.json`, with the schemas it refers to.
pub fn validator(name: &str) -> Validator {
    let mut options = jsonschema::options();
    for shared in ["engine-cache-ref", "analysis-result"] {
        options = options.with_resource(format!("https://mint-studio.dev/schemas/{shared}.schema.json"), Resource::from_contents(schema(shared)).unwrap());
    }
    options.build(&schema(name)).unwrap()
}

/// A stand-in for the beats network that knows the answer: a track of `duration` seconds at 44.1 kHz is fed to it in
/// the chunks of the reference inference, in order, and it marks the frames nearest `beats` (and `downbeats`) with a high
/// logit. It checks it is given log-mel rows of the right width, and can be slowed down to make jobs last.
pub struct OracleNet {
    pub beats: Vec<f64>,
    pub downbeats: Vec<f64>,
    pub delay: std::time::Duration,
    pub calls: std::sync::atomic::AtomicUsize,
    /// Where each chunk starts, in track frames.
    starts: Vec<isize>,
}

impl OracleNet {
    pub fn new(beats: Vec<f64>, downbeats: Vec<f64>, duration: f64, delay: std::time::Duration) -> Self {
        use mint_studio_analysis::beatnet::{BORDER, CHUNK};
        let samples = (duration * f64::from(RATE)) as usize / 2;
        let frames = (1 + samples / 441) as isize;
        let (chunk, border) = (CHUNK as isize, BORDER as isize);
        let mut starts: Vec<isize> = (0..).map(|k| k * (chunk - 2 * border) - border).take_while(|s| *s < frames - border).collect();
        if frames > chunk - 2 * border {
            *starts.last_mut().unwrap() = frames - (chunk - border);
        }
        Self { beats, downbeats, delay, calls: Default::default(), starts }
    }

    /// Never finds a beat.
    pub fn deaf(delay: std::time::Duration) -> Self {
        Self::new(Vec::new(), Vec::new(), 1.0, delay)
    }
}

impl mint_studio_analysis::beatnet::BeatNet for OracleNet {
    fn run(&self, spect: &[f32], frames: usize) -> Result<mint_studio_analysis::beatnet::Activations, String> {
        use mint_studio_analysis::beatnet::{Activations, CHUNK, FPS, MELS};
        assert_eq!(spect.len(), frames * MELS);
        assert!(frames <= CHUNK);
        assert!(spect.iter().all(|v| v.is_finite() && *v >= 0.0));
        std::thread::sleep(self.delay);
        let call = self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let start = self.starts[call % self.starts.len()];
        let mark = |times: &[f64]| -> Vec<f32> {
            (0..frames)
                .map(|j| {
                    let at = (start + j as isize) as f64 / FPS;
                    if times.iter().any(|t| (t - at).abs() < 0.5 / FPS) {
                        5.0
                    } else {
                        -5.0
                    }
                })
                .collect()
        };
        Ok(Activations { beat: mark(&self.beats), downbeat: mark(&self.downbeats) })
    }
}

/// A model set whose beats network is `net`, opened by a counted opener.
pub fn oracle_models(net: Arc<OracleNet>, opened: Arc<std::sync::atomic::AtomicUsize>) -> mint_studio_analysis::ModelSet {
    let model = mint_studio_analysis::types::ModelRef { id: "beat-this-small0".into(), sha256: "07".repeat(32) };
    mint_studio_analysis::ModelSet {
        beats: Some(mint_studio_analysis::Model::new(model, move || {
            opened.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(net.clone() as Arc<dyn mint_studio_analysis::beatnet::BeatNet>)
        })),
    }
}

/// A generated house loop: a kick on every beat from 0 s, a 7 kHz hi-hat on every offbeat, a sine chord a bar (each a
/// MIDI note list, the root in the bass) and a melody note retriggered every eighth note (`scale` in turn).
pub fn song(bpm: f64, chords: &[&[i32]], scale: &[i32], seconds: f64, rate: u32) -> Stereo {
    let mut sound = silence(seconds, rate);
    let (beat, rate_f) = (60.0 / bpm, f64::from(rate));
    let bar = 4.0 * beat;
    for i in 0..sound[0].len() {
        let t = i as f64 / rate_f;
        let tb = t % beat;
        let kick = if tb < 0.15 { 0.7 * (-tb * 25.0).exp() * (TAU * (50.0 + 100.0 * (-tb * 40.0).exp()) * tb).sin() } else { 0.0 };
        let th = (t + beat / 2.0) % beat;
        let hat = if th < 0.03 { 0.15 * (-th * 150.0).exp() * (TAU * 7000.0 * t).sin() } else { 0.0 };
        let chord = chords[(t / bar) as usize % chords.len()];
        let tone = chord.iter().map(|&n| (TAU * midi_hz(n) * t).sin()).sum::<f64>() / chord.len() as f64 * 0.22;
        let melody = scale[(t / (beat / 2.0)) as usize % scale.len()];
        let melody = 0.15 * (-(t % (beat / 2.0)) * 6.0).exp() * (TAU * midi_hz(melody) * t).sin();
        let value = (kick + hat + tone + melody).clamp(-1.0, 1.0) as f32;
        sound[0][i] = value;
        sound[1][i] = value;
    }
    sound
}
