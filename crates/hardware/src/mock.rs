//! A configurable mock backend so everything can be developed and tested
//! without a GPU. Devices it reports are clearly labelled `mock`.

use crate::metric::{Metric, Unavailable};
use crate::{Device, HardwareBackend, HardwareError, Health, Telemetry, Vendor};
use compute_toll_core::ResourceKind;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MockConfig {
    #[serde(default = "default_devices")]
    pub devices: Vec<MockDevice>,
}

impl Default for MockConfig {
    fn default() -> Self {
        MockConfig {
            devices: default_devices(),
        }
    }
}

fn default_devices() -> Vec<MockDevice> {
    vec![MockDevice::default()]
}

/// A simulated device. `None` metrics are reported as unavailable.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MockDevice {
    pub name: String,
    pub memory_total_mib: Option<u64>,
    pub memory_used_mib: Option<u64>,
    pub utilization_percent: Option<u8>,
    pub temperature_celsius: Option<i32>,
    pub power_watts: Option<u32>,
}

impl Default for MockDevice {
    fn default() -> Self {
        MockDevice {
            name: "Mock GPU".into(),
            memory_total_mib: Some(24_576),
            memory_used_mib: Some(512),
            utilization_percent: Some(3),
            temperature_celsius: Some(41),
            power_watts: Some(28),
        }
    }
}

pub struct MockBackend {
    config: MockConfig,
}

impl MockBackend {
    pub fn new(config: MockConfig) -> Self {
        MockBackend { config }
    }
}

const MIB: u64 = 1024 * 1024;

impl HardwareBackend for MockBackend {
    fn name(&self) -> &'static str {
        "mock"
    }

    fn devices(&self) -> Result<Vec<Device>, HardwareError> {
        Ok(self
            .config
            .devices
            .iter()
            .enumerate()
            .map(|(i, d)| Device {
                id: format!("mock:{i}"),
                index: i as u32,
                vendor: Vendor::Mock,
                name: format!("{} (simulated)", d.name),
                backend: "mock".into(),
                kind: ResourceKind::Gpu,
                memory_total_bytes: Metric::from_option(
                    d.memory_total_mib.and_then(|m| m.checked_mul(MIB)),
                    Unavailable::NotSupported,
                ),
                driver_version: Metric::available("mock".into()),
            })
            .collect())
    }

    fn telemetry(&self, device: &Device) -> Result<Telemetry, HardwareError> {
        let d = self
            .config
            .devices
            .get(device.index as usize)
            .ok_or_else(|| HardwareError::DeviceNotFound(device.id.clone()))?;
        Ok(Telemetry {
            device_id: device.id.clone(),
            sampled_at: jiff::Timestamp::now(),
            utilization_percent: Metric::from_option(
                d.utilization_percent.map(|u| u.min(100)),
                Unavailable::NotSupported,
            ),
            memory_used_bytes: Metric::from_option(
                d.memory_used_mib.and_then(|m| m.checked_mul(MIB)),
                Unavailable::NotSupported,
            ),
            memory_total_bytes: Metric::from_option(
                d.memory_total_mib.and_then(|m| m.checked_mul(MIB)),
                Unavailable::NotSupported,
            ),
            temperature_celsius: Metric::from_option(
                d.temperature_celsius,
                Unavailable::NotSupported,
            ),
            power_milliwatts: Metric::from_option(
                d.power_watts.and_then(|w| w.checked_mul(1000)),
                Unavailable::NotSupported,
            ),
            health: Health::Healthy,
            processes: Metric::available(Vec::new()),
        })
    }
}
