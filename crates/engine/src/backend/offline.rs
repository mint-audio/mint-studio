use super::{BackendError, Device, OutputBackend, Render, RenderFactory, Stream, StreamInfo, StreamRequest};
use crate::protocol::{Host, OutputMode};

/// Renders as fast as it is asked to, in callbacks of the requested size. Tests and export use it.
pub struct Offline;

struct OfflineStream {
    render: Render,
    info: StreamInfo,
}

impl OutputBackend for Offline {
    fn open(&self, request: &StreamRequest, _device: Option<&str>, render: RenderFactory) -> Result<Box<dyn Stream>, BackendError> {
        let info = StreamInfo {
            host: None,
            mode: OutputMode::None,
            realtime: false,
            device_id: "offline".into(),
            name: "Offline renderer".into(),
            sample_rate: request.sample_rate,
            requested_frames: request.buffer_frames,
            granted_frames: request.buffer_frames,
            reported_latency_ms: 0.0,
            fallback_from: None,
            realtime_priority: false,
        };
        Ok(Box::new(OfflineStream { render: render(request.sample_rate, super::Pace::Offline)?, info }))
    }

    fn devices(&self) -> Vec<Device> {
        Vec::new()
    }

    fn host(&self) -> Option<Host> {
        None
    }
}

impl Stream for OfflineStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }

    fn pull(&mut self, frames: usize) -> Option<Vec<f32>> {
        let callback = self.info.granted_frames as usize;
        let mut out = vec![0.0; frames * 2];
        for chunk in out.chunks_mut(callback * 2) {
            (self.render)(chunk);
        }
        Some(out)
    }
}
