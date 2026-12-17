//! Cost of Mint's signalsmith-stretch shim (vendor/ copied from mix-rs) per audio callback.
use std::ffi::c_void;
use std::time::Instant;

extern "C" {
    fn mint_stretch_new(rate: f32) -> *mut c_void;
    fn mint_stretch_free(s: *mut c_void);
    fn mint_stretch_lead(s: *mut c_void, speed: f32) -> i32;
    fn mint_stretch_start(s: *mut c_void, l: *const f32, r: *const f32, n: i32);
    fn mint_stretch_run(s: *mut c_void, l: *const f32, r: *const f32, n: i32, ol: *mut f32, or: *mut f32, on: i32);
}

struct Stretcher(*mut c_void);
impl Drop for Stretcher {
    fn drop(&mut self) {
        unsafe { mint_stretch_free(self.0) }
    }
}

pub struct Row {
    pub rate: u32,
    pub frames: usize,
    pub speed: f32,
    pub decks: usize,
    pub mean_pct: f64,
    pub p99_pct: f64,
    pub max_pct: f64,
    pub win_pct: f64,
    pub over_budget: usize,
    pub calls: usize,
}

fn synth(len: usize, seed: u32) -> [Vec<f32>; 2] {
    let mut x = seed.wrapping_mul(2654435761).max(1);
    let mut noise = move || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x as f32 / u32::MAX as f32) * 2.0 - 1.0
    };
    let mk = |f: f32, noise: &mut dyn FnMut() -> f32| -> Vec<f32> {
        (0..len).map(|i| 0.3 * (i as f32 * f * 0.0001).sin() + 0.1 * (i as f32 * f * 0.00037).sin() + 0.05 * noise()).collect()
    };
    let l = mk(1.0 + seed as f32 * 0.1, &mut noise);
    let r = mk(1.1 + seed as f32 * 0.1, &mut noise);
    [l, r]
}

/// `decks` x 4 stems, one stereo stretcher per stem, run serially inside one callback like a naive engine would.
pub fn bench(rate: u32, frames: usize, speed: f32, decks: usize, calls: usize) -> Row {
    let n = decks * 4;
    let src_len = rate as usize * 60;
    let srcs: Vec<[Vec<f32>; 2]> = (0..n).map(|i| synth(src_len, i as u32 + 1)).collect();
    let st: Vec<Stretcher> = (0..n)
        .map(|_| unsafe {
            let s = mint_stretch_new(rate as f32);
            let _ = mint_stretch_lead(s, speed);
            Stretcher(s)
        })
        .collect();
    let (mut ol, mut or) = (vec![0f32; frames], vec![0f32; frames]);
    let mut pos = vec![rate as usize; n];
    let mut frac = 0f32;
    for (i, s) in st.iter().enumerate() {
        unsafe { mint_stretch_start(s.0, srcs[i][0].as_ptr(), srcs[i][1].as_ptr(), 4410) };
    }
    let budget = frames as f64 / rate as f64;
    let mut times = Vec::with_capacity(calls);
    for call in 0..calls + 200 {
        frac += frames as f32 * speed;
        let inn = frac.floor() as usize;
        frac -= inn as f32;
        let t = Instant::now();
        for (i, s) in st.iter().enumerate() {
            let p = pos[i];
            unsafe { mint_stretch_run(s.0, srcs[i][0][p..].as_ptr(), srcs[i][1][p..].as_ptr(), inn as i32, ol.as_mut_ptr(), or.as_mut_ptr(), frames as i32) };
            pos[i] += inn;
        }
        let dt = t.elapsed().as_secs_f64();
        if call >= 200 {
            times.push(dt);
        }
        std::hint::black_box((&ol, &or));
    }
    // worst average over ~4096 frames (what a render-ahead worker thread with that much buffer must sustain)
    let w = (4096 / frames).max(1);
    let win_pct = times.windows(w).map(|x| x.iter().sum::<f64>() / w as f64).fold(0.0, f64::max) / budget * 100.0;
    times.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let mean = times.iter().sum::<f64>() / times.len() as f64;
    Row {
        rate,
        frames,
        speed,
        decks,
        mean_pct: mean / budget * 100.0,
        p99_pct: times[(times.len() as f64 * 0.99) as usize] / budget * 100.0,
        max_pct: times[times.len() - 1] / budget * 100.0,
        win_pct,
        over_budget: times.iter().filter(|t| **t > budget).count(),
        calls: times.len(),
    }
}

pub fn run_all(calls: usize) -> Vec<Row> {
    let mut rows = vec![];
    for rate in [44100u32, 48000] {
        for frames in [128usize, 256, 512] {
            for speed in [0.9f32, 1.0, 1.1] {
                rows.push(bench(rate, frames, speed, 1, calls));
            }
        }
    }
    for decks in [2usize, 4] {
        for frames in [128usize, 256, 512] {
            rows.push(bench(44100, frames, 1.1, decks, calls));
        }
    }
    println!("rate  frames speed decks  mean%  p99%   max%   win4096%  over-budget/calls  (CPU of callback budget, 4 stems x stereo per deck)");
    for r in &rows {
        println!("{:<5} {:<6} {:<5} {:<5} {:<6.1} {:<6.1} {:<6.1} {:<8.1} {}/{}", r.rate, r.frames, r.speed, r.decks, r.mean_pct, r.p99_pct, r.max_pct, r.win_pct, r.over_budget, r.calls);
    }
    rows
}
