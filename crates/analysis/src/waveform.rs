//! Waveform data v2 (`docs/analysis.md`): `MSWF` files with a full-mix kind (peak, rms and three band peaks) and a
//! per-stem kind (peak and rms of voice, drums, bass and rest), 100 bins a second plus an overview of at most 1024 bins.
use mint_studio_stems::audio::Stereo;

pub const MAGIC: [u8; 4] = *b"MSWF";
pub const VERSION: u16 = 2;
pub const BINS_PER_SECOND: u32 = 100;
pub const MAX_OVERVIEW_BINS: u32 = 1024;
pub const HEADER_BYTES: usize = 32;
/// Crossovers between the low, mid and high lanes, in Hz.
pub const LOW_MID_HZ: f64 = 200.0;
pub const MID_HIGH_HZ: f64 = 2000.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Mix,
    Stems,
}

impl Kind {
    pub fn code(self) -> u8 {
        match self {
            Kind::Mix => 0,
            Kind::Stems => 1,
        }
    }

    pub fn lanes(self) -> u8 {
        match self {
            Kind::Mix => 5,
            Kind::Stems => 8,
        }
    }
}

/// The parsed fixed header of a waveform file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Header {
    pub kind: Kind,
    pub detail_bins: u32,
    pub overview_bins: u32,
    pub sample_rate: u32,
    pub frames: u64,
}

pub fn detail_bins(frames: u64, sample_rate: u32) -> u32 {
    (frames * u64::from(BINS_PER_SECOND)).div_ceil(u64::from(sample_rate)) as u32
}

/// The header of a well-formed file of `kind`; `None` for anything else, including a file of the wrong size.
pub fn parse(bytes: &[u8], kind: Kind) -> Option<Header> {
    let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().expect("four bytes"));
    if bytes.len() < HEADER_BYTES || bytes[0..4] != MAGIC || u16::from_le_bytes([bytes[4], bytes[5]]) != VERSION {
        return None;
    }
    if bytes[6] != kind.code() || bytes[7] != kind.lanes() || f32::from_le_bytes(bytes[12..16].try_into().ok()?) != BINS_PER_SECOND as f32 {
        return None;
    }
    let header = Header {
        kind,
        detail_bins: u32_at(8),
        overview_bins: u32_at(16),
        sample_rate: u32_at(20),
        frames: u64::from_le_bytes(bytes[24..32].try_into().ok()?),
    };
    let consistent = header.sample_rate > 0
        && header.detail_bins == detail_bins(header.frames, header.sample_rate)
        && header.overview_bins == header.detail_bins.min(MAX_OVERVIEW_BINS)
        && bytes.len() == HEADER_BYTES + usize::from(kind.lanes()) * (header.detail_bins as usize + header.overview_bins as usize);
    consistent.then_some(header)
}

/// Peak and mean square per detail bin of one signal.
struct Bins {
    sample_rate: u64,
    peak: Vec<f32>,
    square: Vec<f64>,
    count: Vec<u32>,
}

impl Bins {
    fn new(sample_rate: u32) -> Self {
        Self { sample_rate: u64::from(sample_rate), peak: Vec::new(), square: Vec::new(), count: Vec::new() }
    }

    fn push(&mut self, frame: u64, value: f32) {
        let bin = (frame * u64::from(BINS_PER_SECOND) / self.sample_rate) as usize;
        if bin >= self.peak.len() {
            self.peak.resize(bin + 1, 0.0);
            self.square.resize(bin + 1, 0.0);
            self.count.resize(bin + 1, 0);
        }
        self.peak[bin] = self.peak[bin].max(value.abs());
        self.square[bin] += f64::from(value) * f64::from(value);
        self.count[bin] += 1;
    }

    fn peaks(&self, bins: usize) -> Vec<f64> {
        (0..bins).map(|b| self.peak.get(b).map_or(0.0, |&p| f64::from(p))).collect()
    }

    fn rms(&self, bins: usize) -> Vec<f64> {
        (0..bins)
            .map(|b| match self.count.get(b) {
                Some(&n) if n > 0 => (self.square[b] / f64::from(n)).sqrt(),
                _ => 0.0,
            })
            .collect()
    }
}

/// A lane's unquantised detail values and whether it is an rms lane.
struct Lane {
    values: Vec<f64>,
    rms: bool,
}

fn level(value: f64) -> u8 {
    (value.clamp(0.0, 1.0) * 255.0).round() as u8
}

fn encode(kind: Kind, sample_rate: u32, frames: u64, lanes: &[Lane]) -> Vec<u8> {
    debug_assert_eq!(lanes.len(), usize::from(kind.lanes()));
    let detail = detail_bins(frames, sample_rate);
    let overview = detail.min(MAX_OVERVIEW_BINS);
    let (d, o) = (detail as usize, overview as usize);
    let mut out = Vec::with_capacity(HEADER_BYTES + lanes.len() * (d + o));
    out.extend_from_slice(&MAGIC);
    out.extend_from_slice(&VERSION.to_le_bytes());
    out.push(kind.code());
    out.push(kind.lanes());
    out.extend_from_slice(&detail.to_le_bytes());
    out.extend_from_slice(&(BINS_PER_SECOND as f32).to_le_bytes());
    out.extend_from_slice(&overview.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&frames.to_le_bytes());
    for lane in lanes {
        out.extend(lane.values.iter().map(|&v| level(v)));
    }
    for lane in lanes {
        for i in 0..o {
            let range = &lane.values[i * d / o..(i + 1) * d / o];
            let value = if lane.rms {
                (range.iter().map(|v| v * v).sum::<f64>() / range.len().max(1) as f64).sqrt()
            } else {
                range.iter().copied().fold(0.0, f64::max)
            };
            out.push(level(value));
        }
    }
    out
}

/// A 2nd-order Butterworth section (RBJ cookbook); two in series are a 4th-order Linkwitz–Riley filter.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    z: [f64; 2],
}

impl Biquad {
    fn new(sample_rate: u32, hz: f64, high_pass: bool) -> Self {
        let w = std::f64::consts::TAU * hz / f64::from(sample_rate);
        let alpha = w.sin() / (2.0 * std::f64::consts::FRAC_1_SQRT_2);
        let cos = w.cos();
        let a0 = 1.0 + alpha;
        let b = if high_pass { [(1.0 + cos) / 2.0, -(1.0 + cos), (1.0 + cos) / 2.0] } else { [(1.0 - cos) / 2.0, 1.0 - cos, (1.0 - cos) / 2.0] };
        Self { b: b.map(|v| v / a0), a: [-2.0 * cos / a0, (1.0 - alpha) / a0], z: [0.0; 2] }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.z[0];
        self.z[0] = self.b[1] * x - self.a[0] * y + self.z[1];
        self.z[1] = self.b[2] * x - self.a[1] * y;
        y
    }
}

struct LinkwitzRiley([Biquad; 2]);

impl LinkwitzRiley {
    fn new(sample_rate: u32, hz: f64, high_pass: bool) -> Self {
        let section = Biquad::new(sample_rate, hz, high_pass);
        Self([section, section])
    }

    fn run(&mut self, x: f64) -> f64 {
        let first = self.0[0].run(x);
        self.0[1].run(first)
    }
}

/// The mix file (kind 0) of decoded PCM: lanes peak, rms, low_peak, mid_peak, high_peak of the mono sum.
pub fn mix(pcm: &Stereo, sample_rate: u32) -> Vec<u8> {
    let mut full = Bins::new(sample_rate);
    let mut bands = [Bins::new(sample_rate), Bins::new(sample_rate), Bins::new(sample_rate)];
    let mut low = LinkwitzRiley::new(sample_rate, LOW_MID_HZ, false);
    let (mut mid_high_pass, mut mid_low_pass) = (LinkwitzRiley::new(sample_rate, LOW_MID_HZ, true), LinkwitzRiley::new(sample_rate, MID_HIGH_HZ, false));
    let mut high = LinkwitzRiley::new(sample_rate, MID_HIGH_HZ, true);
    for (frame, (l, r)) in pcm[0].iter().zip(&pcm[1]).enumerate() {
        let frame = frame as u64;
        let mono = (l + r) * 0.5;
        full.push(frame, mono);
        let x = f64::from(mono);
        bands[0].push(frame, low.run(x) as f32);
        bands[1].push(frame, mid_low_pass.run(mid_high_pass.run(x)) as f32);
        bands[2].push(frame, high.run(x) as f32);
    }
    let frames = pcm[0].len() as u64;
    let bins = detail_bins(frames, sample_rate) as usize;
    let mut lanes = vec![Lane { values: full.peaks(bins), rms: false }, Lane { values: full.rms(bins), rms: true }];
    lanes.extend(bands.iter().map(|band| Lane { values: band.peaks(bins), rms: false }));
    encode(Kind::Mix, sample_rate, frames, &lanes)
}

/// Builds the stems file (kind 1) from the mono sums of voice, drums, bass and rest, frame by frame.
pub struct StemsBuilder {
    sample_rate: u32,
    frames: u64,
    stems: [Bins; 4],
}

impl StemsBuilder {
    pub fn new(sample_rate: u32) -> Self {
        Self { sample_rate, frames: 0, stems: std::array::from_fn(|_| Bins::new(sample_rate)) }
    }

    /// Adds `value` (a stem's mono sum) at `frame` of stem `stem` (0 voice, 1 drums, 2 bass, 3 rest).
    pub fn push(&mut self, stem: usize, frame: u64, value: f32) {
        self.stems[stem].push(frame, value);
        self.frames = self.frames.max(frame + 1);
    }

    pub fn finish(self) -> Vec<u8> {
        let bins = detail_bins(self.frames, self.sample_rate) as usize;
        let lanes: Vec<Lane> = self.stems.iter().flat_map(|stem| [Lane { values: stem.peaks(bins), rms: false }, Lane { values: stem.rms(bins), rms: true }]).collect();
        encode(Kind::Stems, self.sample_rate, self.frames, &lanes)
    }
}
