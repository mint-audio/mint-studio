// Origin: ~/mint/services/mix-rs/src/grid.rs (see PORTING.md). Changed: where `Onsets` places a hit; `Grid::beats` and
// `slide` are new.
//! Where the beats are, to the millisecond, around one place in a song.
//!
//! The analysis finds beats in steps of 16 ms. Two drums 16 ms apart already sound like a mistake, so a straight line
//! is laid through the beats near the transition and then slid to where the drum hits really start.
use crate::audio::{Stereo, RATE};
use rustfft::{num_complex::Complex32, FftPlanner};

pub const HOP: usize = 128;
const SIZE: usize = 1024;
/// Where in its window a value of `Onsets` puts the hit it measures. A value is the rise from the window two steps
/// back, and that rise is largest when the hit has just started three quarters of the way into the window, not at its
/// middle: kicks, clicks and hi-hats measured 200 to 260 samples (4.5 to 6 ms) later than the middle.
const ONSET_LAG: usize = SIZE / 2 + 2 * HOP;

/// How suddenly the sound grows, every `HOP` samples from `start`.
pub struct Onsets {
    pub start: usize,
    pub values: Vec<f32>,
    /// The same, a little forgiving about the exact moment.
    soft: Vec<f32>,
}

impl Onsets {
    pub fn of(sound: &Stereo, from: usize, to: usize) -> Self {
        let to = to.min(sound[0].len());
        let fft = FftPlanner::new().plan_fft_forward(SIZE);
        let window: Vec<f32> = (0..SIZE).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / SIZE as f32).cos()).collect();
        // Bands that grow with pitch, so a kick counts as much as a cymbal.
        let mut edges: Vec<usize> = (0..=24).map(|i| (40.0f32 * (16_000.0f32 / 40.0).powf(i as f32 / 24.0) * SIZE as f32 / RATE as f32).ceil() as usize).collect();
        edges.dedup();
        let mut before: Option<Vec<f32>> = None;
        let mut older: Option<Vec<f32>> = None;
        let mut values = Vec::new();
        let mut at = from;
        while at + SIZE <= to {
            let mut data: Vec<Complex32> = (0..SIZE).map(|i| Complex32::new((sound[0][at + i] + sound[1][at + i]) * 0.5 * window[i], 0.0)).collect();
            fft.process(&mut data);
            let bands: Vec<f32> = edges.windows(2).map(|e| (1.0 + 100.0 * data[e[0]..e[1].max(e[0] + 1)].iter().map(|v| v.norm_sqr()).sum::<f32>()).ln()).collect();
            // Two steps back, so that a hit spread over the window still counts whole.
            values.push(older.as_ref().map_or(0.0, |old| bands.iter().zip(old).map(|(now, old)| (now - old).max(0.0)).sum::<f32>() / bands.len() as f32));
            older = before.replace(bands);
            at += HOP;
        }
        // Without the slow part, long notes don't count as beats.
        let half = RATE / 5 / HOP;
        let mut sums = vec![0.0f64; values.len() + 1];
        for (i, v) in values.iter().enumerate() {
            sums[i + 1] = sums[i] + f64::from(*v);
        }
        let values = (0..values.len())
            .map(|i| {
                let (a, b) = (i.saturating_sub(half), (i + half + 1).min(values.len()));
                (values[i] - ((sums[b] - sums[a]) / (b - a) as f64) as f32).max(0.0)
            })
            .collect();
        Self::new(from + ONSET_LAG, values)
    }

    fn new(start: usize, values: Vec<f32>) -> Self {
        let soft = (0..values.len() as i64)
            .map(|i| (-3..=3i64).map(|k| usize::try_from(i + k).ok().and_then(|i| values.get(i)).copied().unwrap_or(0.0) * (1.0 - k.abs() as f32 / 4.0)).sum::<f32>() / 4.0)
            .collect();
        Self { start, values, soft }
    }

    /// The part between two places, in samples.
    pub fn part(&self, from: f64, to: f64) -> Self {
        let at = |sample: f64| (((sample - self.start as f64) / HOP as f64).max(0.0) as usize).min(self.values.len());
        let (from, to) = (at(from), at(to).max(at(from)));
        Self::new(self.start + from * HOP, self.values[from..to].to_vec())
    }

    fn index(&self, sample: f64) -> Option<usize> {
        let index = ((sample - self.start as f64) / HOP as f64).round();
        (index >= 0.0 && (index as usize) < self.values.len()).then_some(index as usize)
    }

    fn near(&self, sample: f64) -> f64 {
        self.index(sample).map_or(0.0, |i| f64::from(self.soft[i]))
    }

    pub fn mean(&self) -> f64 {
        self.values.iter().map(|v| f64::from(*v)).sum::<f64>() / self.values.len().max(1) as f64
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Grid {
    /// A downbeat, in samples.
    pub origin: f64,
    /// Samples from beat to beat.
    pub period: f64,
    /// 0 to 1: how sure the beats are.
    pub trust: f64,
}

impl Grid {
    pub fn bpm(&self) -> f64 {
        60.0 * RATE as f64 / self.period
    }

    /// Every beat from the start of the song until `seconds`: its number counted from the origin and its time in seconds.
    /// A beat less than half a step of the hit finder before the start is the song's first sound and is kept, at 0 s.
    pub fn beats(&self, seconds: f64) -> impl Iterator<Item = (i64, f64)> + '_ {
        let first = ((-self.origin - HOP as f64 / 2.0) / self.period).ceil() as i64;
        (first..).map(|k| (k, ((self.origin + k as f64 * self.period) / RATE as f64).max(0.0))).take_while(move |(_, at)| *at < seconds)
    }
}

/// `grid` slid by at most `reach` samples either way, in steps of half a hop of the hit finder, to where its lines up to
/// `to` seconds meet the strongest hits; its tempo and trust are kept.
pub fn slide(onsets: &Onsets, grid: Grid, reach: f64, to: f64) -> Grid {
    let hits = |origin: f64| Grid { origin, ..grid }.beats(to).map(|(_, at)| onsets.near(at * RATE as f64)).sum::<f64>();
    let steps = (reach / (HOP as f64 / 2.0)).floor() as i64;
    let origin = (-steps..=steps).map(|i| grid.origin + i as f64 * HOP as f64 / 2.0).max_by(|a, b| hits(*a).total_cmp(&hits(*b))).unwrap_or(grid.origin);
    Grid { origin, ..grid }
}

/// A steady grid between two places. `beats` and `downbeat` are in seconds.
///
/// Every tempo near the analysed one is tried at every place in the beat. The analysed beats only break ties, such as
/// between a beat and the hi-hat halfway to the next.
pub fn fit(onsets: &Onsets, beats: &[f64], downbeat: f64, from: f64, to: f64) -> Option<Grid> {
    let near: Vec<f64> = beats.iter().copied().filter(|b| (from..=to).contains(b)).map(|b| b * RATE as f64).collect();
    if near.len() < 12 {
        return None;
    }
    let mut gaps: Vec<f64> = near.windows(2).map(|w| w[1] - w[0]).collect();
    gaps.sort_by(f64::total_cmp);
    // Without the beats that were missed or made up.
    let middle = gaps[gaps.len() / 2];
    let steady: Vec<f64> = gaps.iter().copied().filter(|g| (g / middle - 1.0).abs() < 0.12).collect();
    let usual = steady.iter().sum::<f64>() / steady.len() as f64;
    let start = near[0];
    let count = ((near[near.len() - 1] - start) / usual).floor().max(8.0);
    let hits = |origin: f64, period: f64| (0..=count as usize).map(|k| onsets.near(origin + k as f64 * period)).sum::<f64>() / (count + 1.0);
    let agree = |origin: f64, period: f64| {
        near.iter()
            .filter(|b| {
                let x = (*b - origin) / period;
                (x - x.round()).abs() < 0.14
            })
            .count() as f64
            / near.len() as f64
    };
    let score = |origin: f64, period: f64| hits(origin, period) * (0.6 + 0.4 * agree(origin, period));
    let mut best = (0.0, start, usual);
    // Half a window of the hit finder at the far end.
    let step = 3.0 * HOP as f64 / count;
    let tries = (usual * 0.045 / step).ceil() as i64;
    for p in -tries..=tries {
        let period = usual + p as f64 * step;
        let mut origin = start - period / 2.0;
        while origin < start + period / 2.0 {
            let s = score(origin, period);
            if s > best.0 {
                best = (s, origin, period);
            }
            origin += 3.0 * HOP as f64;
        }
    }
    // Both ends slide on their own, which moves the start and the tempo at once.
    let (_, o, p) = best;
    for i in -8..=8 {
        for j in -8..=8 {
            let first = o + f64::from(i) * HOP as f64 / 2.0;
            let last = o + p * count + f64::from(j) * HOP as f64 / 2.0;
            let period = (last - first) / count;
            let s = score(first, period);
            if s > best.0 {
                best = (s, first, period);
            }
        }
    }
    let (_, origin, period) = best;
    let found = hits(origin, period);
    // How far the nearest real hit is from each line of the grid.
    let reach = (0.045 * RATE as f64 / HOP as f64) as i64;
    let typical = onsets.mean();
    let mut misses = Vec::new();
    for k in 0..=count as usize {
        let Some(i) = onsets.index(origin + k as f64 * period) else { continue };
        let top = (-reach..=reach)
            .filter_map(|d| Some((d, *onsets.values.get(usize::try_from(i as i64 + d).ok()?)?)))
            .max_by(|a, b| a.1.total_cmp(&b.1))?;
        misses.push(if f64::from(top.1) > typical * 2.0 { top.0.unsigned_abs() as f64 * HOP as f64 / RATE as f64 } else { 0.03 });
    }
    misses.sort_by(f64::total_cmp);
    let miss = *misses.get(misses.len() * 6 / 10)?;
    let clear = ((found / typical.max(1e-9) - 1.0) / 3.0).clamp(0.0, 1.0);
    // Music made on a computer nearly always has a whole number of beats a minute. Finding one by chance is rare.
    let bpm = 60.0 * RATE as f64 / period;
    let made = if count > 200.0 && (bpm - bpm.round()).abs() < 0.03 { 0.15 } else { 0.0 };
    let trust = ((1.0 - miss / 0.03).clamp(0.0, 1.0) * 0.65 + clear * 0.35 + made).clamp(0.0, 1.0);
    let down = ((downbeat * RATE as f64 - origin) / period).round();
    Some(Grid { origin: origin + down * period, period, trust })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn beats_found_in_steps_become_exact() {
        // A drum every 0.4837 s, first at 0.31 s.
        let (first, every) = (0.31, 0.4837);
        let mut one = vec![0.0f32; 40 * RATE];
        for k in 0..80 {
            let at = ((first + k as f64 * every) * RATE as f64) as usize;
            for i in 0..4000.min(one.len() - at.min(one.len())) {
                one[at + i] += ((i as f32) * 0.02).sin() * (-(i as f32) / 900.0).exp();
            }
        }
        let song = [one.clone(), one];
        // What the analysis would say: rounded to 16 ms and a bit late.
        let beats: Vec<f64> = (0..80).map(|k| (((first + k as f64 * every) / 0.016).round() * 0.016) + 0.01).collect();
        let onsets = Onsets::of(&song, 0, song[0].len());
        let grid = fit(&onsets, &beats, beats[4], 0.0, 38.0).unwrap();
        assert!((grid.period / RATE as f64 - every).abs() < 0.0002, "{}", grid.period / RATE as f64);
        let wanted = first + 4.0 * every;
        assert!((grid.origin / RATE as f64 - wanted).abs() < 0.002, "{} for {wanted}", grid.origin / RATE as f64);
        assert!(grid.trust > 0.8, "{}", grid.trust);
    }

    /// A kick (falling sine) or a click (short 1.5 kHz ping) alone at every place within a step of the hit finder.
    fn hit(click: bool, start: usize) -> Stereo {
        let mut one = vec![0.0f32; 3 * RATE];
        for i in 0..(0.3 * RATE as f64) as usize {
            let t = i as f32 / RATE as f32;
            one[start + i] = if click {
                (std::f32::consts::TAU * 1500.0 * t).sin() * (-t * 300.0).exp()
            } else {
                (std::f32::consts::TAU * (50.0 + 120.0 * (-t * 30.0).exp()) * t).sin() * (-t * 14.0).exp()
            };
        }
        [one.clone(), one]
    }

    #[test]
    fn a_hit_is_placed_where_it_starts() {
        for click in [false, true] {
            let errors: Vec<f64> = (0..HOP)
                .map(|shift| {
                    let start = RATE + shift;
                    let onsets = Onsets::of(&hit(click, start), 0, 3 * RATE);
                    let (i, _) = onsets.values.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).unwrap();
                    (onsets.start + i * HOP) as f64 - start as f64
                })
                .collect();
            let mean = errors.iter().sum::<f64>() / errors.len() as f64;
            let worst = errors.iter().fold(0.0f64, |w, e| w.max(e.abs()));
            // Within a step of the hit finder, and on average within half a millisecond.
            assert!(mean.abs() < 0.0005 * RATE as f64, "click {click}: on average {mean} samples off");
            assert!(worst <= HOP as f64, "click {click}: up to {worst} samples off");
        }
    }

    #[test]
    fn music_without_a_beat_is_not_trusted() {
        let mut seed = 7u32;
        let one: Vec<f32> = (0..30 * RATE)
            .map(|i| {
                seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (seed >> 16) as f32 / 65_536.0 * 0.1 * (1.0 + (i as f32 / 90_000.0).sin())
            })
            .collect();
        let song = [one.clone(), one];
        let beats: Vec<f64> = (0..56).map(|k| 0.3 + f64::from(k) * 0.5).collect();
        let trust = fit(&Onsets::of(&song, 0, song[0].len()), &beats, 0.3, 0.0, 29.0).map_or(0.0, |g| g.trust);
        assert!(trust < 0.5, "{trust}");
    }
}
