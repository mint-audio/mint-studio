//! ITU-R BS.1770-4 loudness: K-weighted, gated integrated loudness, 4x oversampled true peak, and the suggested deck gain.
use mint_studio_stems::audio::Stereo;

/// Default `target_lufs`.
pub const DEFAULT_TARGET_LUFS: f64 = -10.0;
/// `true_peak_db` of digital silence.
pub const SILENT_PEAK_DB: f64 = -200.0;
const ABSOLUTE_GATE: f64 = -70.0;
const RELATIVE_GATE: f64 = -10.0;

/// What `loudness` measures of the PCM; the target and gain are added from the options.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Measured {
    /// `None` when no 400 ms block passes the absolute gate.
    pub integrated_lufs: Option<f64>,
    pub true_peak_db: f64,
}

/// Suggested gain to bring a track to `target`: never boosts peaks past −1 dBTP, clamped to −24…+12 dB.
pub fn gain_db(integrated: Option<f64>, true_peak_db: f64, target: f64) -> Option<f64> {
    let mut d = target - integrated?;
    if d > 0.0 {
        d = d.min((-1.0 - true_peak_db).max(0.0));
    }
    Some(d.clamp(-24.0, 12.0))
}

pub fn measure(pcm: &Stereo, sample_rate: u32) -> Measured {
    Measured { integrated_lufs: integrated(pcm, sample_rate), true_peak_db: true_peak_db(pcm) }
}

#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

/// The two K-weighting stages (pre-filter shelf and RLB high-pass) designed for any rate; at 48 kHz they are the
/// coefficients printed in BS.1770-4.
fn k_weighting(sample_rate: u32) -> [Biquad; 2] {
    let fs = f64::from(sample_rate);
    let (f0, gain, q) = (1681.974_450_955_533, 3.999_843_853_973_347, 0.707_175_236_955_419_6);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let vh = 10f64.powf(gain / 20.0);
    let vb = vh.powf(0.499_666_774_154_541_6);
    let a0 = 1.0 + k / q + k * k;
    let shelf = Biquad {
        b: [(vh + vb * k / q + k * k) / a0, 2.0 * (k * k - vh) / a0, (vh - vb * k / q + k * k) / a0],
        a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0],
        z: [0.0; 2],
    };
    let (f0, q) = (38.135_470_876_024_44, 0.500_327_037_323_877_3);
    let k = (std::f64::consts::PI * f0 / fs).tan();
    let a0 = 1.0 + k / q + k * k;
    let high_pass = Biquad { b: [1.0, -2.0, 1.0], a: [2.0 * (k * k - 1.0) / a0, (1.0 - k / q + k * k) / a0], z: [0.0; 2] };
    [shelf, high_pass]
}

fn block_loudness(power: f64) -> f64 {
    -0.691 + 10.0 * power.log10()
}

/// Gated integrated loudness of the stereo PCM (channel weights 1): 400 ms blocks every 100 ms, the −70 LUFS absolute gate,
/// then the gate 10 LU below the loudness of the blocks that passed it.
pub fn integrated(pcm: &Stereo, sample_rate: u32) -> Option<f64> {
    let frames = pcm[0].len();
    // Mean square of the K-weighted signal per 100 ms step, summed over both channels.
    let steps = frames * 10 / sample_rate as usize;
    let mut step_power = vec![0.0f64; steps];
    for channel in pcm {
        let mut filters = k_weighting(sample_rate);
        let mut sums = vec![0.0f64; steps];
        let (mut step, mut next) = (0, step_end(0, sample_rate));
        for (i, &x) in channel.iter().take(step_start(steps, sample_rate)).enumerate() {
            while i >= next {
                step += 1;
                next = step_end(step, sample_rate);
            }
            let shelved = filters[0].run(f64::from(x));
            let y = filters[1].run(shelved);
            sums[step] += y * y;
        }
        for (s, sum) in sums.iter().enumerate() {
            step_power[s] += sum / (step_end(s, sample_rate) - step_start(s, sample_rate)) as f64;
        }
    }
    let blocks: Vec<f64> = step_power.windows(4).map(|w| w.iter().sum::<f64>() / 4.0).collect();
    let absolute: Vec<f64> = blocks.iter().copied().filter(|&p| p > 0.0 && block_loudness(p) > ABSOLUTE_GATE).collect();
    if absolute.is_empty() {
        return None;
    }
    let gate = block_loudness(absolute.iter().sum::<f64>() / absolute.len() as f64) + RELATIVE_GATE;
    let relative: Vec<f64> = absolute.iter().copied().filter(|&p| block_loudness(p) > gate).collect();
    let loudness = block_loudness(relative.iter().sum::<f64>() / relative.len().max(1) as f64);
    Some(loudness.min(10.0))
}

fn step_start(step: usize, sample_rate: u32) -> usize {
    step * sample_rate as usize / 10
}

fn step_end(step: usize, sample_rate: u32) -> usize {
    step_start(step + 1, sample_rate)
}

/// The 48-tap, four-phase interpolation filter of BS.1770-4 Annex 2.
const PHASES: [[f64; 12]; 4] = [
    [0.001_708_984_375, 0.010_986_328_125, -0.019_653_320_312_5, 0.033_203_125, -0.059_448_242_187_5, 0.137_329_101_562_5, 0.972_167_968_75, -0.102_294_921_875, 0.047_607_421_875, -0.026_611_328_125, 0.014_892_578_125, -0.008_300_781_25],
    [-0.029_174_804_687_5, 0.029_296_875, -0.051_757_812_5, 0.089_111_328_125, -0.166_503_906_25, 0.465_087_890_625, 0.779_785_156_25, -0.200_317_382_812_5, 0.101_562_5, -0.058_227_539_062_5, 0.033_081_054_687_5, -0.018_920_898_437_5],
    [-0.018_920_898_437_5, 0.033_081_054_687_5, -0.058_227_539_062_5, 0.101_562_5, -0.200_317_382_812_5, 0.779_785_156_25, 0.465_087_890_625, -0.166_503_906_25, 0.089_111_328_125, -0.051_757_812_5, 0.029_296_875, -0.029_174_804_687_5],
    [-0.008_300_781_25, 0.014_892_578_125, -0.026_611_328_125, 0.047_607_421_875, -0.102_294_921_875, 0.972_167_968_75, 0.137_329_101_562_5, -0.059_448_242_187_5, 0.033_203_125, -0.019_653_320_312_5, 0.010_986_328_125, 0.001_708_984_375],
];

/// Highest absolute value of either channel after 4x oversampling, in dBTP; `SILENT_PEAK_DB` for digital silence.
pub fn true_peak_db(pcm: &Stereo) -> f64 {
    // Each phase reversed, so an output is the dot product with the last twelve inputs in time order.
    let reversed = PHASES.map(|mut phase| {
        phase.reverse();
        phase.map(|h| h as f32)
    });
    let mut peak = 0.0f32;
    for channel in pcm {
        peak = channel.iter().fold(peak, |m, x| m.max(x.abs()));
        // The last twelve inputs, written twice so `ring[at..at + 12]` is them in time order. It starts as zeros before
        // the start, and twelve zeros after the end let the last peaks through too.
        let mut ring = [0.0f32; 24];
        let mut at = 0;
        for x in channel.iter().copied().chain(std::iter::repeat_n(0.0, 12)) {
            ring[at] = x;
            ring[at + 12] = x;
            at = (at + 1) % 12;
            let window = &ring[at..at + 12];
            for phase in &reversed {
                let y: f32 = phase.iter().zip(window).map(|(h, x)| h * x).sum();
                peak = peak.max(y.abs());
            }
        }
    }
    let peak = f64::from(peak);
    if peak == 0.0 {
        SILENT_PEAK_DB
    } else {
        (20.0 * peak.log10()).clamp(SILENT_PEAK_DB, 30.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_k_weighting_at_48k_matches_the_printed_coefficients() {
        let [shelf, high_pass] = k_weighting(48_000);
        let printed_shelf = ([1.535_124_859_586_97, -2.691_696_189_406_38, 1.198_392_810_852_85], [-1.690_659_293_182_41, 0.732_480_774_215_85]);
        for (got, want) in shelf.b.iter().zip(printed_shelf.0).chain(shelf.a.iter().zip(printed_shelf.1)) {
            assert!((got - want).abs() < 1e-9, "{got} {want}");
        }
        for (got, want) in high_pass.a.iter().zip([-1.990_047_454_833_98, 0.990_072_250_366_21]) {
            assert!((got - want).abs() < 1e-9, "{got} {want}");
        }
    }

    /// The filter over a copy padded with eleven zeros before and twelve after: what the streaming version must equal.
    fn padded_true_peak(channel: &[f32]) -> f32 {
        let padded: Vec<f32> = std::iter::repeat_n(0.0, 11).chain(channel.iter().copied()).chain(std::iter::repeat_n(0.0, 12)).collect();
        let mut peak = channel.iter().fold(0.0f32, |m, x| m.max(x.abs()));
        for window in padded.windows(12) {
            for phase in PHASES {
                let y: f32 = phase.iter().rev().zip(window).map(|(h, x)| *h as f32 * x).sum();
                peak = peak.max(y.abs());
            }
        }
        peak
    }

    #[test]
    fn the_streamed_true_peak_equals_the_padded_filter_at_both_edges() {
        // Full-scale samples at the very start and end, where the padding matters, and an inter-sample peak between.
        let mut channel: Vec<f32> = (0..2000).map(|i| (std::f64::consts::TAU * 11_025.0 * (i as f64 + 0.5) / 44_100.0).sin() as f32 * 0.7).collect();
        channel[0] = 1.0;
        channel[1999] = -1.0;
        let want = f64::from(padded_true_peak(&channel));
        assert!(want > 1.0, "{want}");
        assert_eq!(true_peak_db(&[channel.clone(), vec![0.0; channel.len()]]), 20.0 * want.log10());
        for length in [1, 5, 12, 13] {
            let short: Vec<f32> = (0..length).map(|i| if i % 2 == 0 { 0.9 } else { -0.9 }).collect();
            assert_eq!(true_peak_db(&[short.clone(), short.clone()]), 20.0 * f64::from(padded_true_peak(&short)).log10(), "{length}");
        }
    }

    #[test]
    fn the_gain_never_pushes_peaks_over_minus_one() {
        assert_eq!(gain_db(Some(-14.0), -6.0, -10.0), Some(4.0));
        assert_eq!(gain_db(Some(-14.0), -2.0, -10.0), Some(1.0));
        assert_eq!(gain_db(Some(-14.0), 0.5, -10.0), Some(0.0));
        assert_eq!(gain_db(Some(-6.0), 0.5, -10.0), Some(-4.0));
        assert_eq!(gain_db(Some(-60.0), -50.0, -10.0), Some(12.0));
        assert_eq!(gain_db(Some(20.0), 0.0, -10.0), Some(-24.0));
        assert_eq!(gain_db(None, -200.0, -10.0), None);
    }
}
