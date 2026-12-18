//! Hardware test harness: lists MIDI ports and measures real MIDI input -> dispatch latency through a
//! loopback port (loopMIDI / teVirtualMIDI on Windows, an ALSA virtual port elsewhere).
//!
//! `harness ports`
//! `harness latency <port name substring> [count]`

use std::fs;
use std::path::Path;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use midir::{Ignore, MidiInput, MidiOutput};
use mint_studio_hardware::catalog::Catalog;
use mint_studio_hardware::{ControlSink, ControlValue, Dispatcher, Mapping};

struct Stamp {
    sent: Arc<Mutex<Option<Instant>>>,
    done: Sender<(Duration, Duration)>,
    entered: Instant,
}

impl ControlSink for Stamp {
    fn control_set(&mut self, _: &str, _: ControlValue) {
        let now = Instant::now();
        if let Some(sent) = self.sent.lock().unwrap().take() {
            let _ = self.done.send((self.entered - sent, now - sent));
        }
    }
}

fn percentile(sorted: &[Duration], p: f64) -> Duration {
    sorted[((sorted.len() as f64 - 1.0) * p).round() as usize]
}

fn report(label: &str, mut samples: Vec<Duration>) {
    samples.sort();
    let us = |d: Duration| d.as_secs_f64() * 1e6;
    println!(
        "{label}: n={} min={:.0}us p50={:.0}us p90={:.0}us p99={:.0}us max={:.0}us",
        samples.len(),
        us(samples[0]),
        us(percentile(&samples, 0.5)),
        us(percentile(&samples, 0.9)),
        us(percentile(&samples, 0.99)),
        us(*samples.last().unwrap())
    );
}

fn latency(needle: &str, count: usize) -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let catalog = Catalog::from_json(&fs::read_to_string(root.join("schemas/fixtures/engine-control-paths/valid/catalog.json")).map_err(|e| e.to_string())?)?;
    let mapping = Mapping::load(&fs::read_to_string(root.join("mappings/virtual-controller.json")).map_err(|e| e.to_string())?, &catalog).map_err(|e| format!("{e:?}"))?;
    let mut dispatcher = Dispatcher::new(Arc::new(mapping), None);

    let mut midi_in = MidiInput::new("mint-harness-in").map_err(|e| e.to_string())?;
    midi_in.ignore(Ignore::TimeAndActiveSense);
    let in_port = midi_in.ports().into_iter().find(|p| midi_in.port_name(p).is_ok_and(|n| n.contains(needle))).ok_or_else(|| format!("no input port containing {needle:?}"))?;
    let midi_out = MidiOutput::new("mint-harness-out").map_err(|e| e.to_string())?;
    let out_port = midi_out.ports().into_iter().find(|p| midi_out.port_name(p).is_ok_and(|n| n.contains(needle))).ok_or_else(|| format!("no output port containing {needle:?}"))?;
    println!("in:  {}\nout: {}", midi_in.port_name(&in_port).unwrap_or_default(), midi_out.port_name(&out_port).unwrap_or_default());

    let sent = Arc::new(Mutex::new(None));
    let (done_tx, done_rx) = channel();
    let callback_sent = sent.clone();
    let _connection = midi_in
        .connect(
            &in_port,
            "mint-harness",
            move |_, bytes, ()| {
                let mut sink = Stamp { sent: callback_sent.clone(), done: done_tx.clone(), entered: Instant::now() };
                dispatcher.handle(sink.entered, bytes, &mut sink);
            },
            (),
        )
        .map_err(|e| e.to_string())?;
    let mut out = midi_out.connect(&out_port, "mint-harness").map_err(|e| e.to_string())?;

    let warmup = 20;
    let (mut to_callback, mut to_dispatch) = (Vec::new(), Vec::new());
    for i in 0..count + warmup {
        // Alternating values keep every message a real change for the eq binding.
        let value = if i % 2 == 0 { 0x20 } else { 0x60 };
        *sent.lock().unwrap() = Some(Instant::now());
        out.send(&[0xB0, 0x10, value]).map_err(|e| e.to_string())?;
        match done_rx.recv_timeout(Duration::from_secs(2)) {
            Ok((callback, dispatch)) if i >= warmup => {
                to_callback.push(callback);
                to_dispatch.push(dispatch);
            }
            Ok(_) => {}
            Err(RecvTimeoutError::Timeout) => return Err(format!("message {i} never arrived: is the port a loopback?")),
            Err(RecvTimeoutError::Disconnected) => return Err("callback thread ended".into()),
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    report("send -> input callback", to_callback);
    report("send -> control.set  ", to_dispatch);
    Ok(())
}

fn ports() -> Result<(), String> {
    let midi_in = MidiInput::new("mint-harness").map_err(|e| e.to_string())?;
    let midi_out = MidiOutput::new("mint-harness").map_err(|e| e.to_string())?;
    for p in midi_in.ports() {
        println!("in:  {}", midi_in.port_name(&p).unwrap_or_default());
    }
    for p in midi_out.ports() {
        println!("out: {}", midi_out.port_name(&p).unwrap_or_default());
    }
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["ports"] => ports(),
        ["latency", needle] => latency(needle, 2000),
        ["latency", needle, count] => count.parse().map_err(|_| "count must be a number".to_string()).and_then(|c| latency(needle, c)),
        _ => Err("usage: harness ports | harness latency <port name substring> [count]".into()),
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
