//! Local settings (`config.yaml`), separate from the owner's access policy.

use compute_toll_hardware::{BackendSelection, MockConfig};
use compute_toll_payments::MockOutcome;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    /// Random, locally generated provider id used in offers and receipts.
    /// It is not derived from hardware serial numbers.
    pub provider_id: String,
    #[serde(default)]
    pub hardware: HardwareSettings,
    #[serde(default)]
    pub payments: PaymentSettings,
    #[serde(default)]
    pub audit: AuditSettings,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HardwareSettings {
    #[serde(default)]
    pub backend: BackendSelection,
    #[serde(default)]
    pub mock: MockConfig,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PaymentAdapterKind {
    #[default]
    None,
    Mock,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PaymentSettings {
    #[serde(default)]
    pub adapter: PaymentAdapterKind,
    #[serde(default)]
    pub mock_outcome: MockOutcome,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditSettings {
    #[serde(default = "default_retention")]
    pub retention_days: u32,
}

impl Default for AuditSettings {
    fn default() -> Self {
        AuditSettings {
            retention_days: default_retention(),
        }
    }
}

fn default_retention() -> u32 {
    365
}

impl Settings {
    pub fn template(provider_id: &str, simulate: bool) -> String {
        let (backend, adapter) = if simulate {
            ("mock", "mock")
        } else {
            ("auto", "none")
        };
        format!(
            "# Compute Toll local settings.\n\
             # The access policy lives in compute-toll.yaml; trusted requesters in identities.yaml.\n\
             \n\
             # Random local provider id (not derived from hardware).\n\
             provider_id: {provider_id}\n\
             \n\
             hardware:\n  \
               # auto: probe real backends (NVIDIA NVML). Never falls back to mock.\n  \
               # mock: simulated devices below. none: no discovery.\n  \
               backend: {backend}\n  \
               mock:\n    \
                 devices:\n      \
                   - name: Mock GPU\n        \
                     memory_total_mib: 24576\n        \
                     memory_used_mib: 512\n        \
                     utilization_percent: 3\n        \
                     temperature_celsius: 41\n        \
                     power_watts: 28\n\
             \n\
             payments:\n  \
               # none: no payments (paid quotes cannot be accepted).\n  \
               # mock: SIMULATED payments; no money moves.\n  \
               adapter: {adapter}\n  \
               mock_outcome: approve   # approve | decline\n\
             \n\
             audit:\n  \
               retention_days: 365\n"
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn template_parses() {
        for sim in [true, false] {
            let s: Settings = serde_yaml_ng::from_str(&Settings::template("prov_x", sim)).unwrap();
            assert_eq!(s.provider_id, "prov_x");
            assert_eq!(s.hardware.mock.devices.len(), 1);
            assert_eq!(s.payments.adapter == PaymentAdapterKind::Mock, sim);
        }
    }
}
