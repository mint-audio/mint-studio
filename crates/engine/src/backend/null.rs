//! The null realtime backend: no device, but the clock runs. A thread pulls 256-frame blocks at the engine rate in real
//! time and discards them, so decks, scheduling, meters and recording behave as with a device (docs/engine-protocol.md,
//! "Running without a device").
use super::{BackendError, Device, OutputBackend, Pace, RenderFactory, Stream, StreamInfo, StreamRequest};
use crate::protocol::{ErrorCode, Host, OutputMode};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Frames the null backend pulls at a time.
pub const NULL_FRAMES: u32 = 256;
/// When the thread has fallen this far behind (a suspended machine), it starts counting again from now.
const GIVE_UP: Duration = Duration::from_millis(500);

pub struct Null;

struct NullStream {
    info: StreamInfo,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for NullStream {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

impl Stream for NullStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }
}

impl OutputBackend for Null {
    fn open(&self, request: &StreamRequest, _device: Option<&str>, render: RenderFactory) -> Result<Box<dyn Stream>, BackendError> {
        let rate = request.sample_rate;
        let mut render = render(rate, Pace::Clock)?;
        let stop = Arc::new(AtomicBool::new(false));
        let flag = stop.clone();
        let period = Duration::from_secs_f64(NULL_FRAMES as f64 / rate as f64);
        let thread = std::thread::Builder::new()
            .name("null-output".into())
            .spawn(move || {
                let mut block = vec![0f32; NULL_FRAMES as usize * 2];
                let mut next = Instant::now();
                while !flag.load(Relaxed) {
                    render(&mut block);
                    next += period;
                    let now = Instant::now();
                    if now > next + GIVE_UP {
                        next = now;
                    } else if next > now {
                        std::thread::sleep(next - now);
                    }
                }
            })
            .map_err(|e| BackendError::new(ErrorCode::Internal, e.to_string()))?;
        let info = StreamInfo {
            host: None,
            mode: OutputMode::None,
            realtime: true,
            device_id: "none".into(),
            name: "No output device".into(),
            sample_rate: rate,
            requested_frames: NULL_FRAMES,
            granted_frames: NULL_FRAMES,
            reported_latency_ms: 0.0,
            fallback_from: None,
            realtime_priority: false,
        };
        Ok(Box::new(NullStream { info, stop, thread: Some(thread) }))
    }

    fn devices(&self) -> Vec<Device> {
        Vec::new()
    }

    fn host(&self) -> Option<Host> {
        None
    }
}
