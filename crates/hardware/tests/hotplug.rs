use std::fs;
use std::path::Path;
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use mint_studio_hardware::catalog::Catalog;
use mint_studio_hardware::ports::{InputHandler, MidiBackend, MidiOut};
use mint_studio_hardware::registry::{load_dir, Origin, Registry};
use mint_studio_hardware::{Command, ControlSink, ControlValue, Notice, Runtime, Settings, StateSource};

#[derive(Clone, Default)]
struct World {
    ports: Arc<Mutex<Vec<String>>>,
    sent: Arc<Mutex<Vec<Vec<u8>>>>,
    writes: Arc<Mutex<Vec<(String, ControlValue)>>>,
    subs: Arc<Mutex<Vec<String>>>,
}

struct Fake(World);
struct FakeOut(World);

impl MidiOut for FakeOut {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.sent.lock().unwrap().push(bytes.to_vec());
        Ok(())
    }
}

impl MidiBackend for Fake {
    fn input_ports(&mut self) -> Result<Vec<String>, String> {
        Ok(self.0.ports.lock().unwrap().clone())
    }
    fn output_ports(&mut self) -> Result<Vec<String>, String> {
        self.input_ports()
    }
    fn open_input(&mut self, _: usize, _: &str, _: InputHandler) -> Result<Box<dyn Send>, String> {
        Ok(Box::new(()))
    }
    fn open_output(&mut self, _: usize, _: &str) -> Result<Box<dyn MidiOut>, String> {
        Ok(Box::new(FakeOut(self.0.clone())))
    }
}

impl ControlSink for World {
    fn control_set(&mut self, path: &str, value: ControlValue) {
        self.writes.lock().unwrap().push((path.to_string(), value));
    }
}

impl StateSource for World {
    fn subscribe(&mut self, id: &str, _: &[String], _: u32) {
        self.subs.lock().unwrap().push(format!("+{id}"));
    }
    fn unsubscribe(&mut self, id: &str) {
        self.subs.lock().unwrap().push(format!("-{id}"));
    }
}

#[test]
fn hot_plug_connects_initialises_and_releases_held_controls_on_disconnect() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let catalog = Catalog::from_json(&fs::read_to_string(root.join("schemas/fixtures/engine-control-paths/valid/catalog.json")).unwrap()).unwrap();
    let (mappings, failed) = load_dir(&root.join("mappings"), Origin::Shipped, &catalog).unwrap();
    assert!(failed.is_empty());

    let world = World::default();
    let (notices, rx) = channel();
    let (commands, _unused) = channel();
    let mut rt = Runtime::new(
        Box::new(Fake(world.clone())),
        Box::new(world.clone()),
        Box::new(world.clone()),
        Registry::new(mappings),
        Settings::default(),
        notices,
        commands,
    );

    let mut now = Instant::now();
    rt.poll_ports(now);
    assert_eq!(rt.device_count(), 0);

    world.ports.lock().unwrap().push("Mint Virtual Controller".into());
    for _ in 0..2 {
        now += Duration::from_millis(250);
        rt.poll_ports(now);
    }
    assert_eq!(rt.device_count(), 1);
    let Notice::DeviceConnected { device, mapping, has_output, .. } = rx.try_recv().unwrap() else { panic!("expected DeviceConnected") };
    assert_eq!(mapping, "org.mint.mapping.virtual-controller");
    assert!(has_output);
    assert!(world.subs.lock().unwrap().iter().any(|s| s.starts_with("+mapping.org.mint.mapping.virtual-controller")));

    let lights = world.sent.lock().unwrap().clone();
    assert!(lights.contains(&vec![0x92, 0x20, 127]), "1.1 mapping state lights on connect: {lights:02X?}");
    assert!(matches!(rx.try_recv().unwrap(), Notice::InstanceState { focus: Some(1), .. }));

    rt.handle(now, Command::Midi { device, at: now, bytes: vec![0x90, 0x01, 0x7F] });
    assert_eq!(world.writes.lock().unwrap().last().unwrap(), &("deck.1.cue".to_string(), ControlValue::Bool(true)));
    rt.handle(now, Command::Midi { device, at: now, bytes: vec![0x92, 0x30, 0x7F] });
    rt.handle(now, Command::Midi { device, at: now, bytes: vec![0x82, 0x30, 0x00] });
    assert!(matches!(rx.try_recv().unwrap(), Notice::InstanceState { focus: Some(2), .. }));
    rt.handle(now, Command::Midi { device, at: now, bytes: vec![0x9F, 0x20, 0x7F] });
    let Notice::Command { fire, .. } = rx.try_recv().unwrap() else { panic!("expected a command notice") };
    assert_eq!((fire.mapping.as_str(), fire.command.as_str(), fire.params.clone()), ("org.mint.mapping.virtual-controller", "deck.load_selected", serde_json::json!({"deck": 2})));
    for _ in 0..2 {
        rt.handle(now, Command::CommandFailed { device, binding: fire.binding.clone(), command: fire.command.clone(), code: "failed".into() });
    }
    assert!(matches!(rx.try_recv().unwrap(), Notice::CommandFailed { .. }));
    assert!(rx.try_recv().is_err(), "a failure is reported once per binding and code");

    world.ports.lock().unwrap().clear();
    for _ in 0..2 {
        now += Duration::from_millis(250);
        rt.poll_ports(now);
    }
    assert_eq!(rt.device_count(), 0);
    assert_eq!(world.writes.lock().unwrap().last().unwrap(), &("deck.1.cue".to_string(), ControlValue::Bool(false)));
    assert!(matches!(rx.try_recv().unwrap(), Notice::DeviceDisconnected { .. }));
    assert!(world.subs.lock().unwrap().iter().any(|s| s.starts_with("-mapping.")));

    world.ports.lock().unwrap().push("Mint Virtual Controller".into());
    for _ in 0..2 {
        now += Duration::from_millis(250);
        rt.poll_ports(now);
    }
    assert_eq!(rt.device_count(), 1, "the controller reconnects");
    let focus = rx.try_iter().find_map(|n| if let Notice::InstanceState { focus, .. } = n { Some(focus) } else { None });
    assert_eq!(focus, Some(Some(2)), "the focused deck survives a reconnect");
}
