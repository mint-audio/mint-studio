//! Raw WASAPI probes cpal does not expose: IAudioClient3 low-latency shared mode and exclusive mode (event-driven).
use std::time::{Duration, Instant};
use windows::core::Interface;
use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
use windows::Win32::Media::Audio::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::Threading::*;

struct Stats {
    wake_ms: Vec<f64>,
    frames: Vec<u32>,
    underruns: usize,
    timeouts: usize,
}

fn report(label: &str, rate: u32, st: &mut Stats, latency_ms: f64) {
    let mut p: Vec<f64> = st.wake_ms.windows(2).skip(4).map(|w| w[1] - w[0]).collect();
    p.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if p.is_empty() {
        println!("{label}: no data");
        return;
    }
    let mean = p.iter().sum::<f64>() / p.len() as f64;
    let sd = (p.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / p.len() as f64).sqrt();
    let mut f = st.frames.clone();
    f.sort();
    let fr = f[f.len() / 2];
    let nominal = fr as f64 / rate as f64 * 1000.0;
    let late = p.iter().filter(|x| **x > 2.0 * nominal).count();
    println!(
        "{label}: frames/wake={fr} nominal={nominal:.2}ms period(median/sd/p99/max)={:.2}/{sd:.2}/{:.2}/{:.2}ms late(>2x)={late} starved={} timeouts={} wakes={} streamLatency={latency_ms:.2}ms",
        p[p.len() / 2], p[(p.len() as f64 * 0.99) as usize], p[p.len() - 1], st.underruns, st.timeouts, st.wake_ms.len()
    );
}

unsafe fn run_client(client: &IAudioClient, fmt: *const WAVEFORMATEX, exclusive: bool, secs: f64, label: &str) -> windows::core::Result<()> {
    let rate = (*fmt).nSamplesPerSec;
    let ch = (*fmt).nChannels as usize;
    let bits = (*fmt).wBitsPerSample;
    let tag = (*fmt).wFormatTag;
    let is_float = tag == 3 || (tag == 0xFFFE && bits == 32 && {
        let ext = fmt as *const WAVEFORMATEXTENSIBLE;
        let sub = std::ptr::read_unaligned(std::ptr::addr_of!((*ext).SubFormat));
        sub.data1 == 3
    });
    let ev = CreateEventW(None, false, false, None)?;
    client.SetEventHandle(ev)?;
    let render: IAudioRenderClient = client.GetService()?;
    let size = client.GetBufferSize()?;
    let mut task = 0u32;
    let mmcss = AvSetMmThreadCharacteristicsW(windows::core::w!("Pro Audio"), &mut task);
    let write = |render: &IAudioRenderClient, n: u32, phase: &mut f32| -> windows::core::Result<()> {
        let p = render.GetBuffer(n)?;
        for i in 0..n as usize {
            let v = 0.1 * (*phase).sin();
            *phase += 2.0 * std::f32::consts::PI * 440.0 / rate as f32;
            for c in 0..ch {
                if is_float {
                    *(p as *mut f32).add(i * ch + c) = v;
                } else if bits == 16 {
                    *(p as *mut i16).add(i * ch + c) = (v * 32767.0) as i16;
                } else {
                    *(p as *mut i32).add(i * ch + c) = (v * 2147483647.0) as i32;
                }
            }
        }
        render.ReleaseBuffer(n, 0)
    };
    let mut phase = 0f32;
    write(&render, size, &mut phase)?;
    client.Start()?;
    let start = Instant::now();
    let mut st = Stats { wake_ms: vec![], frames: vec![], underruns: 0, timeouts: 0 };
    while start.elapsed() < Duration::from_secs_f64(secs) {
        if WaitForSingleObject(ev, 1000) != WAIT_OBJECT_0 {
            st.timeouts += 1;
            continue;
        }
        st.wake_ms.push(start.elapsed().as_secs_f64() * 1000.0);
        let avail = if exclusive {
            size
        } else {
            let pad = client.GetCurrentPadding()?;
            if pad == 0 {
                st.underruns += 1;
            }
            size - pad
        };
        st.frames.push(avail);
        if avail > 0 {
            write(&render, avail, &mut phase)?;
        }
    }
    let lat = client.GetStreamLatency().map(|l| l as f64 / 10000.0).unwrap_or(0.0);
    client.Stop()?;
    if let Ok(h) = &mmcss {
        let _ = AvRevertMmThreadCharacteristics(*h);
    }
    let _ = CloseHandle(ev);
    println!("  bufferSize={size} frames ({:.2} ms) mmcss={}", size as f64 / rate as f64 * 1000.0, mmcss.is_ok());
    report(label, rate, &mut st, lat);
    Ok(())
}

pub fn run(dev: Option<u32>, secs: f64) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let en: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).unwrap();
        let device = match dev {
            Some(i) => en.EnumAudioEndpoints(eRender, DEVICE_STATE_ACTIVE).unwrap().Item(i).unwrap(),
            None => en.GetDefaultAudioEndpoint(eRender, eConsole).unwrap(),
        };
        println!("== raw WASAPI device id {:?} ==", device.GetId().unwrap().to_string());

        // Shared mode through IAudioClient3: smallest engine period the driver allows.
        match device.Activate::<IAudioClient3>(CLSCTX_ALL, None) {
            Ok(c3) => {
                let fmt = c3.GetMixFormat().unwrap();
                let (mut def, mut fund, mut min, mut max) = (0u32, 0u32, 0u32, 0u32);
                match c3.GetSharedModeEnginePeriod(fmt, &mut def, &mut fund, &mut min, &mut max) {
                    Ok(()) => {
                        let rate = (*fmt).nSamplesPerSec;
                        println!("shared mix format: {} Hz {}ch {}bit; engine periods (frames): default={def} fundamental={fund} min={min} max={max}  => min {:.2} ms, default {:.2} ms", rate, { let c = (*fmt).nChannels; c }, { let b = (*fmt).wBitsPerSample; b }, min as f64 / rate as f64 * 1000.0, def as f64 / rate as f64 * 1000.0);
                        for (name, per) in [("shared-min", min), ("shared-default", def)] {
                            let c3 = device.Activate::<IAudioClient3>(CLSCTX_ALL, None).unwrap();
                            let fmt = c3.GetMixFormat().unwrap();
                            match c3.InitializeSharedAudioStream(AUDCLNT_STREAMFLAGS_EVENTCALLBACK, per, fmt, None) {
                                Ok(()) => {
                                    let c: IAudioClient = c3.cast().unwrap();
                                    if let Err(e) = run_client(&c, fmt, false, secs, name) {
                                        println!("{name}: run failed {e}");
                                    }
                                }
                                Err(e) => println!("{name}: initialize failed {e}"),
                            }
                        }
                    }
                    Err(e) => println!("GetSharedModeEnginePeriod failed: {e}"),
                }
            }
            Err(e) => println!("IAudioClient3 unavailable: {e}"),
        }

        // Exclusive mode, event-driven, smallest device period.
        let probe: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
        let (mut defp, mut minp) = (0i64, 0i64);
        probe.GetDevicePeriod(Some(&mut defp), Some(&mut minp)).unwrap();
        println!("exclusive device period: default={:.2} ms min={:.2} ms", defp as f64 / 10000.0, minp as f64 / 10000.0);
        let mut done = false;
        for (rate, bits) in [(48000u32, 16u16), (44100, 16), (96000, 16), (48000, 24), (48000, 32)] {
            let block = 2 * bits / 8;
            let mut wf = WAVEFORMATEX { wFormatTag: 1, nChannels: 2, nSamplesPerSec: rate, nAvgBytesPerSec: rate * block as u32, nBlockAlign: block, wBitsPerSample: bits, cbSize: 0 };
            // 24-bit is carried in 32-bit containers by most drivers; try it as plain 32-bit PCM container with 32 bits.
            if bits == 24 {
                continue;
            }
            let c: IAudioClient = device.Activate(CLSCTX_ALL, None).unwrap();
            let sup = c.IsFormatSupported(AUDCLNT_SHAREMODE_EXCLUSIVE, &wf, None);
            if sup.is_err() {
                println!("exclusive {rate} Hz {bits}-bit: not supported ({:?})", sup);
                continue;
            }
            let mut period = minp;
            let mut res = c.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, &wf, None);
            let mut client = c;
            if let Err(e) = &res {
                if e.code().0 as u32 == 0x88890019 {
                    let frames = client.GetBufferSize().unwrap();
                    period = (10_000_000f64 * frames as f64 / rate as f64 + 0.5) as i64;
                    client = device.Activate(CLSCTX_ALL, None).unwrap();
                    res = client.Initialize(AUDCLNT_SHAREMODE_EXCLUSIVE, AUDCLNT_STREAMFLAGS_EVENTCALLBACK, period, period, &wf, None);
                }
            }
            match res {
                Ok(()) => {
                    wf.cbSize = 0;
                    if let Err(e) = run_client(&client, &wf, true, secs, &format!("exclusive {rate}Hz/{bits}bit")) {
                        println!("exclusive run failed {e}");
                    }
                    done = true;
                    break;
                }
                Err(e) => println!("exclusive {rate} Hz {bits}-bit initialize failed: {e}"),
            }
        }
        if !done {
            println!("exclusive: no working format (device busy, exclusive disallowed, or format unsupported)");
        }
    }
}
