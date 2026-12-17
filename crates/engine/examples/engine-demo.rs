//! Plays a stems cache entry or a wav through the real output and reports xruns and callback timing.
//!
//! `engine-demo <entry dir | file.wav> [--secs 60] [--frames 256] [--mode exclusive|shared] [--no-fallback]`
//! `            [--decks 1..4] [--cue <part of a device name>]`, or `engine-demo --devices`.
//!
//! An entry dir is `<cache>/stems/<track_hash>/<model_id>`. A wav is written into a scratch cache as the "rest" stem.
//! Every deck plays the track; the others follow deck 1 by sync. Drums are killed from a third of the run to a half of
//! it, the tempo goes up 4 % at two thirds, and with several decks the crossfader moves across the run while a loop and
//! an echo run on deck 1. A cue device gets deck 1 on its headphones.
use mint_studio_engine::backend::StreamRequest;
use mint_studio_engine::protocol::{EventBody, Mode};
use mint_studio_engine::{Engine, EngineConfig};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const SCRATCH: &str = "engine-demo-cache";
const HASH: &str = "0000000000000000000000000000000000000000000000000000000000000000";
const MODEL: &str = "demo";
const USAGE: &str = "usage: engine-demo <entry dir | file.wav> [--secs N] [--frames N] [--rate HZ] [--mode exclusive|shared] [--no-fallback] [--decks N] [--cue NAME]\n       engine-demo --devices";

struct Args {
    input: PathBuf,
    secs: f64,
    decks: u8,
    cue: Option<String>,
    request: StreamRequest,
}

fn args() -> Result<Args, String> {
    let mut args = std::env::args().skip(1);
    let mut input = None;
    let mut secs = 60.0;
    let (mut decks, mut cue) = (1, None);
    let mut request = StreamRequest::default();
    while let Some(arg) = args.next() {
        let mut value = |name: &str| args.next().ok_or_else(|| format!("{name} needs a value"));
        match arg.as_str() {
            "--secs" => secs = value("--secs")?.parse().map_err(|e| format!("--secs: {e}"))?,
            "--frames" => request.buffer_frames = value("--frames")?.parse().map_err(|e| format!("--frames: {e}"))?,
            "--rate" => request.sample_rate = value("--rate")?.parse().map_err(|e| format!("--rate: {e}"))?,
            "--mode" => {
                request.mode = match value("--mode")?.as_str() {
                    "exclusive" => Mode::Exclusive,
                    "shared" => Mode::Shared,
                    other => return Err(format!("--mode is exclusive or shared, not {other}")),
                }
            }
            "--no-fallback" => request.allow_fallback = false,
            "--decks" => decks = value("--decks")?.parse().ok().filter(|n| (1..=4).contains(n)).ok_or("--decks is 1 to 4")?,
            "--cue" => cue = Some(value("--cue")?),
            "--devices" => {
                devices();
                std::process::exit(0);
            }
            _ if input.is_none() => input = Some(PathBuf::from(arg)),
            _ => return Err(format!("unexpected argument {arg}\n{USAGE}")),
        }
    }
    Ok(Args { input: input.ok_or(USAGE)?, secs, decks, cue, request })
}

/// Writes the wav as the "rest" stem of a scratch cache entry and returns (cache root, duration).
fn scratch_entry(wav: &Path) -> Result<(PathBuf, f64), String> {
    let mut reader = hound::WavReader::open(wav).map_err(|e| format!("{}: {e}", wav.display()))?;
    let spec = reader.spec();
    let samples: Vec<f32> = match spec.sample_format {
        hound::SampleFormat::Float => reader.samples::<f32>().collect::<Result<_, _>>(),
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            reader.samples::<i32>().map(|s| s.map(|s| s as f32 * scale)).collect()
        }
    }
    .map_err(|e| e.to_string())?;
    let channels = spec.channels as usize;
    let frames = samples.len() / channels;
    let root = PathBuf::from(SCRATCH);
    let dir = root.join("stems").join(HASH).join(MODEL);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let out = hound::WavSpec { channels: 2, sample_rate: spec.sample_rate, bits_per_sample: 32, sample_format: hound::SampleFormat::Float };
    let names = ["voice.wav", "drums.wav", "bass.wav", "rest.wav"];
    for name in names {
        let mut writer = hound::WavWriter::create(dir.join(name), out).map_err(|e| e.to_string())?;
        for frame in samples.chunks_exact(channels) {
            let (l, r) = if name == "rest.wav" { (frame[0], frame[channels.min(2) - 1]) } else { (0.0, 0.0) };
            writer.write_sample(l).and_then(|_| writer.write_sample(r)).map_err(|e| e.to_string())?;
        }
        writer.finalize().map_err(|e| e.to_string())?;
    }
    let duration = frames as f64 / spec.sample_rate as f64;
    let meta = format!(r#"{{"schema_version":1,"track_hash":"{HASH}","model_id":"{MODEL}","layout":"stereo-per-stem","format":"wav","files":{},"sample_rate":{},"duration_seconds":{duration}}}"#, serde_json::to_string(&names).map_err(|e| e.to_string())?, spec.sample_rate);
    std::fs::write(dir.join("meta.json"), meta).map_err(|e| e.to_string())?;
    std::fs::write(dir.join("done"), "").map_err(|e| e.to_string())?;
    Ok((root, duration))
}

/// Splits `<cache>/stems/<track_hash>/<model_id>` and reads the duration from its `meta.json`.
fn entry(dir: &Path) -> Result<(PathBuf, String, String, f64), String> {
    let name = |path: Option<&Path>| path.and_then(|p| p.file_name()).and_then(|n| n.to_str()).map(str::to_owned);
    let root = dir.parent().and_then(Path::parent).and_then(Path::parent);
    let (Some(model), Some(hash), Some(root)) = (name(Some(dir)), name(dir.parent()), root) else {
        return Err("the entry dir is <cache>/stems/<track_hash>/<model_id>".into());
    };
    let meta: serde_json::Value = serde_json::from_slice(&std::fs::read(dir.join("meta.json")).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    let duration = meta["duration_seconds"].as_f64().ok_or("meta.json has no duration_seconds")?;
    Ok((root.to_path_buf(), hash, model, duration))
}

fn open(cache: PathBuf, request: StreamRequest) -> Result<Engine, mint_studio_engine::backend::BackendError> {
    #[cfg(windows)]
    return Engine::open(EngineConfig { cache, request }, mint_studio_engine::backend::Wasapi);
    #[cfg(not(windows))]
    return Engine::open(EngineConfig { cache, request }, mint_studio_engine::backend::Cpal);
}

fn devices() {
    let Ok(engine) = open(PathBuf::from(SCRATCH), StreamRequest::default()) else { return println!("no output device") };
    for device in engine.devices() {
        println!("{}{}  [{}]  {} ch  min {} frames  rates {:?}", device.name, if device.is_default { " (default)" } else { "" }, device.id, device.channels, device.min_frames, device.rates);
    }
}

fn command(seq: u64, rest: &str) -> String {
    format!(r#"{{"v":1,"seq":{seq},"client":"test",{rest}}}"#)
}

fn run(args: Args) -> Result<(), String> {
    let scratch = args.input.extension().is_some_and(|e| e.eq_ignore_ascii_case("wav"));
    let (cache, hash, model, duration) = if scratch {
        let (root, duration) = scratch_entry(&args.input)?;
        (root, HASH.to_owned(), MODEL.to_owned(), duration)
    } else {
        entry(&args.input)?
    };
    let result = play(&args, cache.clone(), &hash, &model, duration);
    if scratch {
        std::fs::remove_dir_all(&cache).ok();
    }
    result
}

fn play(args: &Args, cache: PathBuf, hash: &str, model: &str, duration: f64) -> Result<(), String> {
    let mut engine = open(cache, args.request.clone()).map_err(|e| format!("{:?}: {e}", e.code))?;
    let info = engine.info().clone();
    println!("{} ({:?}, {:?})", info.name, info.host, info.mode);
    println!("rate {} Hz, buffer asked {} granted {}, reported latency {:.2} ms, realtime priority {}", info.sample_rate, info.requested_frames, info.granted_frames, info.reported_latency_ms, info.realtime_priority);
    match &info.fallback_from {
        Some((mode, why)) => println!("fell back from {mode:?}: {why}"),
        None => println!("no fallback"),
    }

    let beats: Vec<String> = (0..(duration * 2.0) as u64).map(|i| (i as f64 * 0.5).to_string()).collect();
    let waiting = Instant::now();
    for deck in 1..=args.decks {
        engine.handle_text(&command(deck as u64, &format!(r#""cmd":"deck.load","deck":{deck},"track":{{"plugin_id":"demo","track_id":"demo"}},"stems":{{"track_hash":"{hash}","model_id":"{model}"}},"beat_grid":{{"beats":[{}],"bpm":120,"downbeat_index":0}},"prepare":true"#, beats.join(","))));
    }
    let mut ready = 0;
    while ready < args.decks {
        let events = engine.poll();
        if let Some(error) = events.iter().find(|e| matches!(e.body, EventBody::Error { .. })) {
            return Err(serde_json::to_string(error).unwrap_or_default());
        }
        ready += events.iter().filter(|e| matches!(e.body, EventBody::DeckReady { .. })).count() as u8;
        if waiting.elapsed() > Duration::from_secs(60) {
            return Err("the decks did not become ready in 60 s".into());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    println!("{} deck(s) ready after {:.0} ms", args.decks, waiting.elapsed().as_secs_f64() * 1000.0);
    if let Some(name) = &args.cue {
        let device = engine.devices().into_iter().find(|d| d.name.to_lowercase().contains(&name.to_lowercase()) && d.name != info.name).ok_or(format!("no second device matches {name}"))?;
        engine.handle_text(&command(20, &format!(r#""cmd":"output.configure","cue":{{"device_id":"{}","channel_pair":0}}"#, device.id.replace('\\', "\\\\"))));
        engine.handle_text(&command(21, r#""cmd":"mixer.cue.route","deck":1,"on":true"#));
        println!("headphones on {}", device.name);
    }

    let mut seq = 100;
    let mut next = || {
        seq += 1;
        seq
    };
    for deck in 2..=args.decks {
        engine.handle_text(&command(next(), &format!(r#""cmd":"deck.sync","deck":{deck},"mode":"phase","to":1"#)));
    }
    for deck in 1..=args.decks.min(2) {
        let side = if deck == 1 { "left" } else { "right" };
        engine.handle_text(&command(next(), &format!(r#""cmd":"mixer.deck.xfade","deck":{deck},"side":"{side}""#)));
    }
    for deck in 1..=args.decks {
        engine.handle_text(&command(next(), &format!(r#""cmd":"deck.play","deck":{deck}"#)));
    }
    let mut script = vec![
        (args.secs / 3.0, command(3, r#""cmd":"deck.stem.kill","deck":1,"stem":"drums","on":true"#)),
        (args.secs / 2.0, command(4, r#""cmd":"deck.stem.kill","deck":1,"stem":"drums","on":false"#)),
        (args.secs * 2.0 / 3.0, command(5, r#""cmd":"deck.tempo","deck":1,"ratio":1.04,"ramp":{"beats":8}"#)),
    ];
    if args.decks > 1 {
        script.push((args.secs / 6.0, command(6, r#""cmd":"deck.loop.set","deck":1,"beats":4"#)));
        script.push((args.secs / 4.0, command(7, r#""cmd":"deck.fx.unit","deck":1,"slot":1,"unit":"echo""#)));
        script.push((args.secs / 4.0, command(8, r#""cmd":"deck.fx.on","deck":1,"slot":1,"on":true"#)));
        script.push((args.secs / 5.0, command(9, r#""cmd":"mixer.crossfader","value":0.5"#)));
        script.push((args.secs / 2.0, command(10, r#""cmd":"mixer.crossfader","value":-0.5"#)));
        script.push((args.secs * 5.0 / 6.0, command(11, r#""cmd":"deck.loop.clear","deck":1"#)));
    }
    script.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut script = script.iter().peekable();
    let start = Instant::now();
    let mut reported = 0;
    while start.elapsed().as_secs_f64() < args.secs {
        while let Some((_, text)) = script.next_if(|(at, _)| start.elapsed().as_secs_f64() >= *at) {
            engine.handle_text(text);
        }
        for event in engine.poll() {
            match event.body {
                EventBody::Error { .. } => println!("{}", serde_json::to_string(&event).unwrap_or_default()),
                EventBody::Xrun { count, .. } if count != reported => {
                    reported = count;
                    println!("xrun {count} at {:.1} s", start.elapsed().as_secs_f64());
                }
                _ => {}
            }
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let stats = engine.stats();
    println!("{} callbacks over {:.1} s", stats.callbacks, start.elapsed().as_secs_f64());
    println!("xruns {} (late {}, starved {})", stats.xruns(), stats.late, stats.starved);
    println!("worst callback {:.3} ms, worst wake interval {:.3} ms", stats.worst_callback_ms, stats.worst_wake_ms);
    Ok(())
}

fn main() {
    if let Err(message) = args().and_then(run) {
        eprintln!("{message}");
        std::process::exit(1);
    }
}
