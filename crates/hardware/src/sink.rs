use crate::value::ControlValue;

/// Where mapped control writes go. The engine integration turns each call into one `control.set`.
pub trait ControlSink {
    fn control_set(&mut self, path: &str, value: ControlValue);
}

/// Where feedback state comes from. The engine integration turns each call into `state.subscribe` /
/// `state.unsubscribe`; the answers come back through [`StateChange`].
pub trait StateSource {
    /// Subscribes `paths` at `rate_hz` under `id`; the same `id` replaces that subscription.
    fn subscribe(&mut self, id: &str, paths: &[String], rate_hz: u32);
    fn unsubscribe(&mut self, id: &str);
}

/// One `control.changed` event.
#[derive(Clone, Debug, PartialEq)]
pub struct StateChange {
    pub subscription: String,
    pub snapshot: bool,
    pub changes: Vec<(String, ControlValue)>,
}

/// The engine refused something the hardware side asked for (`error` event with the hardware client).
#[derive(Clone, Debug, PartialEq)]
pub struct Rejection {
    /// What was asked, e.g. `control.set deck.1.play` or `state.subscribe mapping.x.0`.
    pub request: String,
    /// The engine's snake_case error code, e.g. `control_read_only`.
    pub code: String,
    pub message: String,
}
