//! NVIDIA backend via NVML. `libnvidia-ml` is loaded at runtime; the CUDA
//! Toolkit is not required. Every metric failure is mapped to an explicit
//! [`Unavailable`] reason rather than a zero.

use crate::metric::{Metric, Unavailable};
use crate::{Device, HardwareBackend, HardwareError, Health, ProcessUsage, Telemetry, Vendor};
use compute_toll_core::ResourceKind;
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
use nvml_wrapper::enums::device::UsedGpuMemory;
use nvml_wrapper::error::NvmlError;

pub struct NvmlBackend {
    nvml: Nvml,
}

impl NvmlBackend {
    /// Initialise NVML. Fails gracefully when the library or driver is missing.
    pub fn init() -> Result<Self, HardwareError> {
        Nvml::init().map(|nvml| NvmlBackend { nvml }).map_err(|e| {
            HardwareError::BackendUnavailable {
                backend: "nvml",
                detail: describe_init_error(&e),
            }
        })
    }
}

fn describe_init_error(e: &NvmlError) -> String {
    match e {
        NvmlError::LibloadingError(_) | NvmlError::LibraryNotFound => {
            "NVIDIA management library (libnvidia-ml) not found; no NVIDIA driver installed".into()
        }
        NvmlError::DriverNotLoaded => "NVIDIA driver is not loaded".into(),
        NvmlError::NoPermission => "no permission to access NVML".into(),
        other => format!("NVML initialisation failed: {other}"),
    }
}

fn reason(e: &NvmlError) -> Unavailable {
    match e {
        NvmlError::NotSupported => Unavailable::NotSupported,
        NvmlError::NoPermission => Unavailable::NoPermission,
        NvmlError::GpuLost => Unavailable::DeviceLost,
        _ => Unavailable::DriverError,
    }
}

fn metric<T>(r: Result<T, NvmlError>) -> Metric<T> {
    match r {
        Ok(v) => Metric::available(v),
        Err(e) => Metric::unavailable(reason(&e)),
    }
}

impl HardwareBackend for NvmlBackend {
    fn name(&self) -> &'static str {
        "nvml"
    }

    fn devices(&self) -> Result<Vec<Device>, HardwareError> {
        let count = self
            .nvml
            .device_count()
            .map_err(|e| HardwareError::Backend(format!("NVML device_count failed: {e}")))?;
        let driver = metric(self.nvml.sys_driver_version());
        let mut out = Vec::new();
        for index in 0..count {
            let dev = match self.nvml.device_by_index(index) {
                Ok(d) => d,
                // A device that cannot be opened is skipped, not fatal.
                Err(_) => continue,
            };
            let uuid = dev.uuid().unwrap_or_else(|_| format!("index-{index}"));
            out.push(Device {
                id: format!("nvml:{uuid}"),
                index,
                vendor: Vendor::Nvidia,
                name: dev.name().unwrap_or_else(|_| "NVIDIA GPU".into()),
                backend: "nvml".into(),
                kind: ResourceKind::Gpu,
                memory_total_bytes: metric(dev.memory_info().map(|m| m.total)),
                driver_version: driver.clone(),
            });
        }
        Ok(out)
    }

    fn telemetry(&self, device: &Device) -> Result<Telemetry, HardwareError> {
        let sampled_at = jiff::Timestamp::now();
        let dev = match self.nvml.device_by_index(device.index) {
            Ok(d) => d,
            Err(e) => {
                let r = reason(&e);
                return Ok(Telemetry {
                    device_id: device.id.clone(),
                    sampled_at,
                    utilization_percent: Metric::unavailable(r),
                    memory_used_bytes: Metric::unavailable(r),
                    memory_total_bytes: Metric::unavailable(r),
                    temperature_celsius: Metric::unavailable(r),
                    power_milliwatts: Metric::unavailable(r),
                    health: if r == Unavailable::DeviceLost {
                        Health::Unreachable
                    } else {
                        Health::Unknown
                    },
                    processes: Metric::unavailable(r),
                });
            }
        };
        let mem = dev.memory_info();
        let (used, total) = match &mem {
            Ok(m) => (Metric::available(m.used), Metric::available(m.total)),
            Err(e) => (
                Metric::unavailable(reason(e)),
                Metric::unavailable(reason(e)),
            ),
        };
        let utilization = metric(dev.utilization_rates().map(|u| u.gpu.min(100) as u8));
        let health = match &utilization {
            Metric::Unavailable {
                reason: Unavailable::DeviceLost,
            } => Health::Unreachable,
            _ => Health::Healthy,
        };
        let processes = metric(dev.running_compute_processes().map(|ps| {
            ps.into_iter()
                .map(|p| ProcessUsage {
                    pid: p.pid,
                    used_memory_bytes: match p.used_gpu_memory {
                        UsedGpuMemory::Used(b) => Metric::available(b),
                        UsedGpuMemory::Unavailable => {
                            Metric::unavailable(Unavailable::NotSupported)
                        }
                    },
                })
                .collect()
        }));
        Ok(Telemetry {
            device_id: device.id.clone(),
            sampled_at,
            utilization_percent: utilization,
            memory_used_bytes: used,
            memory_total_bytes: total,
            temperature_celsius: metric(dev.temperature(TemperatureSensor::Gpu).map(|t| t as i32)),
            power_milliwatts: metric(dev.power_usage()),
            health,
            processes,
        })
    }
}
