//! Spike runner. Subcommands: bench (default), ports, listen [mapping.json], learn [mapping.json], watch [secs].
use midi_spike::*;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

fn stats(name: &str, mut v: Vec<u64>) {
    v.sort_unstable();
    let p = |q: f64| v[((v.len() as f64 - 1.0) * q) as usize] as f64 / 1000.0;
    println!(
        "{name}: n={} min={:.1}us median={:.1}us p99={:.1}us p99.9={:.1}us max={:.1}us",
        v.len(), p(0.0), p(0.5), p(0.99), p(0.999), p(1.0)
    );
}

/// Real midir backend: a virtual input port, then a client connects to it and sends.
#[cfg(unix)]
fn midir_bench(n: usize) -> Result<(), String> {
    use midir::os::unix::VirtualInput;
    use midir::{MidiInput, MidiOutput};
    let epoch = Instant::now();
    let (tx, rx) = mpsc::channel::<u64>();
    let min = MidiInput::new("spike-in").map_err(|e| format!("MidiInput::new: {e}"))?;
    let _conn = min
        .create_virtual("spike-virtual", move |_ts, _bytes, _| {
            let _ = tx.send(epoch.elapsed().as_nanos() as u64);
        }, ())
        .map_err(|e| format!("create_virtual: {e}"))?;
    let mout = MidiOutput::new("spike-out").map_err(|e| format!("MidiOutput::new: {e}"))?;
    let port = mout
        .ports()
        .into_iter()
        .find(|p| mout.port_name(p).map_or(false, |n| n.contains("spike-virtual")))
        .ok_or("virtual port not visible")?;
    let mut c = mout.connect(&port, "spike").map_err(|e| format!("connect: {e}"))?;
    let mut lat = Vec::with_capacity(n);
    for i in 0..n {
        let t0 = epoch.elapsed().as_nanos() as u64;
        c.send(&[0x90, (i % 128) as u8, 100]).map_err(|e| e.to_string())?;
        let t1 = rx.recv_timeout(Duration::from_secs(1)).map_err(|e| e.to_string())?;
        lat.push(t1 - t0);
    }
    stats("midir/ALSA seq virtual loopback", lat);
    Ok(())
}
#[cfg(not(unix))]
fn midir_bench(_: usize) -> Result<(), String> {
    Err("virtual ports are not supported by the WinMM backend".into())
}

/// Fallback: in-process loopback. A sender thread stamps and enqueues raw bytes; a receiver thread
/// plays the role of the midir callback (decode + dispatch). Measures handoff+decode+dispatch only.
fn synthetic_bench(n: usize) {
    let epoch = Instant::now();
    let m = load_mapping(include_str!("../example-2ch.json")).unwrap();
    let mut d = Dispatcher::new(&m).unwrap();
    let (tx, rx) = mpsc::sync_channel::<(u64, [u8; 3])>(1024);
    let h = thread::spawn(move || {
        let mut dec = Decoder::default();
        let mut lat = Vec::with_capacity(n);
        let mut dispatched = 0usize;
        while let Ok((t0, b)) = rx.recv() {
            for msg in dec.decode(&b) {
                if d.dispatch(&msg).is_some() {
                    dispatched += 1;
                }
            }
            lat.push(epoch.elapsed().as_nanos() as u64 - t0);
        }
        (lat, dispatched)
    });
    // Every message type from the brief: notes, 7-bit CC, 14-bit pair, relative encoder, pitch bend, clock.
    let pat: [[u8; 3]; 8] = [
        [0x90, 0x0B, 100], [0x80, 0x0B, 0], [0xB0, 0x1F, 64], [0xB0, 0x07, 0x40],
        [0xB0, 0x27, 0x10], [0xB0, 0x21, 0x7F], [0xE0, 0x10, 0x40], [0xF8, 0, 0],
    ];
    for i in 0..n {
        // Paced at ~50us so each sample measures handoff, not queue backlog.
        let t = Instant::now();
        tx.send((epoch.elapsed().as_nanos() as u64, pat[i % 8])).unwrap();
        while t.elapsed() < Duration::from_micros(50) {
            std::hint::spin_loop();
        }
    }
    drop(tx);
    let (lat, disp) = h.join().unwrap();
    println!("synthetic: {disp} commands dispatched from {n} messages");
    stats("synthetic loopback (channel + decode + dispatch)", lat);
}

fn list_ports() -> Result<Vec<String>, String> {
    let i = midir::MidiInput::new("spike-list").map_err(|e| e.to_string())?;
    Ok(i.ports().iter().filter_map(|p| i.port_name(p).ok()).collect())
}

fn listen(path: Option<String>, learn: bool) -> Result<(), String> {
    let json = match path {
        Some(p) => std::fs::read_to_string(&p).map_err(|e| e.to_string())?,
        None => include_str!("../example-2ch.json").to_string(),
    };
    let mapping = load_mapping(&json)?;
    let mut d = Dispatcher::new(&mapping)?;
    if learn {
        d.start_learn();
        println!("learn: touch a control...");
    }
    let mut input = midir::MidiInput::new("spike").map_err(|e| e.to_string())?;
    input.ignore(midir::Ignore::None);
    let ports = input.ports();
    println!("ports: {:?}", list_ports()?);
    let port = ports
        .iter()
        .find(|p| input.port_name(p).map_or(false, |n| mapping_matches(&mapping, &n)))
        .or(ports.first())
        .ok_or("no MIDI input ports")?
        .clone();
    println!("opening {:?}; Ctrl-C to quit", input.port_name(&port).unwrap_or_default());
    let mut dec = Decoder::default();
    let _c = input
        .connect(&port, "spike", move |_ts, b, _| {
            for m in dec.decode(b) {
                let was = d.learning();
                let cmd = d.dispatch(&m);
                if was && !d.learning() {
                    println!("learned: {m:?} -> {{\"on\": \"{}\"}}", on_string(&m).unwrap());
                } else {
                    println!("{m:?} -> {cmd:?}");
                }
            }
        }, ())
        .map_err(|e| e.to_string())?;
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

/// Polls the real port list every 250ms and prints add/remove events.
fn watch(secs: u64) -> Result<(), String> {
    let mut w = PortWatcher::default();
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        for e in w.diff(list_ports()?) {
            println!("{e:?}");
        }
        thread::sleep(Duration::from_millis(250));
    }
    Ok(())
}

/// Reconnect behaviour against a scripted port list (no hardware here): attach, remove, re-attach.
fn hotplug_demo() {
    let m = load_mapping(include_str!("../example-2ch.json")).unwrap();
    let script: Vec<Vec<&str>> = vec![
        vec![], vec!["Example DJ MK2 MIDI 1"], vec!["Example DJ MK2 MIDI 1"], vec![],
        vec!["Example DJ MK2 MIDI 1", "Other"],
    ];
    let mut w = PortWatcher::default();
    let mut active: Option<Dispatcher> = None;
    for (i, ports) in script.into_iter().enumerate() {
        for e in w.diff(ports.iter().map(|s| s.to_string()).collect()) {
            match e {
                PortEvent::Added(n) if mapping_matches(&m, &n) => {
                    active = Some(Dispatcher::new(&m).unwrap());
                    println!("poll {i}: {n:?} added -> mapping {:?} loaded", m.id);
                }
                PortEvent::Removed(n) if mapping_matches(&m, &n) => {
                    active = None;
                    println!("poll {i}: {n:?} removed -> mapping disabled, state dropped");
                }
                e => println!("poll {i}: {e:?} (no mapping)"),
            }
        }
    }
    println!("final: mapping active = {}", active.is_some());
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    match a.first().map(String::as_str).unwrap_or("bench") {
        "ports" => println!("{:?}", list_ports()),
        "listen" => println!("{:?}", listen(a.get(1).cloned(), false)),
        "learn" => println!("{:?}", listen(a.get(1).cloned(), true)),
        "watch" => println!("{:?}", watch(a.get(1).and_then(|s| s.parse().ok()).unwrap_or(10))),
        _ => {
            println!("== enumerate ==\nports: {:?}", list_ports());
            println!("== midir virtual loopback (real backend) ==");
            if let Err(e) = midir_bench(10_000) {
                println!("UNAVAILABLE: {e}\n(falling back to synthetic stream; backend latency NOT measured)");
            }
            println!("== synthetic dispatch ==");
            synthetic_bench(20_000);
            println!("== hot-plug (scripted) ==");
            hotplug_demo();
        }
    }
}
