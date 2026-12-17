//! MIDI port access (midir) and hot-plug detection by polling.

use std::collections::HashSet;

use midir::{Ignore, MidiInput, MidiOutput};

/// Receives each complete inbound message on the backend's callback thread.
pub type InputHandler = Box<dyn FnMut(&[u8]) + Send>;

pub trait MidiOut: Send {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String>;
}

/// A MIDI backend. Connections close when the returned handle is dropped.
pub trait MidiBackend: Send {
    fn input_ports(&mut self) -> Result<Vec<String>, String>;
    fn output_ports(&mut self) -> Result<Vec<String>, String>;
    /// Opens input port `index` of the current enumeration, which must still be called `name`.
    fn open_input(&mut self, index: usize, name: &str, handler: InputHandler) -> Result<Box<dyn Send>, String>;
    fn open_output(&mut self, index: usize, name: &str) -> Result<Box<dyn MidiOut>, String>;
}

/// The real thing: WinMM, CoreMIDI or ALSA through midir.
pub struct MidirBackend {
    client: String,
}

impl MidirBackend {
    pub fn new(client: &str) -> Self {
        Self { client: client.to_string() }
    }
}

struct MidirOut(midir::MidiOutputConnection);

impl MidiOut for MidirOut {
    fn send(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.0.send(bytes).map_err(|e| e.to_string())
    }
}

impl MidiBackend for MidirBackend {
    fn input_ports(&mut self) -> Result<Vec<String>, String> {
        let input = MidiInput::new(&self.client).map_err(|e| e.to_string())?;
        input.ports().iter().map(|p| input.port_name(p).map_err(|e| e.to_string())).collect()
    }

    fn output_ports(&mut self) -> Result<Vec<String>, String> {
        let output = MidiOutput::new(&self.client).map_err(|e| e.to_string())?;
        output.ports().iter().map(|p| output.port_name(p).map_err(|e| e.to_string())).collect()
    }

    fn open_input(&mut self, index: usize, name: &str, mut handler: InputHandler) -> Result<Box<dyn Send>, String> {
        let mut input = MidiInput::new(&self.client).map_err(|e| e.to_string())?;
        input.ignore(Ignore::TimeAndActiveSense);
        let ports = input.ports();
        let port = ports.get(index).filter(|p| input.port_name(p).is_ok_and(|n| n == name)).ok_or_else(|| format!("input port {name:?} is gone"))?;
        let connection = input.connect(port, "mint-studio-input", move |_, bytes, ()| handler(bytes), ()).map_err(|e| e.to_string())?;
        Ok(Box::new(connection))
    }

    fn open_output(&mut self, index: usize, name: &str) -> Result<Box<dyn MidiOut>, String> {
        let output = MidiOutput::new(&self.client).map_err(|e| e.to_string())?;
        let ports = output.ports();
        let port = ports.get(index).filter(|p| output.port_name(p).is_ok_and(|n| n == name)).ok_or_else(|| format!("output port {name:?} is gone"))?;
        let connection = output.connect(port, "mint-studio-output").map_err(|e| e.to_string())?;
        Ok(Box::new(MidirOut(connection)))
    }
}

/// A port is its name plus how many ports of that name came before it, so identical controllers differ.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PortId {
    pub name: String,
    pub ordinal: usize,
}

pub fn port_ids(names: &[String]) -> Vec<PortId> {
    names.iter().enumerate().map(|(i, name)| PortId { name: name.clone(), ordinal: names[..i].iter().filter(|n| *n == name).count() }).collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PortEvent {
    Appeared(PortId),
    Disappeared(PortId),
}

/// Diffs successive port lists. After the first list, a change counts only once two consecutive
/// polls agree on it.
#[derive(Default)]
pub struct PortWatcher {
    confirmed: Option<Vec<PortId>>,
    candidate: Option<Vec<PortId>>,
}

impl PortWatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn ports(&self) -> &[PortId] {
        self.confirmed.as_deref().unwrap_or(&[])
    }

    pub fn observe(&mut self, names: &[String]) -> Vec<PortEvent> {
        let seen = port_ids(names);
        let Some(confirmed) = &self.confirmed else {
            self.confirmed = Some(seen.clone());
            return seen.into_iter().map(PortEvent::Appeared).collect();
        };
        if *confirmed == seen {
            self.candidate = None;
            return Vec::new();
        }
        if self.candidate.as_ref() != Some(&seen) {
            self.candidate = Some(seen);
            return Vec::new();
        }
        let before: HashSet<&PortId> = confirmed.iter().collect();
        let after: HashSet<&PortId> = seen.iter().collect();
        let mut events: Vec<PortEvent> = confirmed.iter().filter(|p| !after.contains(p)).cloned().map(PortEvent::Disappeared).collect();
        events.extend(seen.iter().filter(|p| !before.contains(p)).cloned().map(PortEvent::Appeared));
        self.confirmed = Some(seen);
        self.candidate = None;
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    fn id(name: &str, ordinal: usize) -> PortId {
        PortId { name: name.into(), ordinal }
    }

    #[test]
    fn changes_need_two_consecutive_polls() {
        let mut w = PortWatcher::new();
        assert_eq!(w.observe(&names(&["A"])), vec![PortEvent::Appeared(id("A", 0))]);
        assert!(w.observe(&names(&["A", "B"])).is_empty());
        assert_eq!(w.observe(&names(&["A", "B"])), vec![PortEvent::Appeared(id("B", 0))]);
        // A flicker that reverts within one poll never surfaces.
        assert!(w.observe(&names(&["A"])).is_empty());
        assert!(w.observe(&names(&["A", "B"])).is_empty());
        assert!(w.observe(&names(&["A"])).is_empty());
        assert_eq!(w.observe(&names(&["A"])), vec![PortEvent::Disappeared(id("B", 0))]);
    }

    #[test]
    fn identical_names_are_told_apart_by_ordinal() {
        let mut w = PortWatcher::new();
        w.observe(&names(&["Pad", "Pad"]));
        w.observe(&names(&["Pad"]));
        assert_eq!(w.observe(&names(&["Pad"])), vec![PortEvent::Disappeared(id("Pad", 1))]);
    }
}
