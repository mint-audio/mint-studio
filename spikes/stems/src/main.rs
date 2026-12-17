//! Stem split spike. Ported from Mint's `services/media-rs/src/stems/{mod,models}.rs` (same chunking, fades, FFT layout).
//! usage: stems-spike <demucs|roformer> <cuda|cpu> <pack> <track.wav> <out-dir> [threads] [overlap-step-percent]
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;

use anyhow::{bail, ensure, Context, Result};
use ort::ep::{cuda::ConvAlgorithmSearch, CUDA};
use ort::session::{builder::GraphOptimizationLevel, Session};
use ort::value::Tensor;
use rustfft::{num_complex::Complex32, Fft, FftPlanner};

const RATE: usize = 44_100;
const WINDOW: usize = 2048;
const HOP: usize = 441;
const FRAMES: usize = 801;
const BINS: usize = WINDOW / 2 + 1;
type Stereo = [Vec<f32>; 2];

fn said<T, E: std::fmt::Display>(r: Result<T, E>) -> Result<T> {
    r.map_err(|e| anyhow::anyhow!("{e}"))
}

enum Kind {
    Demucs,
    Roformer { window: Vec<f32>, forward: Arc<dyn Fft<f32>>, inverse: Arc<dyn Fft<f32>> },
}
struct Model {
    session: Session,
    kind: Kind,
}

impl Model {
    fn load(name: &str, provider: &str, pack: &Path, threads: usize) -> Result<Self> {
        let kind = match name {
            "demucs" => Kind::Demucs,
            "roformer" => {
                let mut plan = FftPlanner::new();
                Kind::Roformer {
                    window: (0..WINDOW).map(|i| 0.5 - 0.5 * (std::f32::consts::TAU * i as f32 / WINDOW as f32).cos()).collect(),
                    forward: plan.plan_fft_forward(WINDOW),
                    inverse: plan.plan_fft_inverse(WINDOW),
                }
            }
            _ => bail!("unknown model"),
        };
        let runtime = said(said(ort::init_from(pack.join("lib/libonnxruntime.so")))?.build())?;
        let mut session = said(said(Session::builder(&runtime))?.with_optimization_level(GraphOptimizationLevel::Level3))?;
        session = said(session.with_intra_threads(threads))?;
        if provider == "cuda" {
            session = said(session.with_execution_providers([CUDA::default()
                .with_conv1d_pad_to_nc1d(true)
                .with_conv_algorithm_search(ConvAlgorithmSearch::Heuristic)
                .build()
                .error_on_failure()]))?;
        }
        let session = said(session.commit_from_file(pack.join(format!("{name}.onnx"))))?;
        Ok(Self { session, kind })
    }
    fn size(&self) -> usize {
        match self.kind { Kind::Demucs => 343_980, Kind::Roformer { .. } => 8 * RATE }
    }
    fn fade(&self) -> usize {
        match self.kind { Kind::Demucs => self.size() / 4, Kind::Roformer { .. } => RATE * 4 / 5 }
    }
    fn run(&mut self, piece: &Stereo) -> Result<Vec<Stereo>> {
        let size = self.size();
        let session = &mut self.session;
        let ask = |session: &mut Session, name: &str, shape: Vec<i64>, data: Vec<f32>, out: &str| -> Result<Vec<f32>> {
            let input = said(Tensor::from_array((shape, data)))?;
            let found = said(session.run(ort::inputs![name => input]))?;
            let (_, data) = said(found[out].try_extract_tensor::<f32>())?;
            Ok(data.to_vec())
        };
        match &self.kind {
            Kind::Demucs => {
                let stems = ask(session, "mix", vec![1, 2, size as i64], piece.concat(), "stems")?;
                ensure!(stems.len() == 8 * size, "unexpected output");
                Ok(stems.chunks_exact(2 * size).map(|s| [s[..size].to_vec(), s[size..].to_vec()]).collect())
            }
            Kind::Roformer { window, forward, inverse } => {
                let mut spectrum = vec![0f32; 4 * BINS * FRAMES];
                for (c, sound) in piece.iter().enumerate() {
                    analyse(sound, window, forward, &mut spectrum[2 * c * BINS * FRAMES..][..2 * BINS * FRAMES]);
                }
                let found = ask(session, "mix_spec", vec![1, 4, BINS as i64, FRAMES as i64], spectrum, "stems_spec")?;
                ensure!(found.len() == 4 * BINS * FRAMES, "unexpected output");
                Ok(vec![[0, 1].map(|c| rebuild(&found[2 * c * BINS * FRAMES..][..2 * BINS * FRAMES], window, inverse, size))])
            }
        }
    }
}

fn analyse(sound: &[f32], window: &[f32], fft: &Arc<dyn Fft<f32>>, out: &mut [f32]) {
    let (real, imaginary) = out.split_at_mut(BINS * FRAMES);
    let last = sound.len() as isize - 1;
    let mut frame = vec![Complex32::default(); WINDOW];
    for at in 0..FRAMES {
        for (i, v) in frame.iter_mut().enumerate() {
            let mut from = ((at * HOP + i) as isize - (WINDOW / 2) as isize).abs();
            if from > last { from = 2 * last - from; }
            *v = Complex32::new(sound[from as usize] * window[i], 0.0);
        }
        fft.process(&mut frame);
        for bin in 0..BINS {
            real[bin * FRAMES + at] = frame[bin].re;
            imaginary[bin * FRAMES + at] = frame[bin].im;
        }
    }
}

fn rebuild(spectrum: &[f32], window: &[f32], fft: &Arc<dyn Fft<f32>>, size: usize) -> Vec<f32> {
    let (real, imaginary) = spectrum.split_at(BINS * FRAMES);
    let total = WINDOW + HOP * (FRAMES - 1);
    let (mut out, mut sum) = (vec![0f32; total], vec![0f32; total]);
    let mut frame = vec![Complex32::default(); WINDOW];
    for at in 0..FRAMES {
        for bin in 0..BINS {
            let v = Complex32::new(real[bin * FRAMES + at], imaginary[bin * FRAMES + at]);
            frame[bin] = v;
            if bin > 0 && bin < WINDOW / 2 { frame[WINDOW - bin] = v.conj(); }
        }
        frame[0].im = 0.0;
        frame[WINDOW / 2].im = 0.0;
        fft.process(&mut frame);
        for i in 0..WINDOW {
            out[at * HOP + i] += frame[i].re / WINDOW as f32 * window[i];
            sum[at * HOP + i] += window[i] * window[i];
        }
    }
    (0..size).map(|i| out[i + WINDOW / 2] / sum[i + WINDOW / 2].max(1e-6)).collect()
}

fn hear(model: &mut Model, song: &Stereo, step: usize) -> Result<Vec<Stereo>> {
    let size = model.size();
    let lead = size - step;
    let length = song[0].len();
    let mut out: Vec<Stereo> = Vec::new();
    let mut sum = vec![0f32; length];
    let fade: Vec<f32> = (0..size).map(|i| ((i.min(size - 1 - i) as f32 + 0.5) / model.fade() as f32).min(1.0)).collect();
    let mut start = -(lead as isize);
    while start < length as isize {
        let piece = [0, 1].map(|c: usize| {
            (0..size as isize).map(|i| usize::try_from(start + i).ok().and_then(|at| song[c].get(at)).copied().unwrap_or(0.0)).collect::<Vec<f32>>()
        });
        let found = model.run(&piece)?;
        out.resize_with(found.len(), || [vec![0f32; length], vec![0f32; length]]);
        for i in 0..size {
            let Ok(at) = usize::try_from(start + i as isize) else { continue };
            if at >= length { break; }
            for (o, f) in out.iter_mut().zip(&found) {
                o[0][at] += f[0][i] * fade[i];
                o[1][at] += f[1][i] * fade[i];
            }
            sum[at] += fade[i];
        }
        start += step as isize;
    }
    for ch in out.iter_mut().flatten() {
        for (s, w) in ch.iter_mut().zip(&sum) { *s /= w.max(1e-6); }
    }
    Ok(out)
}

// ---- synthetic track ----
struct Rng(u64);
impl Rng {
    fn next(&mut self) -> f32 {
        self.0 ^= self.0 << 13; self.0 ^= self.0 >> 7; self.0 ^= self.0 << 17;
        ((self.0 >> 40) as f32 / (1u64 << 24) as f32) * 2.0 - 1.0
    }
}

/// voice, drums, bass, rest (pad) ground truth; 120 bpm, A minor progression.
fn synth(seconds: usize) -> [Stereo; 4] {
    let n = seconds * RATE;
    let mut s: [Stereo; 4] = std::array::from_fn(|_| [vec![0f32; n], vec![0f32; n]]);
    let mut rng = Rng(0x9E3779B97F4A7C15);
    let beat = RATE / 2;
    let roots = [55.0f32, 43.65, 49.0, 41.2];
    let melody = [220.0f32, 261.6, 329.6, 293.7, 246.9, 220.0, 196.0, 261.6];
    let (mut ph_b, mut ph_v, mut vib) = (0f32, 0f32, 0f32);
    let mut pad_ph = [0f32; 3];
    let mut hat_env = 0f32;
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let b = i / beat;
        let pos = (i % beat) as f32 / RATE as f32;
        let bar = b / 4;
        let root = roots[bar % 4];
        // bass: saw-ish filtered, plucked per beat
        ph_b = (ph_b + root / RATE as f32).fract();
        let bass = ((ph_b * std::f32::consts::TAU).sin() + 0.3 * (ph_b * 2.0 * std::f32::consts::TAU).sin()) * (-pos * 4.0).exp() * 0.35;
        // kick on every beat, snare on 2 and 4, hats on 8ths
        let kick = if true { (std::f32::consts::TAU * (50.0 * pos + 40.0 * (1.0 - (-pos * 30.0).exp()) / 30.0)).sin() * (-pos * 12.0).exp() * 0.6 } else { 0.0 };
        let snare = if b % 2 == 1 { rng.next() * (-pos * 18.0).exp() * 0.4 } else { 0.0 };
        let epos = (i % (beat / 2)) as f32 / RATE as f32;
        if i % (beat / 2) == 0 { hat_env = 1.0; }
        hat_env *= 0.9993;
        let hat = rng.next() * (-epos * 60.0).exp() * 0.12;
        let _ = hat_env;
        let drums = kick + snare + hat;
        // voice: harmonic stack with vibrato and syllable envelope, one note per beat/2
        let note = melody[(i / (beat * 2 / 2)) % melody.len()] * (if bar % 4 >= 2 { 1.5 } else { 1.0 });
        vib += 5.5 / RATE as f32;
        let f = note * (1.0 + 0.012 * (vib * std::f32::consts::TAU).sin());
        ph_v = (ph_v + f / RATE as f32).fract();
        let env = ((t * 1.0 * std::f32::consts::PI).sin()).abs().powf(0.3) * 0.9;
        let mut v = 0.0;
        for h in 1..12 { v += (ph_v * h as f32 * std::f32::consts::TAU).sin() / h as f32 * (-((h as f32 * f - 800.0) / 900.0).powi(2)).exp().max(0.1); }
        let voice = v * 0.22 * env;
        // pad: triad
        let mut pad = 0.0;
        for (k, mult) in [1.0f32, 1.189, 1.498].iter().enumerate() {
            pad_ph[k] = (pad_ph[k] + root * 4.0 * mult / RATE as f32).fract();
            pad += (pad_ph[k] * std::f32::consts::TAU).sin() * 0.06;
        }
        let pan = 0.5 + 0.2 * (t * 0.3).sin();
        s[0][0][i] = voice; s[0][1][i] = voice;
        s[1][0][i] = drums * (1.0 - 0.2 * pan); s[1][1][i] = drums * (0.8 + 0.2 * pan);
        s[2][0][i] = bass; s[2][1][i] = bass;
        s[3][0][i] = pad * (1.0 - pan); s[3][1][i] = pad * pan;
    }
    s
}

fn write_wav(path: &Path, s: &Stereo) -> Result<()> {
    let spec = hound::WavSpec { channels: 2, sample_rate: RATE as u32, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec)?;
    for i in 0..s[0].len() {
        for c in 0..2 { w.write_sample((s[c][i].clamp(-1.0, 1.0) * 32767.0) as i16)?; }
    }
    w.finalize()?;
    Ok(())
}
fn read_wav(path: &Path) -> Result<Stereo> {
    let mut r = hound::WavReader::open(path)?;
    ensure!(r.spec().channels == 2 && r.spec().sample_rate as usize == RATE, "need 44.1k stereo");
    let mut out = [Vec::new(), Vec::new()];
    for (i, v) in r.samples::<i16>().enumerate() { out[i % 2].push(v? as f32 / 32768.0); }
    Ok(out)
}

fn energy(s: &Stereo) -> f64 { s.iter().flatten().map(|v| (*v as f64).powi(2)).sum::<f64>() / (2 * s[0].len()) as f64 }
fn rms_db(s: &Stereo) -> f64 { 10.0 * energy(s).max(1e-20).log10() }
fn corr(a: &Stereo, b: &Stereo) -> f64 {
    let (mut ab, mut aa, mut bb) = (0f64, 0f64, 0f64);
    for c in 0..2 { for (x, y) in a[c].iter().zip(&b[c]) { ab += (*x * *y) as f64; aa += (*x * *x) as f64; bb += (*y * *y) as f64; } }
    ab / (aa * bb).sqrt().max(1e-20)
}
fn sub(a: &Stereo, b: &Stereo) -> Stereo { [0, 1].map(|c: usize| a[c].iter().zip(&b[c]).map(|(x, y)| x - y).collect()) }

fn rss_kb(key: &str) -> u64 {
    std::fs::read_to_string("/proc/self/status").ok().and_then(|t| t.lines().find(|l| l.starts_with(key)).and_then(|l| l.split_whitespace().nth(1)?.parse().ok())).unwrap_or(0)
}

fn main() -> Result<()> {
    let a: Vec<String> = std::env::args().collect();
    if a.len() < 6 { bail!("usage: stems-spike <demucs|roformer|gen> <cuda|cpu> <pack> <track.wav> <out-dir> [threads] [step%]"); }
    let (name, provider, pack, track, out_dir) = (&a[1], &a[2], Path::new(&a[3]), Path::new(&a[4]), Path::new(&a[5]));
    if name == "gen" {
        let mut truth = synth(180);
        for t in truth.iter_mut() { for ch in t.iter_mut() { for v in ch.iter_mut() { *v *= 0.5; } } }
        let mix: Stereo = [0, 1].map(|c: usize| (0..truth[0][0].len()).map(|i| truth.iter().map(|t| t[c][i]).sum::<f32>()).collect());
        write_wav(track, &mix)?;
        std::fs::create_dir_all(out_dir)?;
        for (n, t) in ["voice", "drums", "bass", "rest"].iter().zip(&truth) { write_wav(&out_dir.join(format!("truth_{n}.wav")), t)?; }
        println!("generated {} s, mix peak {:.3}", 180, mix.iter().flatten().fold(0f32, |m, v| m.max(v.abs())));
        return Ok(());
    }
    let threads: usize = a.get(6).and_then(|v| v.parse().ok()).unwrap_or(6);
    let step_pct: usize = a.get(7).and_then(|v| v.parse().ok()).unwrap_or(75);
    std::fs::create_dir_all(out_dir)?;

    // VRAM sampler (whole-GPU used memory; WSL does not report per-process)
    let stop = Arc::new(AtomicBool::new(false));
    let peak = Arc::new(AtomicU64::new(0));
    let base = Arc::new(AtomicU64::new(0));
    let sampler = {
        let (stop, peak, base) = (stop.clone(), peak.clone(), base.clone());
        std::thread::spawn(move || {
            while !stop.load(Ordering::Relaxed) {
                if let Ok(o) = std::process::Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader,nounits"]).output() {
                    if let Ok(v) = String::from_utf8_lossy(&o.stdout).trim().parse::<u64>() {
                        let _ = base.compare_exchange(0, v, Ordering::Relaxed, Ordering::Relaxed);
                        peak.fetch_max(v, Ordering::Relaxed);
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(150));
            }
        })
    };
    std::thread::sleep(std::time::Duration::from_millis(400));

    let song = read_wav(track)?;
    let secs = song[0].len() as f64 / RATE as f64;
    let t = Instant::now();
    let mut model = Model::load(name, provider, pack, threads).context("load")?;
    let load = t.elapsed().as_secs_f64();
    let size = model.size();
    let step = size * step_pct / 100;
    let silence_piece: Stereo = [song[0][..size].to_vec(), song[1][..size].to_vec()];
    let t = Instant::now();
    model.run(&silence_piece)?;
    let first = t.elapsed().as_secs_f64();
    let t = Instant::now();
    model.run(&silence_piece)?;
    let second = t.elapsed().as_secs_f64();
    let mut times = vec![];
    let mut found = vec![];
    for _ in 0..2 {
        let t = Instant::now();
        found = hear(&mut model, &song, step)?;
        times.push(t.elapsed().as_secs_f64());
    }
    let ram_peak = rss_kb("VmHWM:") as f64 / 1024.0;
    stop.store(true, Ordering::Relaxed);
    sampler.join().ok();
    let vram = peak.load(Ordering::Relaxed).saturating_sub(base.load(Ordering::Relaxed));

    let steady = times[1];
    println!("RESULT model={name} provider={provider} threads={threads} step={step_pct}% track={secs:.1}s chunks={}", (song[0].len() + size - step) / step + 1);
    println!("RESULT load={load:.2}s first_chunk={first:.2}s second_chunk={second:.3}s split_run1={:.2}s split_steady={steady:.2}s rtf={:.1}x", times[0], secs / steady);
    println!("RESULT peak_ram={ram_peak:.0}MiB peak_vram_delta={vram}MiB");

    // verification
    let truth: Vec<Stereo> = ["voice", "drums", "bass", "rest"].iter().map(|n| read_wav(&out_dir.join(format!("truth_{n}.wav")))).collect::<Result<_>>().unwrap_or_default();
    let (voice, drums, bass, rest) = if name == "demucs" {
        let [d, b, o, v] = <[Stereo; 4]>::try_from(found).map_err(|_| anyhow::anyhow!("bad stem count"))?;
        let mut raw_sum = d.clone();
        for s in [&b, &o, &v] { for c in 0..2 { for (x, y) in raw_sum[c].iter_mut().zip(&s[c]) { *x += *y; } } }
        let err = energy(&sub(&raw_sum, &song));
        println!("RESULT raw_sum_snr_db={:.1} (sum of 4 raw model stems vs input)", 10.0 * (energy(&song) / err.max(1e-20)).log10());
        let rest = sub(&sub(&sub(&song, &v), &d), &b);
        (v, d, b, rest)
    } else {
        let v = found.pop().context("no voice")?;
        let z = sub(&song, &v);
        (v, z.clone(), z.clone(), z)
    };
    let stems = [("voice", &voice), ("drums", &drums), ("bass", &bass), ("rest", &rest)];
    let sum = [0, 1].map(|c: usize| (0..song[0].len()).map(|i| stems.iter().map(|s| s.1[c][i]).sum::<f32>()).collect::<Vec<_>>());
    if name == "demucs" { println!("RESULT sum_vs_input_max_abs_err={:.2e}", sub(&sum, &song).iter().flatten().fold(0f32, |m, v| m.max(v.abs()))); }
    println!("RESULT input_rms_db={:.1}", rms_db(&song));
    for (i, (n, s)) in stems.iter().enumerate() {
        let c = truth.get(i).map(|t| corr(s, t)).unwrap_or(f64::NAN);
        println!("RESULT stem={n} rms_db={:.1} corr_with_synthetic_truth={c:.3}", rms_db(s));
        write_wav(&out_dir.join(format!("{name}_{provider}_{n}.wav")), s)?;
    }
    Ok(())
}
