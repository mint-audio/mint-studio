// Adapted from spikes/audio/src/wasapi.rs (the measured prototype): the same exclusive and IAudioClient3 setup, now
// feeding the engine's mixer instead of a sine.
//! WASAPI output on Windows: exclusive mode by default, shared mode (IAudioClient3 low-latency period) as the fallback.
use super::{BackendError, Device, OutputBackend, Render, RenderFactory, Stream, StreamInfo, StreamRequest};
use crate::protocol::{ErrorCode, Host, Mode, OutputMode, SampleFormat};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::sync::mpsc::channel;
use std::sync::Arc;
use std::thread::JoinHandle;
use windows::core::Interface;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

/// The engine's own WASAPI backend on the default render endpoint.
pub struct Wasapi;

struct WasapiStream {
    info: StreamInfo,
    stop: Arc<AtomicBool>,
    lost: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for WasapiStream {
    fn drop(&mut self) {
        self.stop.store(true, Relaxed);
        if let Some(thread) = self.thread.take() {
            thread.join().ok();
        }
    }
}

impl Stream for WasapiStream {
    fn info(&self) -> &StreamInfo {
        &self.info
    }

    fn lost(&self) -> bool {
        self.lost.load(Relaxed)
    }
}

impl OutputBackend for Wasapi {
    fn open(&self, request: &StreamRequest, device: Option<&str>, render: RenderFactory) -> Result<Box<dyn Stream>, BackendError> {
        let (tx, rx) = channel();
        let stop = Arc::new(AtomicBool::new(false));
        let lost = Arc::new(AtomicBool::new(false));
        let thread = {
            let (request, stop, lost, device) = (request.clone(), stop.clone(), lost.clone(), device.map(str::to_owned));
            std::thread::Builder::new()
                .name("wasapi-output".into())
                .spawn(move || {
                    // SAFETY: the thread owns every COM object it makes and drops them before it ends.
                    unsafe { run(&request, device.as_deref(), render, &stop, &lost, tx) }
                })
                .map_err(|e| BackendError::new(ErrorCode::Internal, e.to_string()))?
        };
        match rx.recv() {
            Ok(Ok(info)) => Ok(Box::new(WasapiStream { info, stop, lost, thread: Some(thread) })),
            Ok(Err(e)) => {
                thread.join().ok();
                Err(e)
            }
            Err(_) => Err(BackendError::new(ErrorCode::Internal, "the output thread ended before it opened")),
        }
    }

    fn devices(&self) -> Vec<Device> {
        list_devices()
    }

    fn host(&self) -> Option<Host> {
        Some(Host::Wasapi)
    }
}

#[derive(Clone, Copy, Debug)]
enum Sample {
    I16,
    I24,
    I32,
    F32,
}

impl From<SampleFormat> for Sample {
    fn from(format: SampleFormat) -> Self {
        match format {
            SampleFormat::I16 => Sample::I16,
            SampleFormat::I24 => Sample::I24,
            SampleFormat::I32 => Sample::I32,
            SampleFormat::F32 => Sample::F32,
        }
    }
}

impl Sample {
    fn bytes(self) -> u16 {
        match self {
            Sample::I16 => 2,
            Sample::I24 => 3,
            Sample::I32 | Sample::F32 => 4,
        }
    }

    fn wave_format(self, rate: u32) -> WAVEFORMATEX {
        let block = 2 * self.bytes();
        WAVEFORMATEX { wFormatTag: if matches!(self, Sample::F32) { 3 } else { 1 }, nChannels: 2, nSamplesPerSec: rate, nAvgBytesPerSec: rate * block as u32, nBlockAlign: block, wBitsPerSample: self.bytes() * 8, cbSize: 0 }
    }
}

struct Opened {
    client: IAudioClient,
    rate: u32,
    sample: Sample,
    channels: usize,
    exclusive: bool,
    /// Frames the device takes per wake.
    period: u32,
    buffer: u32,
}

/// The error HRESULT of an exclusive buffer that is not a multiple of what the device wants.
const BUFFER_NOT_ALIGNED: u32 = 0x8889_0019;

unsafe fn open_exclusive(device: &IMMDevice, request: &StreamRequest) -> Result<Opened, String> {
    let probe: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
    let (mut default, mut minimum) = (0i64, 0i64);
    probe.GetDevicePeriod(Some(&mut default), Some(&mut minimum)).map_err(|e| e.to_string())?;
    let wanted = (10_000_000f64 * request.buffer_frames as f64 / request.sample_rate as f64) as i64;
    let mut rates = vec![request.sample_rate, 48_000, 44_100, 96_000];
    rates.dedup();
    let formats: Vec<Sample> = request.sample_format.map(|f| vec![f.into()]).unwrap_or_else(|| vec![Sample::I16, Sample::I32, Sample::I24, Sample::F32]);
    let mut last = "no format worked".to_string();
    for rate in rates {
        for sample in &formats {
            let format = sample.wave_format(rate);
            let mut client: IAudioClient = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
            if client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &format, None).is_err() {
                last = format!("{rate} Hz {sample:?} is not supported in exclusive mode");
                continue;
            }
            let mut period = wanted.max(minimum);
            let mut result = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, &format, None);
            if result.as_ref().is_err_and(|e| e.code().0 as u32 == BUFFER_NOT_ALIGNED) {
                let frames = client.GetBufferSize().map_err(|e| e.to_string())?;
                period = (10_000_000f64 * frames as f64 / rate as f64 + 0.5) as i64;
                client = device.Activate(CLSCTX_ALL, None).map_err(|e| e.to_string())?;
                result = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, &format, None);
            }
            match result {
                Ok(()) => {
                    let buffer = client.GetBufferSize().map_err(|e| e.to_string())?;
                    return Ok(Opened { client, rate, sample: *sample, channels: 2, exclusive: true, period: buffer, buffer });
                }
                Err(e) => last = format!("{rate} Hz {sample:?}: {e}"),
            }
        }
    }
    Err(last)
}

unsafe fn open_shared(device: &IMMDevice, request: &StreamRequest) -> Result<Opened, String> {
    let client3: IAudioClient3 = device.Activate(CLSCTX_ALL, None).map_err(|e| format!("IAudioClient3: {e}"))?;
    let mix = client3.GetMixFormat().map_err(|e| e.to_string())?;
    let (rate, channels, bits, tag) = ((*mix).nSamplesPerSec, (*mix).nChannels as usize, (*mix).wBitsPerSample, (*mix).wFormatTag);
    let float = tag == 3 || (tag == 0xFFFE && bits == 32 && std::ptr::read_unaligned(std::ptr::addr_of!((*(mix as *const WAVEFORMATEXTENSIBLE)).SubFormat)).data1 == 3);
    let sample = match (float, bits) {
        (true, 32) => Sample::F32,
        (false, 16) => Sample::I16,
        (false, 32) => Sample::I32,
        _ => {
            CoTaskMemFree(Some(mix as *const _));
            return Err(format!("the shared mix format ({bits}-bit, tag {tag}) is not one the engine converts to"));
        }
    };
    let (mut default, mut fundamental, mut minimum, mut maximum) = (0u32, 0u32, 0u32, 0u32);
    let periods = client3.GetSharedModeEnginePeriod(mix, &mut default, &mut fundamental, &mut minimum, &mut maximum);
    let result = periods.and_then(|()| {
        let step = fundamental.max(1);
        let period = request.buffer_frames.div_ceil(step) * step;
        let period = period.clamp(minimum, maximum);
        client3.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, mix, None).map(|()| period)
    });
    CoTaskMemFree(Some(mix as *const _));
    let period = result.map_err(|e| e.to_string())?;
    let client: IAudioClient = client3.cast().map_err(|e| e.to_string())?;
    let buffer = client.GetBufferSize().map_err(|e| e.to_string())?;
    Ok(Opened { client, rate, sample, channels, exclusive: false, period, buffer })
}

unsafe fn run(request: &StreamRequest, wanted: Option<&str>, render_factory: RenderFactory, stop: &AtomicBool, lost: &AtomicBool, ready: std::sync::mpsc::Sender<Result<StreamInfo, BackendError>>) {
    let failed = |code: ErrorCode, message: String| {
        ready.send(Err(BackendError::new(code, message))).ok();
    };
    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    let device = match CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL).and_then(|e| match wanted {
        Some(id) => e.GetDevice(&windows::core::HSTRING::from(id)),
        None => e.GetDefaultAudioEndpoint(eRender, eConsole),
    }) {
        Ok(device) => device,
        Err(e) => return failed(ErrorCode::DeviceNotFound, e.to_string()),
    };
    let mut fallback_from = None;
    let opened = match request.mode {
        Mode::Exclusive => match open_exclusive(&device, request) {
            Ok(opened) => opened,
            Err(reason) if request.allow_fallback => match open_shared(&device, request) {
                Ok(opened) => {
                    fallback_from = Some((Mode::Exclusive, reason));
                    opened
                }
                Err(e) => return failed(ErrorCode::ExclusiveUnavailable, format!("exclusive: {reason}; shared: {e}")),
            },
            Err(reason) => return failed(ErrorCode::ExclusiveUnavailable, reason),
        },
        Mode::Shared => match open_shared(&device, request) {
            Ok(opened) => opened,
            Err(e) => return failed(ErrorCode::DeviceBusy, e),
        },
        Mode::Asio => return failed(ErrorCode::FormatUnsupported, "ASIO is not built into this engine".into()),
    };
    let client = &opened.client;
    let (events, render): (_, IAudioRenderClient) = match (CreateEventW(None, false, false, None), client.GetService()) {
        (Ok(events), Ok(render)) => (events, render),
        (Err(e), _) | (_, Err(e)) => return failed(ErrorCode::DeviceBusy, e.to_string()),
    };
    if let Err(e) = client.SetEventHandle(events) {
        return failed(ErrorCode::DeviceBusy, e.to_string());
    }
    let mut task = 0u32;
    let priority = AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task);
    let device_id = device.GetId().ok().and_then(|id| id.to_string().ok()).unwrap_or_else(|| "default".into());
    let latency_ms = client.GetStreamLatency().map(|l| l as f64 / 10_000.0).unwrap_or(0.0).max(opened.buffer as f64 * 1000.0 / opened.rate as f64);
    let info = StreamInfo {
        host: Some(Host::Wasapi),
        mode: if opened.exclusive { OutputMode::Exclusive } else { OutputMode::Shared },
        realtime: true,
        device_id,
        name: friendly_name(&device).unwrap_or_else(|| "Render endpoint".into()),
        sample_rate: opened.rate,
        requested_frames: request.buffer_frames,
        granted_frames: opened.period,
        reported_latency_ms: latency_ms,
        fallback_from,
        realtime_priority: priority.is_ok(),
    };
    let mut render_fn = match render_factory(opened.rate, super::Pace::Device) {
        Ok(render_fn) => render_fn,
        Err(e) => {
            ready.send(Err(e)).ok();
            return;
        }
    };
    let mut scratch = vec![0f32; opened.buffer as usize * 2];
    // The first buffer is filled before the stream starts, as the device wants.
    let prime = write(&render, &mut render_fn, &mut scratch, opened.buffer, &opened);
    if let Err(e) = prime.and_then(|()| client.Start()) {
        return failed(ErrorCode::DeviceBusy, e.to_string());
    }
    ready.send(Ok(info)).ok();
    while !stop.load(Relaxed) {
        if WaitForSingleObject(events, 1000) != WAIT_OBJECT_0 {
            continue;
        }
        let frames = if opened.exclusive { opened.buffer } else { opened.buffer - client.GetCurrentPadding().unwrap_or(0) };
        // A device that went away fails its buffer calls; the engine moves to another device or the null backend.
        if frames > 0 && write(&render, &mut render_fn, &mut scratch, frames, &opened).is_err() {
            lost.store(true, Relaxed);
            break;
        }
    }
    let _ = client.Stop();
    if let Ok(handle) = priority {
        let _ = AvRevertMmThreadCharacteristics(handle);
    }
    let _ = CloseHandle(events);
}

unsafe fn write(render: &IAudioRenderClient, mixer: &mut Render, scratch: &mut [f32], frames: u32, format: &Opened) -> windows::core::Result<()> {
    let rendered = &mut scratch[..frames as usize * 2];
    mixer(rendered);
    let data = render.GetBuffer(frames)?;
    let count = frames as usize * format.channels;
    let pair = |frame: usize, channel: usize| if channel < 2 { rendered[frame * 2 + channel] } else { 0.0 };
    match format.sample {
        Sample::F32 => std::slice::from_raw_parts_mut(data as *mut f32, count).iter_mut().enumerate().for_each(|(at, out)| *out = pair(at / format.channels, at % format.channels)),
        Sample::I16 => std::slice::from_raw_parts_mut(data as *mut i16, count).iter_mut().enumerate().for_each(|(at, out)| *out = (pair(at / format.channels, at % format.channels) * 32767.0) as i16),
        Sample::I32 => std::slice::from_raw_parts_mut(data as *mut i32, count).iter_mut().enumerate().for_each(|(at, out)| *out = (pair(at / format.channels, at % format.channels) * 2_147_483_647.0) as i32),
        Sample::I24 => std::slice::from_raw_parts_mut(data, count * 3).chunks_exact_mut(3).enumerate().for_each(|(at, out)| out.copy_from_slice(&((pair(at / format.channels, at % format.channels) * 8_388_607.0) as i32).to_le_bytes()[..3])),
    }
    render.ReleaseBuffer(frames, 0)
}

unsafe fn friendly_name(device: &IMMDevice) -> Option<String> {
    let store = device.OpenPropertyStore(STGM_READ).ok()?;
    let value = store.GetValue(&PKEY_Device_FriendlyName).ok()?;
    let name = windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc(&value).ok()?;
    let text = name.to_string().ok();
    CoTaskMemFree(Some(name.0 as *const _));
    text
}

/// Whether exclusive mode takes this format at this rate.
unsafe fn exclusive_takes(device: &IMMDevice, rate: u32, sample: Sample) -> bool {
    device.Activate::<IAudioClient>(CLSCTX_ALL, None).is_ok_and(|client| client.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &sample.wave_format(rate), None).is_ok())
}

unsafe fn describe(device: &IMMDevice, is_default: bool) -> Option<Device> {
    let id = device.GetId().ok()?.to_string().ok()?;
    let client: IAudioClient = device.Activate(CLSCTX_ALL, None).ok()?;
    let (mut default, mut minimum) = (0i64, 0i64);
    client.GetDevicePeriod(Some(&mut default), Some(&mut minimum)).ok()?;
    let frames = |period: i64| (period as f64 * 48_000.0 / 10_000_000.0).round() as u32;
    let samples = [(Sample::I16, SampleFormat::I16), (Sample::I24, SampleFormat::I24), (Sample::I32, SampleFormat::I32), (Sample::F32, SampleFormat::F32)];
    let exclusive_formats: Vec<SampleFormat> = samples.iter().filter(|(probe, _)| exclusive_takes(device, 48_000, *probe)).map(|(_, format)| *format).collect();
    let rates = [44_100, 48_000, 88_200, 96_000].into_iter().filter(|rate| samples.iter().any(|(probe, _)| exclusive_takes(device, *rate, *probe))).collect();
    Some(Device {
        name: friendly_name(device).unwrap_or_else(|| id.clone()),
        id,
        is_default,
        channels: 2,
        modes: if exclusive_formats.is_empty() { vec![Mode::Shared] } else { vec![Mode::Exclusive, Mode::Shared] },
        min_frames: frames(minimum),
        default_frames: frames(default),
        rates,
        exclusive_formats,
    })
}

fn list_devices() -> Vec<Device> {
    // SAFETY: the COM objects made here are dropped before the function ends.
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) else { return Vec::new() };
        let default = enumerator.GetDefaultAudioEndpoint(eRender, eConsole).ok().and_then(|d| d.GetId().ok()).and_then(|id| id.to_string().ok());
        let Ok(collection) = enumerator.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE) else { return Vec::new() };
        let count = collection.GetCount().unwrap_or(0);
        (0..count)
            .filter_map(|i| collection.Item(i).ok())
            .filter_map(|device| {
                let is_default = device.GetId().ok().and_then(|id| id.to_string().ok()) == default;
                describe(&device, is_default)
            })
            .collect()
    }
}
