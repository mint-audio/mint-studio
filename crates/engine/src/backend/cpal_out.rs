use super::{BackendError, Device, OutputBackend, Render, RenderFactory, Stream, StreamInfo, StreamRequest};
use crate::protocol::{ErrorCode, Host, Mode, OutputMode};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::Arc;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{BufferSize, FromSample, SampleFormat, SampleRate, SizedSample, StreamConfig};

/// The platform's outputs through cpal (CoreAudio, ALSA, JACK).
pub struct Cpal;

struct CpalStream {
    _stream: cpal::Stream,
    info: StreamInfo,
    lost: Arc<AtomicBool>,
}

/// Frames rendered at a time; a callback larger than this is filled in several steps.
const SCRATCH_FRAMES: usize = 4096;

fn host_name() -> Host {
    if cfg!(target_os = "macos") {
        Host::Coreaudio
    } else {
        Host::Alsa
    }
}

impl OutputBackend for Cpal {
    fn open(&self, request: &StreamRequest, device: Option<&str>, render: RenderFactory) -> Result<Box<dyn Stream>, BackendError> {
        let host = cpal::default_host();
        let found = match device {
            Some(id) => host.output_devices().ok().and_then(|mut devices| devices.find(|d| d.name().is_ok_and(|name| name == id))),
            None => host.default_output_device(),
        };
        let device = found.ok_or_else(|| BackendError::new(ErrorCode::DeviceNotFound, device.map_or("no default output device".to_owned(), |id| format!("no output device {id}"))))?;
        let name = device.name().unwrap_or_else(|_| "output".into());
        let default = device.default_output_config().map_err(|e| BackendError::new(ErrorCode::DeviceNotFound, e.to_string()))?;
        let config = StreamConfig { channels: 2, sample_rate: SampleRate(request.sample_rate), buffer_size: BufferSize::Fixed(request.buffer_frames) };
        let render = render(request.sample_rate, super::Pace::Device)?;
        let lost = Arc::new(AtomicBool::new(false));
        let stream = match default.sample_format() {
            SampleFormat::I16 => build::<i16>(&device, &config, render, lost.clone()),
            SampleFormat::I32 => build::<i32>(&device, &config, render, lost.clone()),
            _ => build::<f32>(&device, &config, render, lost.clone()),
        }
        .map_err(|e| BackendError::new(ErrorCode::BufferUnsupported, format!("{} frames at {} Hz: {e}", request.buffer_frames, request.sample_rate)))?;
        stream.play().map_err(|e| BackendError::new(ErrorCode::DeviceBusy, e.to_string()))?;
        let info = StreamInfo {
            host: Some(host_name()),
            mode: OutputMode::Shared,
            realtime: true,
            device_id: name.clone(),
            name,
            sample_rate: request.sample_rate,
            requested_frames: request.buffer_frames,
            granted_frames: request.buffer_frames,
            reported_latency_ms: request.buffer_frames as f64 * 1000.0 / request.sample_rate as f64,
            fallback_from: None,
            realtime_priority: false,
        };
        Ok(Box::new(CpalStream { _stream: stream, info, lost }))
    }

    fn devices(&self) -> Vec<Device> {
        let host = cpal::default_host();
        let default = host.default_output_device().and_then(|d| d.name().ok());
        host.output_devices()
            .map(|devices| {
                devices
                    .filter_map(|device| {
                        let name = device.name().ok()?;
                        Some(Device { is_default: default.as_ref() == Some(&name), id: name.clone(), name, channels: 2, modes: vec![Mode::Shared], min_frames: 32, default_frames: 256, rates: vec![44_100, 48_000], exclusive_formats: Vec::new() })
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    fn host(&self) -> Option<Host> {
        Some(host_name())
    }
}

fn build<T: SizedSample + FromSample<f32>>(device: &cpal::Device, config: &StreamConfig, mut render: Render, lost: Arc<AtomicBool>) -> Result<cpal::Stream, cpal::BuildStreamError> {
    let mut scratch = vec![0f32; SCRATCH_FRAMES * 2];
    device.build_output_stream(
        config,
        move |data: &mut [T], _| {
            for chunk in data.chunks_mut(SCRATCH_FRAMES * 2) {
                let rendered = &mut scratch[..chunk.len()];
                render(rendered);
                for (out, sample) in chunk.iter_mut().zip(rendered.iter()) {
                    *out = T::from_sample(*sample);
                }
            }
        },
        move |e| {
            if matches!(e, cpal::StreamError::DeviceNotAvailable) {
                lost.store(true, Relaxed);
            }
        },
        None,
    )
}

impl Stream for CpalStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }

    fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }
}
