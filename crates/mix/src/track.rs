// Origin: ~/mint/services/mix-rs/src/track.rs (see PORTING.md). Only the part order and the beat <-> sample mapping of
// `Track` (`at`, `beat`) are kept, as `BeatMap`; the analysis (`Track::of`, bars, notes) needs Mint's `song` and
// analysis crate and belongs to the automix domain. Changed: works with short beat lists, as a deck is given them.
//! A song taken apart, and where its beats are.

pub const VOICE: usize = 0;
pub const DRUMS: usize = 1;
pub const BASS: usize = 2;
pub const REST: usize = 3;

/// Where the beats of a song are, to move between beats and samples.
#[derive(Clone, Debug)]
pub struct BeatMap {
    /// In samples, ascending, at least two.
    beats: Vec<f64>,
}

impl BeatMap {
    pub fn new(beats: Vec<f64>) -> Option<Self> {
        (beats.len() >= 2 && beats.windows(2).all(|pair| pair[1] > pair[0])).then_some(Self { beats })
    }

    /// Beats from the edge that set the pace beyond the first and the last one.
    fn span(&self) -> usize {
        8.min(self.beats.len() - 1)
    }

    /// Where a beat is, in samples, also between beats and beyond the last one.
    pub fn at(&self, beat: f64) -> f64 {
        let last = self.beats.len() - 1;
        let span = self.span();
        if beat <= 0.0 {
            return self.beats[0] + beat * (self.beats[span] - self.beats[0]) / span as f64;
        }
        if beat >= last as f64 {
            return self.beats[last] + (beat - last as f64) * (self.beats[last] - self.beats[last - span]) / span as f64;
        }
        let i = beat as usize;
        self.beats[i] + (beat - i as f64) * (self.beats[i + 1] - self.beats[i])
    }

    /// Which beat is at a place in samples.
    pub fn beat(&self, at: f64) -> f64 {
        let last = self.beats.len() - 1;
        let span = self.span();
        if at < self.beats[0] {
            return (at - self.beats[0]) * span as f64 / (self.beats[span] - self.beats[0]);
        }
        if at >= self.beats[last] {
            return last as f64 + (at - self.beats[last]) * span as f64 / (self.beats[last] - self.beats[last - span]);
        }
        let i = self.beats.partition_point(|beat| *beat <= at) - 1;
        i as f64 + (at - self.beats[i]) / (self.beats[i + 1] - self.beats[i])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_and_samples_map_both_ways_also_outside_the_beats() {
        let map = BeatMap::new((0..20).map(|k| 1000.0 + f64::from(k) * 500.0).collect()).unwrap();
        for beat in [-3.0, 0.0, 0.5, 7.25, 19.0, 23.5] {
            assert!((map.beat(map.at(beat)) - beat).abs() < 1e-9, "{beat}");
        }
        assert_eq!(map.at(2.5), 2250.0);
    }

    #[test]
    fn two_beats_are_enough_and_unordered_beats_are_not() {
        let map = BeatMap::new(vec![100.0, 200.0]).unwrap();
        assert_eq!(map.at(3.0), 400.0);
        assert!((map.beat(50.0) + 0.5).abs() < 1e-12);
        assert!(BeatMap::new(vec![100.0]).is_none());
        assert!(BeatMap::new(vec![100.0, 100.0]).is_none());
    }
}
