//! Device enumeration per provider.
use std::process::Command;

use crate::types::{BenchDevice, Provider};

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub provider: Provider,
    pub index: u32,
    pub name: String,
    pub driver_version: String,
    pub vram_total_mb: Option<u64>,
    pub vram_free_mb: Option<u64>,
    pub integrated: bool,
}

impl Device {
    pub fn bench_device(&self) -> BenchDevice {
        BenchDevice {
            index: self.provider.is_gpu().then_some(self.index),
            name: self.name.clone(),
            driver_version: self.driver_version.clone(),
            vram_total_mb: self.vram_total_mb,
            integrated: self.provider.is_gpu().then_some(self.integrated),
        }
    }
}

pub fn list(provider: Provider) -> Vec<Device> {
    match provider {
        Provider::Cuda => nvidia_devices(),
        Provider::Directml => directml_devices(),
        Provider::Coreml => coreml_devices(),
        Provider::Cpu => vec![cpu_device()],
    }
}

pub fn cpu_device() -> Device {
    let threads = std::thread::available_parallelism().map_or(1, usize::from);
    Device { provider: Provider::Cpu, index: 0, name: format!("CPU ({threads} threads)"), driver_version: "cpu".into(), vram_total_mb: None, vram_free_mb: None, integrated: false }
}

/// ONNX Runtime threads for the CPU provider: half of the cores measured faster than all of them.
pub fn cpu_threads() -> usize {
    (std::thread::available_parallelism().map_or(2, usize::from) / 2).max(1)
}

fn nvidia_devices() -> Vec<Device> {
    let Ok(output) = Command::new("nvidia-smi").args(["--query-gpu=index,name,driver_version,memory.total,memory.free", "--format=csv,noheader,nounits"]).output() else {
        return Vec::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            let [index, name, driver, total, free] = fields[..] else { return None };
            Some(Device {
                provider: Provider::Cuda,
                index: index.parse().ok()?,
                name: name.to_owned(),
                driver_version: driver.to_owned(),
                vram_total_mb: total.parse().ok(),
                vram_free_mb: free.parse().ok(),
                integrated: false,
            })
        })
        .collect()
}

/// Used VRAM of one NVIDIA device in MB.
pub fn nvidia_used_mb(index: u32) -> Option<u64> {
    let output = Command::new("nvidia-smi").args(["--query-gpu=memory.used", "--format=csv,noheader,nounits", &format!("--id={index}")]).output().ok()?;
    String::from_utf8_lossy(&output.stdout).trim().parse().ok()
}

#[cfg(windows)]
fn directml_devices() -> Vec<Device> {
    use windows::core::Interface;
    use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIDevice, IDXGIFactory1, DXGI_ADAPTER_FLAG_SOFTWARE};

    let Ok(factory) = (unsafe { CreateDXGIFactory1::<IDXGIFactory1>() }) else { return Vec::new() };
    let mut devices = Vec::new();
    for index in 0.. {
        let Ok(adapter) = (unsafe { factory.EnumAdapters1(index) }) else { break };
        let Ok(desc) = (unsafe { adapter.GetDesc1() }) else { continue };
        if desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32 != 0 {
            continue;
        }
        let end = desc.Description.iter().position(|&c| c == 0).unwrap_or(desc.Description.len());
        let dedicated_mb = (desc.DedicatedVideoMemory / (1 << 20)) as u64;
        let driver = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID) }
            .map(|v| format!("{}.{}.{}.{}", (v >> 48) & 0xffff, (v >> 32) & 0xffff, (v >> 16) & 0xffff, v & 0xffff))
            .unwrap_or_else(|_| "unknown".into());
        devices.push(Device {
            provider: Provider::Directml,
            index,
            name: String::from_utf16_lossy(&desc.Description[..end]),
            driver_version: driver,
            vram_total_mb: Some(dedicated_mb),
            vram_free_mb: None,
            // DXGI has no integrated flag; iGPUs reserve little dedicated memory.
            integrated: dedicated_mb < 1024,
        });
    }
    devices
}

#[cfg(not(windows))]
fn directml_devices() -> Vec<Device> {
    Vec::new()
}

#[cfg(target_os = "macos")]
fn coreml_devices() -> Vec<Device> {
    let version = Command::new("sw_vers").arg("-productVersion").output().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned()).unwrap_or_default();
    vec![Device { provider: Provider::Coreml, index: 0, name: "Apple CoreML".into(), driver_version: if version.is_empty() { "unknown".into() } else { version }, vram_total_mb: None, vram_free_mb: None, integrated: false }]
}

#[cfg(not(target_os = "macos"))]
fn coreml_devices() -> Vec<Device> {
    Vec::new()
}
