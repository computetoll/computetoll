//! Hardware discovery and telemetry.
//!
//! Backends implement [`HardwareBackend`]. v0.1 ships a [`mock::MockBackend`]
//! and an NVIDIA NVML backend (feature `nvml`, on by default). Missing GPUs,
//! drivers, libraries or permissions are reported as backend status, never as
//! a crash. This crate *observes* hardware; it does not enforce anything.

pub mod metric;
pub mod mock;
#[cfg(all(feature = "nvml", any(target_os = "linux", windows)))]
pub mod nvml;

pub use metric::{Metric, Unavailable};
pub use mock::{MockBackend, MockConfig, MockDevice};

use compute_toll_core::ResourceKind;
use jiff::Timestamp;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Vendor {
    Nvidia,
    Amd,
    Apple,
    Intel,
    Mock,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Health {
    Healthy,
    Unreachable,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Device {
    /// Stable backend-scoped id, e.g. `nvml:GPU-…` or `mock:0`.
    pub id: String,
    pub index: u32,
    pub vendor: Vendor,
    pub name: String,
    pub backend: String,
    pub kind: ResourceKind,
    pub memory_total_bytes: Metric<u64>,
    pub driver_version: Metric<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ProcessUsage {
    pub pid: u32,
    pub used_memory_bytes: Metric<u64>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Telemetry {
    pub device_id: String,
    pub sampled_at: Timestamp,
    pub utilization_percent: Metric<u8>,
    pub memory_used_bytes: Metric<u64>,
    pub memory_total_bytes: Metric<u64>,
    pub temperature_celsius: Metric<i32>,
    pub power_milliwatts: Metric<u32>,
    pub health: Health,
    /// Processes the driver attributes to this device (NVML only).
    pub processes: Metric<Vec<ProcessUsage>>,
}

#[derive(Debug, thiserror::Error)]
pub enum HardwareError {
    #[error("{backend} backend unavailable: {detail}")]
    BackendUnavailable {
        backend: &'static str,
        detail: String,
    },
    #[error("device `{0}` not found")]
    DeviceNotFound(String),
    #[error("{0}")]
    Backend(String),
}

pub trait HardwareBackend: Send + Sync {
    fn name(&self) -> &'static str;
    fn devices(&self) -> Result<Vec<Device>, HardwareError>;
    fn telemetry(&self, device: &Device) -> Result<Telemetry, HardwareError>;
}

/// Which backend(s) to use.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendSelection {
    /// Probe every real backend compiled in. Never falls back to mock.
    #[default]
    Auto,
    Nvml,
    Mock,
    /// Disable hardware discovery entirely.
    None,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BackendState {
    Active,
    Unavailable,
    NotCompiled,
    Planned,
    Disabled,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BackendStatus {
    pub name: String,
    pub state: BackendState,
    pub detail: String,
}

/// The set of active backends plus a status line for every known backend.
pub struct Hardware {
    backends: Vec<Box<dyn HardwareBackend>>,
    statuses: Vec<BackendStatus>,
}

fn status(name: &str, state: BackendState, detail: impl Into<String>) -> BackendStatus {
    BackendStatus {
        name: name.into(),
        state,
        detail: detail.into(),
    }
}

impl Hardware {
    pub fn open(selection: BackendSelection, mock: &MockConfig) -> Hardware {
        let mut backends: Vec<Box<dyn HardwareBackend>> = Vec::new();
        let mut statuses = Vec::new();

        let want_nvml = matches!(selection, BackendSelection::Auto | BackendSelection::Nvml);
        if want_nvml {
            #[cfg(all(feature = "nvml", any(target_os = "linux", windows)))]
            match nvml::NvmlBackend::init() {
                Ok(b) => {
                    backends.push(Box::new(b));
                    statuses.push(status("nvml", BackendState::Active, "NVML initialised"));
                }
                Err(e) => statuses.push(status("nvml", BackendState::Unavailable, e.to_string())),
            }
            #[cfg(all(not(feature = "nvml"), any(target_os = "linux", windows)))]
            statuses.push(status(
                "nvml",
                BackendState::NotCompiled,
                "built without the `nvml` feature",
            ));
            #[cfg(not(any(target_os = "linux", windows)))]
            statuses.push(status(
                "nvml",
                BackendState::NotCompiled,
                "NVML is not available on this platform",
            ));
        } else {
            statuses.push(status("nvml", BackendState::Disabled, "not selected"));
        }

        if selection == BackendSelection::Mock {
            backends.push(Box::new(MockBackend::new(mock.clone())));
            statuses.push(status(
                "mock",
                BackendState::Active,
                "simulated devices from configuration",
            ));
        } else {
            statuses.push(status("mock", BackendState::Disabled, "not selected"));
        }

        for (name, detail) in [
            ("amd_smi", "AMD SMI / ROCm backend planned"),
            ("apple", "Apple Silicon telemetry backend planned"),
            ("level_zero", "Intel Level Zero backend planned"),
        ] {
            statuses.push(status(name, BackendState::Planned, detail));
        }

        Hardware { backends, statuses }
    }

    /// Construct from explicit backends (tests, embedding).
    pub fn from_backends(backends: Vec<Box<dyn HardwareBackend>>) -> Hardware {
        let statuses = backends
            .iter()
            .map(|b| status(b.name(), BackendState::Active, "provided"))
            .collect();
        Hardware { backends, statuses }
    }

    pub fn statuses(&self) -> &[BackendStatus] {
        &self.statuses
    }

    pub fn has_active_backend(&self) -> bool {
        !self.backends.is_empty()
    }

    /// Discover devices across all active backends. Backend failures are
    /// returned as warnings alongside whatever devices were found.
    pub fn devices(&self) -> (Vec<Device>, Vec<String>) {
        let mut devices = Vec::new();
        let mut warnings = Vec::new();
        for b in &self.backends {
            match b.devices() {
                Ok(mut d) => devices.append(&mut d),
                Err(e) => warnings.push(format!("{}: {e}", b.name())),
            }
        }
        (devices, warnings)
    }

    pub fn telemetry(&self, device: &Device) -> Result<Telemetry, HardwareError> {
        self.backends
            .iter()
            .find(|b| b.name() == device.backend)
            .ok_or_else(|| HardwareError::DeviceNotFound(device.id.clone()))?
            .telemetry(device)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mock_reports_devices_and_telemetry() {
        let hw = Hardware::open(BackendSelection::Mock, &MockConfig::default());
        let (devices, warnings) = hw.devices();
        assert_eq!(devices.len(), 1);
        assert!(warnings.is_empty());
        assert_eq!(devices[0].vendor, Vendor::Mock);
        let t = hw.telemetry(&devices[0]).unwrap();
        assert_eq!(t.utilization_percent, Metric::available(3));
    }

    #[test]
    fn missing_metrics_are_unavailable_not_zero() {
        let cfg = MockConfig {
            devices: vec![MockDevice {
                utilization_percent: None,
                temperature_celsius: None,
                ..Default::default()
            }],
        };
        let hw = Hardware::open(BackendSelection::Mock, &cfg);
        let (devices, _) = hw.devices();
        let t = hw.telemetry(&devices[0]).unwrap();
        assert_eq!(
            t.utilization_percent,
            Metric::unavailable(Unavailable::NotSupported)
        );
        assert_eq!(t.temperature_celsius.value(), None);
        let json = serde_json::to_value(&t.utilization_percent).unwrap();
        assert_eq!(json["status"], "unavailable");
        assert!(json.get("value").is_none());
    }

    /// Regression (v0.1.1): NVML must never be loaded on platforms without it,
    /// because a bare-name dlopen could pick up a planted `nvml.dll`.
    #[cfg(not(any(target_os = "linux", windows)))]
    #[test]
    fn nvml_is_never_loaded_on_unsupported_platforms() {
        let hw = Hardware::open(BackendSelection::Nvml, &MockConfig::default());
        let nvml = hw.statuses().iter().find(|s| s.name == "nvml").unwrap();
        assert_eq!(nvml.state, BackendState::NotCompiled);
        assert!(!hw.has_active_backend());
    }

    /// Regression (v0.1.1): absurd mock values must not overflow or panic.
    #[test]
    fn huge_mock_values_do_not_overflow() {
        let cfg = MockConfig {
            devices: vec![MockDevice {
                memory_total_mib: Some(u64::MAX),
                power_watts: Some(u32::MAX),
                ..Default::default()
            }],
        };
        let hw = Hardware::open(BackendSelection::Mock, &cfg);
        let (devices, _) = hw.devices();
        assert!(devices[0].memory_total_bytes.value().is_none());
        let t = hw.telemetry(&devices[0]).unwrap();
        assert!(t.power_milliwatts.value().is_none());
    }

    #[test]
    fn none_selection_has_no_devices() {
        let hw = Hardware::open(BackendSelection::None, &MockConfig::default());
        assert!(!hw.has_active_backend());
        assert!(hw.devices().0.is_empty());
    }

    /// On machines without an NVIDIA driver (CI, macOS) auto-discovery must
    /// degrade gracefully and must never silently fall back to mock devices.
    #[test]
    fn auto_never_falls_back_to_mock() {
        let hw = Hardware::open(BackendSelection::Auto, &MockConfig::default());
        let (devices, _) = hw.devices();
        assert!(devices.iter().all(|d| d.vendor != Vendor::Mock));
        let nvml = hw.statuses().iter().find(|s| s.name == "nvml").unwrap();
        assert!(matches!(
            nvml.state,
            BackendState::Active | BackendState::Unavailable | BackendState::NotCompiled
        ));
    }
}
