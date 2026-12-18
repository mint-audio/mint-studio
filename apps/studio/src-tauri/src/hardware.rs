//! MIDI controllers: ports, mappings (shipped and the user's), hot-plug notices, learn mode, and the pump that joins the hardware thread to the engine thread.
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, Mutex, Weak};

use mint_studio_engine::protocol::{Event, EventBody, Feature};
use mint_studio_hardware::engine_link::{link, state_changes, EngineEnd};
use mint_studio_hardware::learn::{add_input, fork, infer_relative_mode, replace_input, save_user_copy, AddOutcome, Captured};
use mint_studio_hardware::ports::{InputHandler, MidiBackend, MidiOut, MidirBackend};
use mint_studio_hardware::registry::{load_dir, LoadedMapping, Origin};
use mint_studio_hardware::runtime::DeviceId;
use mint_studio_hardware::state::GridSize;
use mint_studio_hardware::dispatch::CommandFire;
use mint_studio_hardware::{Catalog, Command, Hardware, Notice, Settings};
use serde_json::{json, Value};

use crate::engine_host::Pump;

const CATALOG: &str = include_str!("../../../../schemas/fixtures/engine-control-paths/valid/catalog.json");
const NOTICE_LOG: usize = 50;

pub type Emit = Arc<dyn Fn(Value) + Send + Sync>;
/// Runs a binding's registry command as its mapping (`mapping`, `command`, `params`) through the control executor;
/// answers the error code of a refusal.
pub type Runner = Arc<dyn Fn(&str, &str, Value) -> Option<String> + Send + Sync>;

struct Active {
    end: EngineEnd,
    hardware: Arc<Hardware>,
}

type Slot = Arc<Mutex<Option<Active>>>;

/// Runs on the engine thread: hands the hardware thread's control writes to the engine and its state back, and restarts the
/// hardware layer (off the engine thread) when the engine's `hello` announces another pad grid.
pub struct HardwarePump {
    slot: Slot,
    service: Weak<HardwareService>,
}

/// The pad grid a `hello` announces: its `grid` when `features` lists `pad_grid`, else none.
fn hello_grid(event: &Event) -> Option<Option<GridSize>> {
    let EventBody::Hello { features, grid, .. } = &event.body else { return None };
    let served = features.as_ref().is_some_and(|f| f.contains(&Feature::PadGrid));
    Some(grid.as_ref().filter(|_| served).map(|g| GridSize { rows: g.rows.get(), columns: g.columns.get() }))
}

impl Pump for HardwarePump {
    fn before(&mut self, engine: &mut mint_studio_engine::Engine) {
        if let Some(active) = self.slot.lock().expect("hardware slot").as_mut() {
            active.end.apply(engine);
        }
    }

    fn after(&mut self, events: &[Event]) {
        if let Some(grid) = events.iter().filter_map(hello_grid).last() {
            if let Some(service) = self.service.upgrade() {
                service.engine_grid_changed(grid);
            }
        }
        if let Some(active) = self.slot.lock().expect("hardware slot").as_ref() {
            for change in state_changes(events) {
                active.hardware.send(Command::State(change));
            }
            for rejection in active.end.rejections(events) {
                active.hardware.send(Command::Rejected(rejection));
            }
        }
    }
}

#[derive(Default)]
struct Observed {
    devices: Vec<Value>,
    captured: HashMap<DeviceId, Captured>,
    learning: Vec<DeviceId>,
    notices: Vec<Value>,
}

pub struct HardwareService {
    catalog: Arc<Catalog>,
    shipped_dir: PathBuf,
    user_dir: PathBuf,
    pins_file: PathBuf,
    backend: Mutex<Box<dyn Fn() -> Box<dyn MidiBackend> + Send>>,
    slot: Slot,
    observed: Arc<Mutex<Observed>>,
    emit: Emit,
    /// The engine's pad grid from its last `hello`; the hardware thread starts with it.
    engine_grid: Mutex<Option<GridSize>>,
    runner: Arc<Mutex<Option<Runner>>>,
    /// Whether the Booth workspace is on screen; each hardware run starts with it.
    booth: Mutex<bool>,
}

/// Whether a binding's params wait for UI state (`{"$from": …}`: the focused deck, the selection).
fn needs_binding(params: &Value) -> bool {
    params.as_object().is_some_and(|fields| fields.values().any(|v| v.get("$from").is_some()))
}

fn describe(mapping: &LoadedMapping) -> Value {
    json!({
        "id": mapping.mapping.id,
        "name": mapping.mapping.name,
        "version": mapping.mapping.version,
        "origin": match mapping.origin { Origin::Shipped => "shipped", Origin::User => "user" },
        "priority": mapping.mapping.matcher.priority,
        "file": mapping.file.as_ref().map(|f| f.display().to_string()),
    })
}

fn notice_json(notice: &Notice) -> Value {
    match notice {
        Notice::DeviceConnected { device, port, mapping, has_output, .. } => json!({"type": "connected", "device": device, "port": port, "mapping": mapping, "hasOutput": has_output}),
        Notice::DeviceDisconnected { device, port, mapping } => json!({"type": "disconnected", "device": device, "port": port, "mapping": mapping}),
        Notice::Rejected(r) => json!({"type": "rejected", "request": r.request, "code": r.code, "message": r.message}),
        Notice::OpenFailed { port, error } => json!({"type": "open_failed", "port": port, "message": error}),
        Notice::OutputError { device, error } => json!({"type": "output_error", "device": device, "message": error}),
        Notice::Learned { device, captured } => json!({"type": "learned", "device": device, "on": captured.on(), "kind": match captured { Captured::Button { .. } => "button", Captured::Continuous { .. } => "continuous", Captured::Relative { .. } => "relative" }}),
        Notice::Command { device, fire } => {
            json!({"type": "command", "device": device, "mapping": fire.mapping, "binding": fire.binding, "command": fire.command, "params": fire.params, "needsBinding": needs_binding(&fire.params)})
        }
        Notice::CommandFailed { device, mapping, binding, command, code } => {
            json!({"type": "command_failed", "device": device, "mapping": mapping, "binding": binding, "command": command, "code": code, "message": format!("{command} from {mapping} failed: {code}")})
        }
        Notice::InstanceState { device, focus, pad_modes, row_offset, column_offset } => {
            json!({"type": "instance_state", "device": device, "focus": focus, "padModes": pad_modes, "rowOffset": row_offset, "columnOffset": column_offset})
        }
        Notice::MappingWarning { mapping, warning } => json!({"type": "mapping_warning", "mapping": mapping, "message": warning.to_string()}),
    }
}

impl HardwareService {
    /// `backend` makes a fresh MIDI backend for each start (and for port listing).
    pub fn new(shipped_dir: PathBuf, user_dir: PathBuf, pins_file: PathBuf, backend: impl Fn() -> Box<dyn MidiBackend> + Send + 'static, emit: Emit) -> Result<HardwareService, String> {
        Ok(HardwareService {
            catalog: Arc::new(Catalog::from_json(CATALOG)?),
            shipped_dir,
            user_dir,
            pins_file,
            backend: Mutex::new(Box::new(backend)),
            slot: Arc::new(Mutex::new(None)),
            observed: Arc::default(),
            emit,
            engine_grid: Mutex::new(None),
            runner: Arc::default(),
            booth: Mutex::new(false),
        })
    }

    pub fn midir(client: &'static str) -> impl Fn() -> Box<dyn MidiBackend> + Send + 'static {
        move || Box::new(Sequencer::new(MidirBackend::new(client), SEQUENCER_DEVICE))
    }

    pub fn pump(self: &Arc<Self>) -> Box<dyn Pump> {
        Box::new(HardwarePump { slot: self.slot.clone(), service: Arc::downgrade(self) })
    }

    /// Mapping state is built for one grid, so a running hardware layer restarts on its own thread when the grid changes.
    fn engine_grid_changed(self: Arc<Self>, grid: Option<GridSize>) {
        let mut current = self.engine_grid.lock().expect("grid lock");
        if *current == grid {
            return;
        }
        *current = grid;
        drop(current);
        let _ = std::thread::Builder::new().name("mint-hardware-restart".into()).spawn(move || {
            if self.slot.lock().expect("hardware slot").take().is_some() {
                self.start();
            }
        });
    }

    fn pins(&self) -> HashMap<String, String> {
        std::fs::read(&self.pins_file).ok().and_then(|bytes| serde_json::from_slice(&bytes).ok()).unwrap_or_default()
    }

    /// The mappings of both folders and the files that failed validation.
    pub fn load_mappings(&self) -> (Vec<LoadedMapping>, Vec<Value>) {
        let (mut all, mut failures) = (Vec::new(), Vec::new());
        for (dir, origin) in [(&self.shipped_dir, Origin::Shipped), (&self.user_dir, Origin::User)] {
            let Ok((loaded, failed)) = load_dir(dir, origin, &self.catalog) else { continue };
            all.extend(loaded);
            failures.extend(failed.into_iter().map(|f| json!({"file": f.file.display().to_string(), "errors": f.errors.iter().map(|e| format!("{}: {}", e.pointer, e.reason)).collect::<Vec<_>>()})));
        }
        (all, failures)
    }

    /// (Re)starts the hardware thread with the current mappings and pins.
    pub fn start(&self) {
        let (all, _) = self.load_mappings();
        let registry = mint_studio_hardware::registry::Registry::new(all);
        let (bridge, end) = link();
        let (notices, incoming) = channel();
        let backend = (self.backend.lock().expect("backend lock"))();
        let hardware = Arc::new(Hardware::start(backend, Box::new(bridge.clone()), Box::new(bridge), registry, Settings { pins: self.pins(), engine_grid: *self.engine_grid.lock().expect("grid lock"), ..Settings::default() }, notices));
        if *self.booth.lock().expect("booth lock") {
            hardware.send(Command::Workspace { booth: true });
        }
        self.watch(incoming, hardware.clone());
        *self.slot.lock().expect("hardware slot") = Some(Active { end, hardware });
    }

    /// Sets how bound registry commands run (the control executor).
    pub fn set_runner(&self, runner: Runner) {
        *self.runner.lock().expect("runner lock") = Some(runner);
    }

    /// The workspace on screen: in Booth, bindings of commands Booth does not offer do nothing.
    pub fn set_workspace(&self, booth: bool) {
        *self.booth.lock().expect("booth lock") = booth;
        if let Ok(hardware) = self.hardware() {
            hardware.send(Command::Workspace { booth });
        }
    }

    /// Runs bound registry commands in order, off the notice thread; a refusal goes back to the hardware layer, which
    /// logs it once per binding. Commands whose params wait for UI state are left to the UI, which gets the notice.
    fn commands(&self, hardware: Arc<Hardware>) -> Sender<(DeviceId, CommandFire)> {
        let (sender, fires) = channel::<(DeviceId, CommandFire)>();
        let runner = self.runner.clone();
        let _ = std::thread::Builder::new().name("mint-hardware-commands".into()).spawn(move || {
            for (device, fire) in fires {
                let run = runner.lock().expect("runner lock").clone();
                let refused = match run {
                    Some(run) => run(&fire.mapping, &fire.command, fire.params.clone()),
                    None => Some("no_app".to_owned()),
                };
                if let Some(code) = refused {
                    hardware.send(Command::CommandFailed { device, binding: fire.binding, command: fire.command, code });
                }
            }
        });
        sender
    }

    /// Notices of one hardware run, to the webview and the Settings log; bound registry commands go to the executor.
    fn watch(&self, incoming: Receiver<Notice>, hardware: Arc<Hardware>) {
        let (observed, emit) = (self.observed.clone(), self.emit.clone());
        observed.lock().expect("observed lock").devices.clear();
        let commands = self.commands(hardware);
        let _ = std::thread::Builder::new().name("mint-hardware-notices".into()).spawn(move || {
            for notice in incoming {
                let value = notice_json(&notice);
                {
                    let mut seen = observed.lock().expect("observed lock");
                    match &notice {
                        Notice::DeviceConnected { .. } => seen.devices.push(value.clone()),
                        Notice::DeviceDisconnected { device, .. } => seen.devices.retain(|d| d["device"] != json!(device)),
                        Notice::Learned { device, captured } => {
                            seen.captured.insert(*device, captured.clone());
                            seen.learning.retain(|d| d != device);
                        }
                        Notice::Command { device, fire } if !needs_binding(&fire.params) => {
                            let _ = commands.send((*device, fire.clone()));
                        }
                        _ => {}
                    }
                    seen.notices.push(value.clone());
                    let excess = seen.notices.len().saturating_sub(NOTICE_LOG);
                    seen.notices.drain(..excess);
                }
                emit(value);
            }
        });
    }

    fn hardware(&self) -> Result<Arc<Hardware>, String> {
        self.slot.lock().expect("hardware slot").as_ref().map(|a| a.hardware.clone()).ok_or_else(|| "the hardware layer is not running".to_owned())
    }

    /// Ports, devices, mappings and recent notices, for the Settings panel.
    pub fn snapshot(&self) -> Value {
        let mut backend = (self.backend.lock().expect("backend lock"))();
        let (inputs, input_error) = match backend.input_ports() {
            Ok(ports) => (ports, None),
            Err(e) => (Vec::new(), Some(e)),
        };
        let outputs = backend.output_ports().unwrap_or_default();
        let (all, failures) = self.load_mappings();
        let registry = mint_studio_hardware::registry::Registry::new(all);
        let seen = self.observed.lock().expect("observed lock");
        json!({
            "running": self.slot.lock().expect("hardware slot").is_some(),
            "ports": {"inputs": inputs, "outputs": outputs, "error": input_error},
            "devices": seen.devices,
            "mappings": registry.mappings().iter().map(describe).collect::<Vec<_>>(),
            "failures": failures,
            "pins": self.pins(),
            "learning": seen.learning,
            "captured": seen.captured.iter().map(|(device, c)| json!({"device": device, "on": c.on()})).collect::<Vec<_>>(),
            "notices": seen.notices,
        })
    }

    /// Chooses the mapping for a port (or clears the choice with `None`) and restarts the hardware thread.
    pub fn pin(&self, port: &str, mapping: Option<&str>) -> Result<(), String> {
        let mut pins = self.pins();
        match mapping {
            Some(id) => pins.insert(port.to_owned(), id.to_owned()),
            None => pins.remove(port),
        };
        if let Some(parent) = self.pins_file.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&self.pins_file, serde_json::to_vec_pretty(&pins).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        self.slot.lock().expect("hardware slot").take();
        self.start();
        Ok(())
    }

    pub fn learn_start(&self, device: DeviceId) -> Result<(), String> {
        let hardware = self.hardware()?;
        self.observed.lock().expect("observed lock").learning.push(device);
        hardware.send(Command::StartLearn { device });
        Ok(())
    }

    pub fn learn_cancel(&self, device: DeviceId) -> Result<(), String> {
        let hardware = self.hardware()?;
        self.observed.lock().expect("observed lock").learning.retain(|d| *d != device);
        hardware.send(Command::CancelLearn { device });
        Ok(())
    }

    /// Binds what the device last captured to `control` in a user copy of its mapping (a shipped mapping is forked), then reloads. Returns the saved file.
    pub fn learn_assign(&self, device: DeviceId, mapping_id: &str, control: &str, replace: bool) -> Result<PathBuf, String> {
        let captured = self.observed.lock().expect("observed lock").captured.get(&device).cloned().ok_or("nothing was captured for this device; press a control first")?;
        let (all, _) = self.load_mappings();
        let found = all.iter().filter(|m| m.mapping.id == mapping_id).max_by_key(|m| m.origin).ok_or_else(|| format!("no mapping {mapping_id:?}"))?;
        let file = found.file.clone().ok_or("the mapping has no file")?;
        let mut doc: Value = serde_json::from_slice(&std::fs::read(&file).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        if found.origin == Origin::Shipped {
            fork(&mut doc, &format!("{}-user", found.mapping.id));
        }
        let mode = match &captured {
            Captured::Relative { values, .. } => infer_relative_mode(values),
            _ => None,
        };
        let entry = captured.input_entry(control, mode);
        match add_input(&mut doc, None, entry.clone())? {
            AddOutcome::Added => {}
            AddOutcome::Conflict { pointer } if replace => replace_input(&mut doc, &pointer, entry)?,
            AddOutcome::Conflict { pointer } => return Err(format!("{} is already bound at {pointer}; assign again with replace to overwrite it", captured.on())),
        }
        let saved = save_user_copy(&self.user_dir, &doc, &self.catalog).map_err(|e| e.to_string())?;
        self.observed.lock().expect("observed lock").captured.remove(&device);
        let (all, _) = self.load_mappings();
        self.hardware()?.send(Command::ReplaceMappings(all));
        Ok(saved)
    }

    #[cfg(test)]
    pub fn capture_for_test(&self, device: DeviceId, captured: Captured) {
        self.observed.lock().expect("observed lock").captured.insert(device, captured);
    }

    pub fn shipped_dir(&self) -> &Path {
        &self.shipped_dir
    }
}

/// The ALSA sequencer device midir opens on Linux; elsewhere there is no such gate.
const SEQUENCER_DEVICE: Option<&str> = if cfg!(target_os = "linux") { Some("/dev/snd/seq") } else { None };

/// Asks the MIDI backend for ports only while its device exists. Without it (WSL, containers) every hot-plug poll would
/// have ALSA print an open failure to stderr; with it absent there are simply no ports, and they appear when it does.
struct Sequencer<B> {
    inner: B,
    device: Option<&'static str>,
}

impl<B: MidiBackend> Sequencer<B> {
    fn new(inner: B, device: Option<&'static str>) -> Self {
        Sequencer { inner, device }
    }

    fn present(&self) -> bool {
        self.device.is_none_or(|device| Path::new(device).exists())
    }
}

impl<B: MidiBackend> MidiBackend for Sequencer<B> {
    fn input_ports(&mut self) -> Result<Vec<String>, String> {
        if self.present() { self.inner.input_ports() } else { Ok(Vec::new()) }
    }
    fn output_ports(&mut self) -> Result<Vec<String>, String> {
        if self.present() { self.inner.output_ports() } else { Ok(Vec::new()) }
    }
    fn open_input(&mut self, index: usize, name: &str, handler: InputHandler) -> Result<Box<dyn Send>, String> {
        self.inner.open_input(index, name, handler)
    }
    fn open_output(&mut self, index: usize, name: &str) -> Result<Box<dyn MidiOut>, String> {
        self.inner.open_output(index, name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoPorts;
    impl MidiBackend for NoPorts {
        fn input_ports(&mut self) -> Result<Vec<String>, String> {
            Ok(vec!["Virtual Controller".into()])
        }
        fn output_ports(&mut self) -> Result<Vec<String>, String> {
            Ok(Vec::new())
        }
        fn open_input(&mut self, _: usize, name: &str, _: InputHandler) -> Result<Box<dyn Send>, String> {
            Err(format!("{name} is not available in tests"))
        }
        fn open_output(&mut self, _: usize, name: &str) -> Result<Box<dyn MidiOut>, String> {
            Err(format!("{name} is not available in tests"))
        }
    }

    fn scratch(name: &str) -> PathBuf {
        crate::testutil::scratch_dir(name)
    }

    #[test]
    fn a_missing_sequencer_device_lists_no_ports_without_asking_the_backend() {
        let mut absent = Sequencer::new(NoPorts, Some("/nonexistent/mint-studio/snd/seq"));
        assert_eq!(absent.input_ports(), Ok(Vec::new()));
        assert_eq!(absent.output_ports(), Ok(Vec::new()));
        let mut ungated = Sequencer::new(NoPorts, None);
        assert_eq!(ungated.input_ports(), Ok(vec!["Virtual Controller".to_string()]));
        let here = env!("CARGO_MANIFEST_DIR");
        let mut present = Sequencer::new(NoPorts, Some(here));
        assert_eq!(present.input_ports(), Ok(vec!["Virtual Controller".to_string()]));
    }

    fn service(root: &Path) -> HardwareService {
        let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../mappings");
        HardwareService::new(shipped, root.join("mappings"), root.join("pins.json"), || Box::new(NoPorts), Arc::new(|_| {})).unwrap()
    }

    #[test]
    fn lists_ports_and_the_shipped_mappings() {
        let hardware = service(&scratch("hw-list"));
        let snapshot = hardware.snapshot();
        assert_eq!(snapshot["ports"]["inputs"][0], "Virtual Controller");
        let ids: Vec<&str> = snapshot["mappings"].as_array().unwrap().iter().filter_map(|m| m["id"].as_str()).collect();
        assert!(ids.len() >= 2, "{ids:?}");
        assert!(snapshot["failures"].as_array().unwrap().is_empty(), "{}", snapshot["failures"]);
    }

    #[test]
    fn learning_forks_a_shipped_mapping_into_the_user_folder() {
        let root = scratch("hw-learn");
        let hardware = service(&root);
        hardware.start();
        let id = "org.mint.mapping.generic-2ch";
        assert!(hardware.learn_assign(7, id, "deck.1.play", false).unwrap_err().contains("nothing was captured"));
        hardware.capture_for_test(7, Captured::Button { on: "midi:note:ch1:0x7E".into() });
        let saved = hardware.learn_assign(7, id, "deck.2.play", false).unwrap();
        assert!(saved.starts_with(root.join("mappings")), "{saved:?}");
        let mappings = hardware.snapshot()["mappings"].clone();
        let user: Vec<&Value> = mappings.as_array().unwrap().iter().filter(|m| m["origin"] == "user").collect();
        assert_eq!(user.len(), 1);
        assert_eq!(user[0]["id"], "org.mint.mapping.generic-2ch-user");
        hardware.capture_for_test(7, Captured::Button { on: "midi:note:ch1:0x0B".into() });
        let conflict = hardware.learn_assign(7, "org.mint.mapping.generic-2ch-user", "deck.2.cue", false).unwrap_err();
        assert!(conflict.contains("already bound"), "{conflict}");
    }

    #[test]
    fn pinning_a_mapping_is_remembered() {
        let root = scratch("hw-pin");
        let hardware = service(&root);
        hardware.start();
        hardware.pin("Virtual Controller", Some("org.mint.mapping.virtual-controller")).unwrap();
        assert_eq!(hardware.snapshot()["pins"]["Virtual Controller"], "org.mint.mapping.virtual-controller");
        hardware.pin("Virtual Controller", None).unwrap();
        assert!(hardware.snapshot()["pins"].as_object().unwrap().is_empty());
    }

    #[test]
    fn the_pad_grid_comes_from_hello_only_with_its_feature() {
        let hello = |features: &str| Event::parse(&format!(r#"{{"v":1,"event":"hello","frame":0,"engine_version":"t","protocol":{{"major":1,"minor":2}},"sample_rate":48000,"features":{features},"grid":{{"rows":8,"columns":8}}}}"#)).unwrap();
        assert_eq!(hello_grid(&hello(r#"["pad_grid"]"#)), Some(Some(GridSize { rows: 8, columns: 8 })));
        assert_eq!(hello_grid(&hello("[]")), Some(None));
    }
}
