//! Beat-grid arithmetic over both override forms: explicit beat times with their place in the bar.

use crate::types::GridMarker;

/// Beat times (seconds from the start of the decoded audio) from the first beat at or after 0,
/// and each beat's place in the bar (1 = downbeat).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Beats {
    pub secs: Vec<f64>,
    pub bib: Vec<u8>,
    pub beats_per_bar: u8,
}

impl Beats {
    /// The beats form: the engine's grid verbatim.
    pub fn from_beats(beats: &[f64], downbeat_index: u32, beats_per_bar: u8) -> Beats {
        let bpb = i64::from(beats_per_bar.max(1));
        let bib = (0..beats.len() as i64).map(|i| ((i - i64::from(downbeat_index)).rem_euclid(bpb) + 1) as u8).collect();
        Beats { secs: beats.to_vec(), bib, beats_per_bar }
    }

    /// The markers form: every segment's beats up to the next marker (a beat within 1 ms of the
    /// next marker belongs to the next segment), the last segment until `until_ms`, keeping the
    /// beats at or after 0. At least two beats are produced.
    pub fn from_markers(markers: &[GridMarker], beats_per_bar: u8, until_ms: Option<f64>) -> Beats {
        let bpb = i64::from(beats_per_bar.max(1));
        let mut secs = Vec::new();
        let mut bib = Vec::new();
        for (k, m) in markers.iter().enumerate() {
            let period = 60_000.0 / m.bpm;
            let next = markers.get(k + 1).map(|n| n.position_ms);
            let end = match next {
                Some(n) => n - 1.0,
                None => until_ms.unwrap_or(0.0).max(m.position_ms).max(0.0) + 2.0 * period,
            };
            let mut j: i64 = 0;
            loop {
                let t = m.position_ms + j as f64 * period;
                if (next.is_some() && t >= end) || (next.is_none() && t > end) {
                    break;
                }
                if t >= 0.0 {
                    secs.push(t / 1000.0);
                    bib.push(((i64::from(m.beat_in_bar) - 1 + j).rem_euclid(bpb) + 1) as u8);
                }
                j += 1;
            }
        }
        Beats { secs, bib, beats_per_bar }
    }

    fn interval_before(&self, i: usize) -> f64 {
        self.secs[i] - self.secs[i - 1]
    }

    /// Track beats (from the first grid beat) at a time; linear between beats, the first and
    /// last intervals extended outside them.
    pub fn beat_at_ms(&self, ms: f64) -> f64 {
        let t = ms / 1000.0;
        let n = self.secs.len();
        if n < 2 {
            return 0.0;
        }
        if t <= self.secs[0] {
            return (t - self.secs[0]) / self.interval_before(1);
        }
        if t >= self.secs[n - 1] {
            return (n - 1) as f64 + (t - self.secs[n - 1]) / self.interval_before(n - 1);
        }
        let i = self.secs.partition_point(|b| *b <= t) - 1;
        i as f64 + (t - self.secs[i]) / self.interval_before(i + 1)
    }

    /// The time of a (fractional) beat, inverse of [`Beats::beat_at_ms`].
    pub fn ms_at_beat(&self, beat: f64) -> f64 {
        let n = self.secs.len();
        if n < 2 {
            return 0.0;
        }
        let secs = if beat <= 0.0 {
            self.secs[0] + beat * self.interval_before(1)
        } else if beat >= (n - 1) as f64 {
            self.secs[n - 1] + (beat - (n - 1) as f64) * self.interval_before(n - 1)
        } else {
            let i = beat.floor() as usize;
            self.secs[i] + (beat - i as f64) * self.interval_before(i + 1)
        };
        secs * 1000.0
    }

    /// Place in the bar of beat `i`, continuing the last bar pattern past the end.
    pub fn beat_in_bar(&self, i: u64) -> u8 {
        let n = self.bib.len() as u64;
        if i < n {
            return self.bib[i as usize];
        }
        let last = *self.bib.last().unwrap_or(&1);
        let bpb = u64::from(self.beats_per_bar.max(1));
        ((u64::from(last) - 1 + (i - (n - 1))) % bpb + 1) as u8
    }

    /// Index of the first downbeat.
    pub fn first_downbeat(&self) -> Option<usize> {
        self.bib.iter().position(|b| *b == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn marker(position_ms: f64, bpm: f64, beat_in_bar: u8) -> GridMarker {
        GridMarker { position_ms, bpm, beat_in_bar }
    }

    #[test]
    fn beats_form_numbers_the_bar_from_the_downbeat() {
        let b = Beats::from_beats(&[0.5, 1.0, 1.5, 2.0, 2.5, 3.0], 2, 4);
        assert_eq!(b.bib, [3, 4, 1, 2, 3, 4]);
        assert_eq!(b.first_downbeat(), Some(2));
        assert_eq!(b.beat_at_ms(1250.0), 1.5);
        assert_eq!(b.beat_at_ms(0.0), -1.0);
        assert_eq!(b.beat_at_ms(4000.0), 7.0);
        assert_eq!(b.ms_at_beat(1.5), 1250.0);
        assert_eq!(b.ms_at_beat(7.0), 4000.0);
        assert_eq!(b.beat_in_bar(7), 2);
    }

    #[test]
    fn markers_form_produces_every_segment_from_the_first_non_negative_beat() {
        // 120 BPM (500 ms) from -750 ms on beat 1, then 150 BPM (400 ms) from 1250 ms on beat 1.
        let b = Beats::from_markers(&[marker(-750.0, 120.0, 1), marker(1250.0, 150.0, 1)], 4, Some(2100.0));
        let ms: Vec<f64> = b.secs.iter().map(|s| (s * 1000.0_f64).round()).collect();
        assert_eq!(ms, [250.0, 750.0, 1250.0, 1650.0, 2050.0, 2450.0, 2850.0]);
        assert_eq!(b.bib, [3, 4, 1, 2, 3, 4, 1]);
        assert_eq!(b.first_downbeat(), Some(2));
        // Cue positions convert exactly through both tempos.
        assert!((b.beat_at_ms(1450.0) - 2.5).abs() < 1e-9);
        assert!((b.ms_at_beat(10.0) - 4450.0).abs() < 1e-9);
    }
}
