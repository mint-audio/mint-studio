// Origin: ~/mint/services/mix-rs/src/stretch.rs (see PORTING.md). Changed: the FFI is wrapped in the public `Stretcher`
// (streaming use by the engine) and `play` uses it; `Stretcher::set_transpose` and `mint_stretch_transpose` are new.
//! Plays a song along a path of positions: `at(i)` is where in the song output sample `i` comes from.
use crate::audio::{Stereo, RATE};
use std::ffi::c_void;

extern "C" {
    fn mint_stretch_new(rate: f32) -> *mut c_void;
    fn mint_stretch_free(s: *mut c_void);
    fn mint_stretch_pitch(s: *mut c_void, semitones: f32, voice: i32);
    fn mint_stretch_transpose(s: *mut c_void, factor: f32, tonality: f32);
    fn mint_stretch_lead(s: *mut c_void, speed: f32) -> i32;
    fn mint_stretch_start(s: *mut c_void, left: *const f32, right: *const f32, length: i32);
    fn mint_stretch_run(s: *mut c_void, left: *const f32, right: *const f32, length: i32, out_left: *mut f32, out_right: *mut f32, out_length: i32);
}

/// One stereo time-stretcher. It is fed the input it asks for, as many samples as the playing speed needs.
pub struct Stretcher(*mut c_void);

// SAFETY: the C++ object has no thread affinity and is only touched through `&mut self`.
unsafe impl Send for Stretcher {}

impl Drop for Stretcher {
    fn drop(&mut self) {
        // SAFETY: made by `mint_stretch_new` and freed once.
        unsafe { mint_stretch_free(self.0) }
    }
}

impl Stretcher {
    pub fn new(rate: f32) -> Self {
        // SAFETY: plain constructor.
        Self(unsafe { mint_stretch_new(rate) })
    }

    /// Moves the pitch by semitones. A voice keeps its own character then.
    pub fn set_pitch(&mut self, semitones: f32, voice: bool) {
        // SAFETY: `self.0` is live.
        unsafe { mint_stretch_pitch(self.0, semitones, voice.into()) }
    }

    /// Multiplies every frequency; `tonality` is the highest tonal frequency as a fraction of the sample rate.
    pub fn set_transpose(&mut self, factor: f32, tonality: f32) {
        // SAFETY: `self.0` is live.
        unsafe { mint_stretch_transpose(self.0, factor, tonality) }
    }

    /// How many input samples `start` needs to begin at this input samples per output sample.
    pub fn lead(&self, speed: f32) -> usize {
        // SAFETY: `self.0` is live.
        (unsafe { mint_stretch_lead(self.0, speed) }).max(1) as usize
    }

    /// Begins at the first sample of the input, which has `lead` samples (the same in both channels).
    pub fn start(&mut self, input: [&[f32]; 2]) {
        assert_eq!(input[0].len(), input[1].len());
        // SAFETY: both channels have the length given.
        unsafe { mint_stretch_start(self.0, input[0].as_ptr(), input[1].as_ptr(), input[0].len() as i32) }
    }

    /// Turns the input into as many output samples as the outputs hold. The speed is input over output.
    pub fn run(&mut self, input: [&[f32]; 2], output: [&mut [f32]; 2]) {
        assert_eq!(input[0].len(), input[1].len());
        assert_eq!(output[0].len(), output[1].len());
        let [left, right] = output;
        // SAFETY: every pointer is to a buffer of at least the length given with it.
        unsafe { mint_stretch_run(self.0, input[0].as_ptr(), input[1].as_ptr(), input[0].len() as i32, left.as_mut_ptr(), right.as_mut_ptr(), left.len() as i32) }
    }
}

fn slice(song: &Stereo, from: i64, length: usize) -> Stereo {
    [0, 1].map(|c: usize| (from..from + length as i64).map(|i| usize::try_from(i).ok().and_then(|i| song[c].get(i)).copied().unwrap_or(0.0)).collect())
}

/// One sample between samples, by a windowed sinc of 16.
fn between(channel: &[f32], at: f64) -> f32 {
    let whole = at.floor();
    let part = at - whole;
    let whole = whole as i64;
    let read = |i: i64| usize::try_from(i).ok().and_then(|i| channel.get(i)).copied().unwrap_or(0.0) as f64;
    if part < 1e-7 {
        return read(whole) as f32;
    }
    let mut sum = 0.0;
    for k in -7..=8i64 {
        let x = k as f64 - part;
        let window = 0.5 + 0.5 * (std::f64::consts::PI * x / 8.5).cos();
        let px = std::f64::consts::PI * x;
        sum += read(whole + k) * px.sin() / px * window;
    }
    sum as f32
}

#[derive(Clone, Copy, PartialEq)]
pub enum Pitch {
    /// Faster is also higher, as with a record. Keeps every hit whole.
    Record,
    /// Moved by this many semitones, however fast it plays.
    Moved { by: f64, voice: bool },
}

/// `at` gives positions in samples.
pub fn play(song: &Stereo, length: usize, pitch: Pitch, at: impl Fn(usize) -> f64) -> Stereo {
    if length == 0 {
        return Default::default();
    }
    let Pitch::Moved { by, voice } = pitch else {
        let mut out = [Vec::with_capacity(length), Vec::with_capacity(length)];
        for i in 0..length {
            let position = at(i);
            for c in 0..2 {
                out[c].push(between(&song[c], position));
            }
        }
        return out;
    };
    const STEP: usize = 441;
    let first = at(0);
    let speed = (at(STEP.min(length)) - first) / STEP.min(length) as f64;
    let mut out = [vec![0.0f32; length], vec![0.0f32; length]];
    let mut stretch = Stretcher::new(RATE as f32);
    if by != 0.0 {
        stretch.set_pitch(by as f32, voice);
    }
    let lead = stretch.lead(speed as f32);
    let start = slice(song, first.round() as i64, lead);
    stretch.start([&start[0], &start[1]]);
    // From here the stretcher reads `lead` ahead of what it plays.
    let mut read = first.round() as i64 + lead as i64;
    let mut done = 0;
    while done < length {
        let count = STEP.min(length - done);
        let until = at(done + count).round() as i64 + lead as i64;
        let input = slice(song, read, (until - read).max(0) as usize);
        let [left, right] = &mut out;
        stretch.run([&input[0], &input[1]], [&mut left[done..done + count], &mut right[done..done + count]]);
        read = until.max(read);
        done += count;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clicks(every: usize, count: usize) -> Stereo {
        let mut one = vec![0.0f32; every * count + RATE];
        for k in 0..count {
            for i in 0..220 {
                one[k * every + i + 1000] = (i as f32 * 0.9).sin() * (1.0 - i as f32 / 220.0);
            }
        }
        [one.clone(), one]
    }

    /// Where the loudest moments are, at least a quarter second apart.
    fn hits(sound: &Stereo) -> Vec<usize> {
        let mut found: Vec<usize> = Vec::new();
        let mut order: Vec<usize> = (0..sound[0].len()).collect();
        order.sort_by(|a, b| sound[0][*b].abs().total_cmp(&sound[0][*a].abs()));
        for i in order.into_iter().take(40_000) {
            if sound[0][i].abs() > 0.2 && found.iter().all(|f| f.abs_diff(i) > RATE / 4) {
                found.push(i);
            }
        }
        found.sort();
        found
    }

    #[test]
    fn beats_land_where_the_path_puts_them() {
        let song = clicks(22_050, 12);
        for speed in [0.94, 1.0, 1.07] {
            for keep in [false, true] {
                let out = play(&song, 4 * RATE, if keep { Pitch::Moved { by: 0.0, voice: false } } else { Pitch::Record }, |i| i as f64 * speed);
                for (k, hit) in hits(&out).iter().enumerate() {
                    let wanted = (k as f64 * 22_050.0 + 1000.0) / speed;
                    assert!((*hit as f64 - wanted).abs() < 450.0, "speed {speed} keep {keep} hit {k}: {hit} for {wanted}");
                }
                assert!(hits(&out).len() >= 7);
            }
        }
    }
}
