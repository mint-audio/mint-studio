//! Mint Studio audio latency spike. `cargo run --release -- help`.
mod stretch;
#[cfg(windows)]
mod wasapi;

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, Device, Error, ErrorKind, FromSample, Host, HostId, OutputCallbackInfo, SampleFormat, SizedSample, StreamConfig, SupportedBufferSize};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering::Relaxed};
use std::sync::Arc;
use std::time::{Duration, Instant};

const CAP: usize = 1 << 20;
const CLICK_EVERY_S: f64 = 0.5;

struct Log {
    start: Instant,
    t: Vec<AtomicU64>,      // callback wall time, ns since start
    frames: Vec<AtomicU64>, // frames per callback
    lat: Vec<AtomicU64>,    // reported playback - callback, ns
    n: AtomicUsize,
    xruns: AtomicUsize,
    errors: AtomicUsize,
    clicks: Vec<AtomicU64>, // wall ns when a click's first frame is written
    nclicks: AtomicUsize,
}
impl Log {
    fn new(start: Instant) -> Arc<Self> {
        let v = |n| (0..n).map(|_| AtomicU64::new(0)).collect::<Vec<_>>();
        Arc::new(Log { start, t: v(CAP), frames: v(CAP), lat: v(CAP), n: AtomicUsize::new(0), xruns: AtomicUsize::new(0), errors: AtomicUsize::new(0), clicks: v(4096), nclicks: AtomicUsize::new(0) })
    }
}

fn stats(v: &mut [f64]) -> (f64, f64, f64, f64, f64) {
    if v.is_empty() {
        return (0.0, 0.0, 0.0, 0.0, 0.0);
    }
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = v.iter().sum::<f64>() / v.len() as f64;
    let sd = (v.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / v.len() as f64).sqrt();
    (v[v.len() / 2], mean, sd, v[(v.len() as f64 * 0.99) as usize], v[v.len() - 1])
}

fn make_wav(path: &str) {
    if std::path::Path::new(path).exists() {
        return;
    }
    std::fs::create_dir_all("data").unwrap();
    let spec = hound::WavSpec { channels: 2, sample_rate: 44100, bits_per_sample: 16, sample_format: hound::SampleFormat::Int };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    let mut x = 12345u32;
    for i in 0..44100 * 4 {
        let t = i as f32 / 44100.0;
        let beat = (t * 2.0).fract();
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        let kick = (-beat * 18.0).exp() * (2.0 * std::f32::consts::PI * (50.0 + 100.0 * (-beat * 30.0).exp()) * t).sin();
        let hat = if (t * 4.0).fract() < 0.05 { (x as f32 / u32::MAX as f32 - 0.5) * 0.3 } else { 0.0 };
        let pad = 0.1 * (2.0 * std::f32::consts::PI * 220.0 * t).sin() + 0.08 * (2.0 * std::f32::consts::PI * 277.2 * t).sin();
        let s = ((kick * 0.6 + hat + pad) * 20000.0) as i16;
        w.write_sample(s).unwrap();
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

fn load_wav(path: &str) -> Arc<Vec<f32>> {
    make_wav(path);
    let mut r = hound::WavReader::open(path).unwrap();
    Arc::new(r.samples::<i16>().map(|s| s.unwrap() as f32 / 32768.0).collect())
}

struct Synth {
    rate: f32,
    ch: usize,
    frame: u64,
    wav: Arc<Vec<f32>>,
    clicks_only: bool,
    log: Arc<Log>,
}
impl Synth {
    fn fill<T: SizedSample + FromSample<f32>>(&mut self, data: &mut [T]) {
        let click_period = (CLICK_EVERY_S * self.rate as f64) as u64;
        let now_ns = self.log.start.elapsed().as_nanos() as u64;
        for (k, f) in data.chunks_mut(self.ch).enumerate() {
            let fr = self.frame + k as u64;
            let in_click = fr % click_period;
            let mut s = 0.0;
            if in_click < (0.005 * self.rate) as u64 {
                if in_click == 0 {
                    let i = self.log.nclicks.load(Relaxed);
                    if i < 4096 {
                        self.log.clicks[i].store(now_ns + (k as f64 / self.rate as f64 * 1e9) as u64, Relaxed);
                        self.log.nclicks.store(i + 1, Relaxed);
                    }
                }
                s += 0.8 * (-(in_click as f32) / (0.001 * self.rate)).exp() * (2.0 * std::f32::consts::PI * 2000.0 * in_click as f32 / self.rate).sin().signum();
            }
            let (mut l, mut r) = (s, s);
            if !self.clicks_only {
                let sine = 0.1 * (2.0 * std::f32::consts::PI * 440.0 * (fr as f32 / self.rate)).sin();
                let frames = self.wav.len() / 2;
                let wi = ((fr as f64 * 44100.0 / self.rate as f64) as usize) % frames;
                l += sine + 0.3 * self.wav[wi * 2];
                r += sine + 0.3 * self.wav[wi * 2 + 1];
            }
            for (c, o) in f.iter_mut().enumerate() {
                *o = T::from_sample(if c == 0 { l } else if c == 1 { r } else { 0.0 });
            }
        }
        self.frame += (data.len() / self.ch) as u64;
    }
}

fn build_out<T: SizedSample + FromSample<f32>>(dev: &Device, cfg: StreamConfig, synth: Synth, log: Arc<Log>) -> Result<cpal::Stream, Error> {
    let mut synth = synth;
    let l2 = log.clone();
    let ch = cfg.channels as usize;
    dev.build_output_stream(
        cfg,
        move |data: &mut [T], info: &OutputCallbackInfo| {
            let t = log.start.elapsed().as_nanos() as u64;
            let i = log.n.load(Relaxed);
            if i < CAP {
                let ts = info.timestamp();
                log.t[i].store(t, Relaxed);
                log.frames[i].store((data.len() / ch) as u64, Relaxed);
                log.lat[i].store(ts.playback.saturating_duration_since(ts.callback).as_nanos() as u64, Relaxed);
                log.n.store(i + 1, Relaxed);
            }
            synth.fill(data);
        },
        move |e: Error| match e.kind() {
            ErrorKind::Xrun => {
                l2.xruns.fetch_add(1, Relaxed);
            }
            _ => {
                l2.errors.fetch_add(1, Relaxed);
                eprintln!("  stream error: {e}");
            }
        },
        None,
    )
}

fn find_host(name: &str) -> Option<Host> {
    cpal::available_hosts().into_iter().find(|h| h.name().eq_ignore_ascii_case(name)).and_then(|h| cpal::host_from_id(h).ok())
}
fn dev_name(d: &Device) -> String {
    d.description().map(|x| x.name().to_string()).unwrap_or_else(|_| "?".into())
}
fn pick_out(host: &Host, idx: Option<usize>) -> Option<Device> {
    match idx {
        Some(i) => host.output_devices().ok()?.nth(i),
        None => host.default_output_device(),
    }
}

struct Result_ {
    ok: bool,
    msg: String,
    rate: u32,
    reported_buf: Option<u32>,
    median_frames: f64,
    period_ms_median: f64,
    nominal_ms: f64,
    period_sd_ms: f64,
    period_p99_ms: f64,
    period_max_ms: f64,
    late: usize,
    xruns: usize,
    cbs: usize,
    lat_ms_median: f64,
}

/// Plays for `secs`, measuring callback periods. `requested`: None = host default.
fn play(host: &Host, dev: &Device, requested: Option<u32>, secs: f64, rate: Option<u32>, clicks_only: bool) -> Result_ {
    let bad = |m: String| Result_ { ok: false, msg: m, rate: 0, reported_buf: None, median_frames: 0.0, period_ms_median: 0.0, nominal_ms: 0.0, period_sd_ms: 0.0, period_p99_ms: 0.0, period_max_ms: 0.0, late: 0, xruns: 0, cbs: 0, lat_ms_median: 0.0 };
    let _ = host;
    let def = match dev.default_output_config() {
        Ok(c) => c,
        Err(e) => return bad(format!("no default config: {e}")),
    };
    let mut cfg = def.config();
    if let Some(r) = rate {
        cfg.sample_rate = r;
    }
    cfg.buffer_size = requested.map(BufferSize::Fixed).unwrap_or(BufferSize::Default);
    let fmt = def.sample_format();
    let wav = load_wav("data/test.wav");
    let log = Log::new(Instant::now());
    let synth = Synth { rate: cfg.sample_rate as f32, ch: cfg.channels as usize, frame: 0, wav, clicks_only, log: log.clone() };
    let stream = match fmt {
        SampleFormat::F32 => build_out::<f32>(dev, cfg, synth, log.clone()),
        SampleFormat::I16 => build_out::<i16>(dev, cfg, synth, log.clone()),
        SampleFormat::I32 => build_out::<i32>(dev, cfg, synth, log.clone()),
        f => return bad(format!("unsupported sample format {f}")),
    };
    let stream = match stream {
        Ok(s) => s,
        Err(e) => return bad(format!("build failed: {e}")),
    };
    if let Err(e) = stream.play() {
        return bad(format!("play failed: {e}"));
    }
    let reported_buf = stream.buffer_size().ok();
    std::thread::sleep(Duration::from_secs_f64(secs));
    drop(stream);
    let n = log.n.load(Relaxed).min(CAP);
    let t: Vec<f64> = (0..n).map(|i| log.t[i].load(Relaxed) as f64 / 1e6).collect();
    let mut frames: Vec<f64> = (0..n).map(|i| log.frames[i].load(Relaxed) as f64).collect();
    let mut lat: Vec<f64> = (0..n).map(|i| log.lat[i].load(Relaxed) as f64 / 1e6).collect();
    let mut periods: Vec<f64> = t.windows(2).skip(4).map(|w| w[1] - w[0]).collect();
    let (mf, ..) = stats(&mut frames);
    let nominal = mf / cfg.sample_rate as f64 * 1000.0;
    let (pm, _, psd, p99, pmax) = stats(&mut periods);
    let late = periods.iter().filter(|p| **p > 2.0 * nominal.max(1e-6)).count();
    let (lm, ..) = stats(&mut lat);
    Result_ { ok: true, msg: String::new(), rate: cfg.sample_rate, reported_buf, median_frames: mf, period_ms_median: pm, nominal_ms: nominal, period_sd_ms: psd, period_p99_ms: p99, period_max_ms: pmax, late, xruns: log.xruns.load(Relaxed), cbs: n, lat_ms_median: lm }
}

fn print_result(label: &str, r: &Result_) {
    if !r.ok {
        println!("{label:<10} FAIL {}", r.msg);
        return;
    }
    println!(
        "{label:<10} rate={} cb_frames(median)={:<5} nominal={:>6.2}ms period(median/sd/p99/max)={:>6.2}/{:>5.2}/{:>6.2}/{:>7.2}ms late(>2x)={} xrunErr={} cbs={} reportedLat={:.2}ms apiBuf={:?}",
        r.rate, r.median_frames, r.nominal_ms, r.period_ms_median, r.period_sd_ms, r.period_p99_ms, r.period_max_ms, r.late, r.xruns, r.cbs, r.lat_ms_median, r.reported_buf
    );
}

fn list() {
    println!("== hosts ==");
    for h in cpal::available_hosts() {
        let host = match cpal::host_from_id(h) {
            Ok(x) => x,
            Err(e) => {
                println!("{h}: unavailable ({e})");
                continue;
            }
        };
        println!("{h}  default-out={:?} default-in={:?}", host.default_output_device().map(|d| dev_name(&d)), host.default_input_device().map(|d| dev_name(&d)));
        for (i, d) in host.output_devices().into_iter().flatten().enumerate() {
            println!("  out[{i}] {}  id={:?}", dev_name(&d), d.id().map(|x| x.to_string()));
            let mut shown = 0;
            for c in d.supported_output_configs().into_iter().flatten().filter(|c| c.channels() <= 8) {
                shown += 1;
                if shown > 6 {
                    println!("     ...");
                    break;
                }
                let b = match c.buffer_size() {
                    SupportedBufferSize::Range { min, max } => format!("{min}..{max}"),
                    SupportedBufferSize::Unknown => "unknown".into(),
                };
                println!("     ch={} rate={}..{} fmt={} buffer={}", c.channels(), c.min_sample_rate(), c.max_sample_rate(), c.sample_format(), b);
            }
        }
        for (i, d) in host.input_devices().into_iter().flatten().enumerate() {
            println!("  in[{i}] {}", dev_name(&d));
        }
    }
}

const SIZES: [u32; 7] = [32, 64, 128, 256, 512, 1024, 2048];

fn sweep(host_name: &str, dev: Option<usize>, secs: f64, rate: Option<u32>) {
    let Some(host) = find_host(host_name) else { return println!("host {host_name} not available") };
    let Some(d) = pick_out(&host, dev) else { return println!("no output device on {host_name}") };
    println!("== sweep host={host_name} device={} secs/size={secs} ==", dev_name(&d));
    let r0 = play(&host, &d, None, secs, rate, false);
    print_result("default", &r0);
    if !r0.ok {
        return;
    }
    for s in SIZES {
        print_result(&format!("req {s}"), &play(&host, &d, Some(s), secs, rate, false));
    }
}

fn loopback(host_name: &str, dev: Option<usize>, buf: Option<u32>, secs: f64) {
    println!("== software loopback (output -> sink monitor source -> input), host={host_name} buf={buf:?} ==");
    let Some(host) = find_host(host_name) else { return println!("host unavailable") };
    let Some(out) = pick_out(&host, dev) else { return println!("no output") };
    let Some(inp) = host.input_devices().ok().and_then(|mut it| it.find(|d| dev_name(d).to_lowercase().contains("monitor") || d.id().map(|i| i.to_string().to_lowercase().contains("monitor")).unwrap_or(false))) else {
        return println!("no monitor/loopback input device found: output-side numbers only");
    };
    println!("  out={} in={}", dev_name(&out), dev_name(&inp));
    let icfg = match inp.default_input_config() {
        Ok(c) => c,
        Err(e) => return println!("  input config: {e}"),
    };
    let rate = icfg.sample_rate();
    let ich = icfg.channels() as usize;
    let start = Instant::now();
    let log = Log::new(start);
    let det: Arc<Vec<AtomicU64>> = Arc::new((0..4096).map(|_| AtomicU64::new(0)).collect());
    let ndet = Arc::new(AtomicUsize::new(0));
    let (det2, ndet2) = (det.clone(), ndet.clone());
    let mut quiet_since = 0u64; // frames since last above-threshold sample
    let in_stream = inp.build_input_stream(
        icfg.config(),
        move |data: &[f32], _| {
            let now = start.elapsed().as_nanos() as f64;
            let n = data.len() / ich;
            for k in 0..n {
                let v = data[k * ich].abs();
                if v > 0.05 {
                    if quiet_since > (rate as u64) / 4 {
                        let i = ndet2.load(Relaxed);
                        if i < 4096 {
                            // time of this frame ≈ end-of-callback time minus the frames after it
                            det2[i].store((now - (n - k) as f64 / rate as f64 * 1e9) as u64, Relaxed);
                            ndet2.store(i + 1, Relaxed);
                        }
                    }
                    quiet_since = 0;
                } else {
                    quiet_since += 1;
                }
            }
        },
        |e| eprintln!("  in err {e}"),
        None,
    );
    let in_stream = match in_stream {
        Ok(s) => s,
        Err(e) => return println!("  input build failed: {e}"),
    };
    let def = out.default_output_config().unwrap();
    let mut cfg = def.config();
    cfg.sample_rate = rate;
    cfg.buffer_size = buf.map(BufferSize::Fixed).unwrap_or(BufferSize::Default);
    let synth = Synth { rate: rate as f32, ch: cfg.channels as usize, frame: 0, wav: Arc::new(vec![0.0; 4]), clicks_only: true, log: log.clone() };
    let out_stream = match def.sample_format() {
        SampleFormat::F32 => build_out::<f32>(&out, cfg, synth, log.clone()),
        SampleFormat::I16 => build_out::<i16>(&out, cfg, synth, log.clone()),
        SampleFormat::I32 => build_out::<i32>(&out, cfg, synth, log.clone()),
        f => return println!("  unsupported fmt {f}"),
    };
    let out_stream = match out_stream {
        Ok(s) => s,
        Err(e) => return println!("  output build failed: {e}"),
    };
    in_stream.play().unwrap();
    out_stream.play().unwrap();
    std::thread::sleep(Duration::from_secs_f64(secs));
    drop(out_stream);
    drop(in_stream);
    let nc = log.nclicks.load(Relaxed);
    let nd = ndet.load(Relaxed);
    let mut deltas = vec![];
    for i in 0..nd.min(nc) {
        let d = det[i].load(Relaxed) as f64 / 1e6;
        // match each detection to the latest click written before it
        let c = (0..nc).map(|j| log.clicks[j].load(Relaxed) as f64 / 1e6).filter(|c| *c <= d).last();
        if let Some(c) = c {
            deltas.push(d - c);
        }
    }
    let (med, mean, sd, p99, max) = stats(&mut deltas);
    let min = deltas.first().copied().unwrap_or(0.0);
    println!("  clicks written={nc} detected={nd}  write->capture (ms): min={min:.1} median={med:.1} mean={mean:.1} sd={sd:.1} p99={p99:.1} max={max:.1}");
    println!("  (single-clock wall estimate through PulseAudio sink monitor; includes input-side buffering; ±1 callback)");
}

fn arg<T: std::str::FromStr>(a: &[String], k: &str) -> Option<T> {
    a.iter().position(|x| x == k).and_then(|i| a.get(i + 1)).and_then(|v| v.parse().ok())
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let cmd = a.first().map(String::as_str).unwrap_or("all");
    let secs: f64 = arg(&a, "--secs").unwrap_or(60.0);
    let sweep_secs: f64 = arg(&a, "--sweep-secs").unwrap_or(8.0);
    let host: String = arg(&a, "--host").unwrap_or_else(|| cpal::default_host().id().name().to_string());
    let dev: Option<usize> = arg(&a, "--device");
    let buf: Option<u32> = arg(&a, "--buffer");
    let rate: Option<u32> = arg(&a, "--rate");
    match cmd {
        "help" => println!("commands: all (default) | list | sweep [--host H] [--device N] [--sweep-secs S] | soak [--host H] [--buffer N] [--secs S] | loopback [--host H] [--buffer N] | stretch | wasapi-raw [--device N] (Windows only: IAudioClient3 min period + exclusive) | windows (list+sweep on every host; use this on Windows)\nflags: --rate R --device N"),
        "list" => list(),
        "sweep" => sweep(&host, dev, sweep_secs, rate),
        "soak" => {
            let h = find_host(&host).expect("host");
            let d = pick_out(&h, dev).expect("device");
            println!("== soak host={host} device={} buffer={buf:?} {secs}s ==", dev_name(&d));
            print_result("soak", &play(&h, &d, buf, secs, rate, false));
        }
        "loopback" => loopback(&host, dev, buf, 12.0),
        #[cfg(windows)]
        "wasapi-raw" => wasapi::run(dev.map(|d| d as u32), sweep_secs),
        "stretch" => {
            stretch::run_all(3000);
        }
        "windows" => {
            list();
            for h in cpal::available_hosts() {
                sweep(h.name(), None, sweep_secs, rate);
            }
        }
        _ => {
            list();
            for h in cpal::available_hosts() {
                sweep(h.name(), None, sweep_secs, rate);
            }
            let h = find_host(&host).unwrap();
            let d = pick_out(&h, dev).unwrap();
            let b = buf.or(Some(256));
            println!("== soak host={host} device={} buffer={b:?} {secs}s ==", dev_name(&d));
            print_result("soak", &play(&h, &d, b, secs, rate, false));
            loopback(&host, dev, b, 12.0);
            println!("== stretch ==");
            stretch::run_all(3000);
        }
    }
    let _ = HostId::name;
}
