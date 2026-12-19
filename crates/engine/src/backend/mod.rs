//! Where the engine's callback gets its stream: a device, or the caller when rendering offline.
use crate::protocol::{ErrorCode, Host, Mode, OutputMode, SampleFormat};

mod null;
mod offline;
pub use null::{Null, NULL_FRAMES};
pub use offline::Offline;

#[cfg(not(windows))]
mod cpal_out;
#[cfg(not(windows))]
pub use cpal_out::Cpal;

#[cfg(windows)]
mod wasapi;
#[cfg(windows)]
pub use wasapi::Wasapi;

/// What the engine asks of the output; a backend may grant something else and says so in `StreamInfo`.
#[derive(Clone, Debug)]
pub struct StreamRequest {
    pub mode: Mode,
    pub buffer_frames: u32,
    pub sample_rate: u32,
    pub sample_format: Option<SampleFormat>,
    pub allow_fallback: bool,
}

impl Default for StreamRequest {
    fn default() -> Self {
        Self { mode: if cfg!(windows) { Mode::Exclusive } else { Mode::Shared }, buffer_frames: 256, sample_rate: 48_000, sample_format: None, allow_fallback: true }
    }
}

/// What the backend granted.
#[derive(Clone, Debug)]
pub struct StreamInfo {
    /// `None` for the null and the offline stream, which have no device.
    pub host: Option<Host>,
    /// `None` for the null and the offline stream.
    pub mode: OutputMode,
    /// Whether the stream pulls frames by itself in real time (a device or the null backend); an offline stream renders
    /// when it is asked to.
    pub realtime: bool,
    pub device_id: String,
    pub name: String,
    pub sample_rate: u32,
    pub requested_frames: u32,
    pub granted_frames: u32,
    pub reported_latency_ms: f64,
    /// The mode that was asked for and why it was not used.
    pub fallback_from: Option<(Mode, String)>,
    /// Whether the callback thread got the platform's real-time priority.
    pub realtime_priority: bool,
}

#[derive(Debug)]
pub struct BackendError {
    pub code: ErrorCode,
    pub message: String,
}

impl BackendError {
    pub fn new(code: ErrorCode, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }
}

impl std::fmt::Display for BackendError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for BackendError {}

/// What a stream calls to fill its buffers with interleaved stereo.
pub type Render = Box<dyn FnMut(&mut [f32]) + Send>;

/// How a stream calls its render function.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pace {
    /// A device's callback: a late wake-up is a dropout the audience hears.
    Device,
    /// The null backend's thread, in real time with nothing to hear: a late wake-up is no dropout.
    Clock,
    /// Offline rendering, as fast as it can and waiting for audio that is still loading.
    Offline,
}

/// Builds the render function once the stream's sample rate is known, and how the stream paces it.
pub type RenderFactory = Box<dyn FnOnce(u32, Pace) -> Result<Render, BackendError> + Send>;

/// An output device as the backend lists it.
#[derive(Clone, Debug)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub is_default: bool,
    pub channels: u32,
    pub modes: Vec<Mode>,
    pub min_frames: u32,
    pub default_frames: u32,
    pub rates: Vec<u32>,
    pub exclusive_formats: Vec<SampleFormat>,
}

pub trait OutputBackend: Send {
    /// Opens a stream on a device (the default one for `None`) that calls the render function the factory makes.
    fn open(&self, request: &StreamRequest, device: Option<&str>, render: RenderFactory) -> Result<Box<dyn Stream>, BackendError>;

    fn devices(&self) -> Vec<Device>;

    /// The host the devices belong to; `None` for a backend without devices.
    fn host(&self) -> Option<Host>;
}

/// An open stream; dropping it stops it.
pub trait Stream {
    fn info(&self) -> &StreamInfo;

    /// Whether the device went away and the stream stopped playing.
    fn lost(&self) -> bool {
        false
    }

    /// Renders frames of interleaved stereo now. Only an offline stream does; a device pulls by itself and answers `None`.
    fn pull(&mut self, _frames: usize) -> Option<Vec<f32>> {
        None
    }
}
