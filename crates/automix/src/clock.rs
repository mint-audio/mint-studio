//! The mix clock: the tempo map as a function between mix beats and output frames, shared by the UI axis, live scheduling
//! and export so all three agree. It follows the engine's tempo rule (`docs/engine-protocol.md`, Tempo ramps): a virtual
//! deck counts 64-frame blocks, a tempo change whose beat is reached at frame D applies at block ceil(D/64), a ramp is
//! `L = max(1, round(beats * 60 * rate / target_bpm))` frames long, and the ratio of ramp step `s` is
//! `from + (to - from) * min(1, (64 s + 32) / L)`, exactly `to` once `64 s >= L`. Only `+ - * /`, `ceil` and `round` are
//! used, so it is bit-identical everywhere.
use crate::types::TempoPoint;

/// Frames in one engine block.
const BLOCK: u64 = 64;
/// Float noise allowed when deciding whether a block starts at or after a tempo point.
const SLACK: f64 = 1e-6;

#[derive(Clone, Debug)]
enum Shape {
    Steady { bpm: f64 },
    /// One bpm per block of the ramp, the beat each block starts at (one more entry than blocks) and the ramp's frames.
    Ramp { from: f64, to: f64, length: u64, bpms: Vec<f64>, beats: Vec<f64> },
}

#[derive(Clone, Debug)]
struct Segment {
    block: u64,
    beat: f64,
    shape: Shape,
}

#[derive(Clone, Debug)]
pub struct Clock {
    rate: f64,
    segments: Vec<Segment>,
}

/// A ramp that is still gliding at some beat.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RampLeft {
    pub to: f64,
    /// Frames until the ramp is over.
    pub frames: f64,
}

impl Clock {
    /// Builds the clock from a tempo map at an output sample rate. An empty map is 120 bpm.
    pub fn new(tempo: &[TempoPoint], sample_rate: u32) -> Clock {
        let first = tempo.first().map_or(120.0, |p| p.bpm.max(f64::MIN_POSITIVE));
        let mut clock = Clock { rate: f64::from(sample_rate), segments: vec![Segment { block: 0, beat: 0.0, shape: Shape::Steady { bpm: first } }] };
        for point in tempo.iter().skip(1) {
            clock.apply(point);
        }
        clock
    }

    fn frames_per_beat(&self, bpm: f64) -> f64 {
        60.0 * self.rate / bpm
    }

    /// Makes a tempo point take effect at the first block that starts at or after its beat, cutting a ramp that is under way.
    fn apply(&mut self, point: &TempoPoint) {
        let target = point.bpm.max(f64::MIN_POSITIVE);
        let (block, beat, current) = self.landing(point.beat);
        let shape = match point.ramp_beats {
            Some(r) if r > 0.0 => {
                let length = ((r * self.frames_per_beat(target)).round() as u64).max(1);
                let mut bpms = Vec::new();
                let mut beats = vec![beat];
                let mut s = 0u64;
                while s * BLOCK < length {
                    let t = ((s * BLOCK) as f64 + BLOCK as f64 / 2.0) / length as f64;
                    let bpm = current + (target - current) * t.min(1.0);
                    beats.push(beats[s as usize] + BLOCK as f64 * bpm / (60.0 * self.rate));
                    bpms.push(bpm);
                    s += 1;
                }
                Shape::Ramp { from: current, to: target, length, bpms, beats }
            }
            _ => Shape::Steady { bpm: target },
        };
        let ends = match &shape {
            Shape::Ramp { bpms, beats, .. } => Some((block + bpms.len() as u64, beats[bpms.len()], target)),
            Shape::Steady { .. } => None,
        };
        self.segments.push(Segment { block, beat, shape });
        if let Some((block, beat, bpm)) = ends {
            self.segments.push(Segment { block, beat, shape: Shape::Steady { bpm } });
        }
    }

    /// The block a point at `beat` applies at, the beat that block starts at and the bpm of the block before it.
    /// Segments that begin at or after that block are dropped, and a ramp it cuts is shortened.
    fn landing(&mut self, beat: f64) -> (u64, f64, f64) {
        loop {
            let last = self.segments.len() - 1;
            let seg = &self.segments[last];
            if let Shape::Steady { bpm } = seg.shape {
                if beat >= seg.beat - SLACK || last == 0 {
                    let blocks = ((beat - seg.beat) * self.frames_per_beat(bpm) / BLOCK as f64 - SLACK).ceil().max(0.0);
                    let at = seg.beat + blocks * BLOCK as f64 / self.frames_per_beat(bpm);
                    return (seg.block + blocks as u64, at, bpm);
                }
                // The point lands inside the ramp before this steady stretch.
                self.segments.pop();
                continue;
            }
            let Shape::Ramp { from, bpms, beats, .. } = &seg.shape else { unreachable!("the last segment is steady or a ramp") };
            let k = beats.partition_point(|b| *b < beat - SLACK).min(bpms.len());
            let (block, at) = (seg.block + k as u64, beats[k]);
            let current = if k == 0 { *from } else { bpms[k - 1] };
            if k == 0 {
                self.segments.pop();
            } else if let Some(Segment { shape: Shape::Ramp { bpms, beats, .. }, .. }) = self.segments.last_mut() {
                bpms.truncate(k);
                beats.truncate(k + 1);
            }
            return (block, at, current);
        }
    }

    fn segment_of_beat(&self, beat: f64) -> &Segment {
        &self.segments[self.segments.partition_point(|s| s.beat <= beat).saturating_sub(1)]
    }

    /// The (possibly fractional) output frame at which a mix beat is reached.
    fn frame_at(&self, beat: f64) -> f64 {
        let seg = self.segment_of_beat(beat);
        let start = (seg.block * BLOCK) as f64;
        match &seg.shape {
            Shape::Steady { bpm } => start + (beat - seg.beat) * self.frames_per_beat(*bpm),
            Shape::Ramp { bpms, beats, .. } => {
                let k = beats.partition_point(|b| *b <= beat).saturating_sub(1).min(bpms.len() - 1);
                start + (k as u64 * BLOCK) as f64 + (beat - beats[k]) * self.frames_per_beat(bpms[k])
            }
        }
    }

    fn segment_of_frame(&self, frame: f64) -> &Segment {
        &self.segments[self.segments.partition_point(|s| (s.block * BLOCK) as f64 <= frame).saturating_sub(1)]
    }

    /// The mix beat reached at an output frame.
    pub fn beat_at_frame(&self, frame: f64) -> f64 {
        let seg = self.segment_of_frame(frame);
        let start = (seg.block * BLOCK) as f64;
        match &seg.shape {
            Shape::Steady { bpm } => seg.beat + (frame - start) / self.frames_per_beat(*bpm),
            Shape::Ramp { bpms, beats, .. } => {
                let k = (((frame - start) / BLOCK as f64).floor().max(0.0) as usize).min(bpms.len() - 1);
                beats[k] + (frame - start - (k as u64 * BLOCK) as f64) / self.frames_per_beat(bpms[k])
            }
        }
    }

    pub fn seconds(&self, beat: f64) -> f64 {
        self.frame_at(beat) / self.rate
    }

    pub fn beat(&self, seconds: f64) -> f64 {
        self.beat_at_frame(seconds * self.rate)
    }

    /// The tempo of the block a mix beat falls in.
    pub fn bpm_at(&self, beat: f64) -> f64 {
        match &self.segment_of_beat(beat).shape {
            Shape::Steady { bpm } => *bpm,
            Shape::Ramp { bpms, beats, .. } => bpms[beats.partition_point(|b| *b <= beat).saturating_sub(1).min(bpms.len() - 1)],
        }
    }

    /// The ramp that is still gliding at `beat`, if any: where it ends up and how many frames are left.
    pub fn ramp_left(&self, beat: f64) -> Option<RampLeft> {
        let seg = self.segment_of_beat(beat);
        match &seg.shape {
            Shape::Ramp { to, length, .. } => {
                let end = (seg.block * BLOCK + length) as f64;
                let left = end - self.frame_at(beat);
                (left > 0.0).then_some(RampLeft { to: *to, frames: left })
            }
            Shape::Steady { .. } => None,
        }
    }

    /// The engine frame of a mix beat.
    pub fn frame(&self, beat: f64) -> u64 {
        let frames = self.frame_at(beat).round();
        if frames > 0.0 {
            frames as u64
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 48_000;

    fn point(beat: f64, bpm: f64, ramp_beats: Option<f64>) -> TempoPoint {
        TempoPoint { beat, bpm, ramp_beats }
    }

    #[test]
    fn steps_are_sixty_n_over_bpm() {
        let clock = Clock::new(&[point(0.0, 120.0, None), point(8.0, 60.0, None)], RATE);
        assert_eq!(clock.seconds(8.0), 4.0);
        assert_eq!(clock.seconds(10.0), 6.0);
        assert_eq!(clock.beat(6.0), 10.0);
        assert_eq!(clock.frame(10.0), 288_000);
    }

    #[test]
    fn a_step_applies_at_the_block_after_its_beat() {
        // Beat 1.0001 is reached at frame 24 002.4, so the new tempo starts at block 376, frame 24 064.
        let clock = Clock::new(&[point(0.0, 120.0, None), point(1.0001, 60.0, None)], RATE);
        assert_eq!(clock.bpm_at(1.0001), 120.0);
        assert!((clock.frame_at(2.0) - (24_064.0 + (2.0 - clock.segments[1].beat) * 48_000.0)).abs() < 1e-6);
        assert_eq!(clock.segments[1].block, 376);
    }

    // The engine rule, step by step: L = round(beats * 60 * rate / target), ratio(s) = from + (to - from) (64 s + 32) / L.
    #[test]
    fn a_ramp_follows_the_engine_rule() {
        let clock = Clock::new(&[point(0.0, 120.0, None), point(16.0, 180.0, Some(32.0))], RATE);
        let length = (32.0f64 * 60.0 * 48_000.0 / 180.0).round() as u64;
        assert_eq!(length, 512_000);
        let start = 16.0 * 24_000.0;
        let mut beat = 16.0;
        for s in 0..(length / 64) {
            let bpm = 120.0 + 60.0 * ((64 * s) as f64 + 32.0) / length as f64;
            beat += 64.0 * bpm / (60.0 * 48_000.0);
            assert!((clock.beat_at_frame(start + (64 * (s + 1)) as f64) - beat).abs() < 1e-9, "{s}");
        }
        assert_eq!(clock.bpm_at(beat + 1e-9), 180.0);
        assert_eq!(clock.ramp_left(16.0).map(|r| (r.to, r.frames)), Some((180.0, length as f64)));
        assert_eq!(clock.ramp_left(beat + 1.0), None);
        for b in [0.0, 3.5, 16.0, 20.25, 41.0, 56.0, 90.0] {
            assert!((clock.beat(clock.seconds(b)) - b).abs() < 1e-9, "{b}");
        }
    }

    #[test]
    fn a_ramp_cut_by_the_next_point_hands_over_its_current_tempo() {
        let clock = Clock::new(&[point(0.0, 100.0, None), point(4.0, 200.0, Some(40.0)), point(10.0, 100.0, Some(8.0))], RATE);
        let before = clock.bpm_at(9.9);
        assert!(before > 100.0 && before < 200.0);
        let next = clock.bpm_at(10.5);
        assert!(next < before && next > 100.0);
        assert!((clock.beat(clock.seconds(11.0)) - 11.0).abs() < 1e-9);
    }

    #[test]
    fn an_empty_map_is_not_a_panic() {
        let clock = Clock::new(&[], RATE);
        assert_eq!(clock.seconds(2.0), 1.0);
    }
}
