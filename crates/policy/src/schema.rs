//! Policy schema (version 1) and validation.

use crate::schedule::Schedule;
use compute_toll_core::{
    Amount, Category, Currency, HumanDuration, Money, RequesterId, ResourceKind,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub version: u32,
    pub sharing: Sharing,
    #[serde(default)]
    pub resources: Resources,
    pub pricing: Pricing,
    #[serde(default)]
    pub quotes: Quotes,
    #[serde(default)]
    pub rules: Vec<Rule>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Sharing {
    pub enabled: bool,
    /// Decision when no rule matches. `allow` is intentionally unsupported.
    #[serde(default)]
    pub default_decision: DefaultDecision,
    #[serde(default = "yes")]
    pub require_verified_identity: bool,
}

fn yes() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DefaultDecision {
    #[default]
    Deny,
    RequireApproval,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Resources {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu: Option<GpuResource>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GpuResource {
    pub enabled: bool,
    /// Only offer devices whose current utilisation is at or below
    /// `max_utilization_percent`. Unreadable utilisation counts as not idle.
    #[serde(default)]
    pub idle_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_utilization_percent: Option<u8>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_temperature_celsius: Option<i32>,
    #[serde(default = "one")]
    pub max_concurrent_leases: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_lease_duration: Option<HumanDuration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub schedule: Option<Schedule>,
}

fn one() -> u32 {
    1
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Pricing {
    /// Master switch for monetisation. When false, `require_payment` rules deny.
    pub enabled: bool,
    pub currency: Currency,
    /// List price per reserved GPU-hour.
    pub gpu_hour: Amount,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_charge: Option<Amount>,
}

impl Pricing {
    pub fn minimum_charge_money(&self) -> Option<Money> {
        self.minimum_charge
            .and_then(|a| Money::from_amount(a, self.currency).ok())
            .filter(|m| !m.is_zero())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Quotes {
    #[serde(default = "default_ttl")]
    pub ttl: HumanDuration,
}

impl Default for Quotes {
    fn default() -> Self {
        Quotes { ttl: default_ttl() }
    }
}

fn default_ttl() -> HumanDuration {
    HumanDuration(std::time::Duration::from_secs(15 * 60))
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub name: String,
    /// Matches only a *verified* category. Self-asserted categories never match.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester_category: Option<Category>,
    /// Matches only a verified requester id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requester_id: Option<RequesterId>,
    /// Declared purposes this rule applies to. Purpose is self-declared by
    /// the requester and is not verified.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purposes: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource: Option<ResourceKind>,
    /// Rule matches only requests at or below this duration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_duration: Option<HumanDuration>,
    pub decision: RuleDecision,
    /// Per-GPU-hour rate overriding `pricing.gpu_hour`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rate: Option<Amount>,
}

impl Rule {
    pub fn is_catch_all(&self) -> bool {
        self.requester_category.is_none()
            && self.requester_id.is_none()
            && self.purposes.is_none()
            && self.resource.is_none()
            && self.max_duration.is_none()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuleDecision {
    Allow,
    Deny,
    RequireApproval,
    RequirePayment,
}

#[derive(Debug, thiserror::Error)]
pub enum PolicyError {
    #[error("could not parse policy: {0}")]
    Parse(String),
    #[error("unsupported policy version {found:?}; this build supports version {SCHEMA_VERSION}")]
    UnsupportedVersion { found: Option<u64> },
    #[error("invalid policy:\n  - {}", .0.join("\n  - "))]
    Invalid(Vec<String>),
}

/// A policy that parsed and passed validation.
#[derive(Clone, Debug, PartialEq)]
pub struct ValidatedPolicy {
    pub policy: Policy,
    /// SHA-256 of the canonical JSON form; recorded with every decision.
    pub digest: String,
    pub warnings: Vec<String>,
}

impl Policy {
    pub fn from_yaml(text: &str) -> Result<ValidatedPolicy, PolicyError> {
        let value: serde_yaml_ng::Value =
            serde_yaml_ng::from_str(text).map_err(|e| PolicyError::Parse(e.to_string()))?;
        let version = value.get("version").and_then(|v| v.as_u64());
        if version != Some(SCHEMA_VERSION as u64) {
            return Err(PolicyError::UnsupportedVersion { found: version });
        }
        let policy: Policy =
            serde_yaml_ng::from_value(value).map_err(|e| PolicyError::Parse(e.to_string()))?;
        policy.validate()
    }

    pub fn to_yaml(&self) -> String {
        serde_yaml_ng::to_string(self).unwrap_or_default()
    }

    pub fn digest(&self) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        hex::encode(Sha256::digest(json))
    }

    /// Validate semantics and reject contradictory or unsupported policies.
    pub fn validate(self) -> Result<ValidatedPolicy, PolicyError> {
        let mut errors = Vec::new();
        let mut warnings = Vec::new();

        // Pricing.
        if let Some(min) = self.pricing.minimum_charge {
            if let Err(e) = Money::from_amount(min, self.pricing.currency) {
                errors.push(format!("pricing.minimum_charge: {e}"));
            }
        }

        // Resources.
        if let Some(gpu) = &self.resources.gpu {
            if let Some(u) = gpu.max_utilization_percent {
                if u > 100 {
                    errors.push("resources.gpu.max_utilization_percent must be 0-100".into());
                }
            }
            if gpu.idle_only && gpu.max_utilization_percent.is_none() {
                errors.push(
                    "resources.gpu.idle_only requires max_utilization_percent (the idle threshold)"
                        .into(),
                );
            }
            if let Some(t) = gpu.max_temperature_celsius {
                if !(1..=120).contains(&t) {
                    errors.push("resources.gpu.max_temperature_celsius must be 1-120".into());
                }
            }
            if gpu.max_concurrent_leases == 0 {
                errors.push("resources.gpu.max_concurrent_leases must be at least 1".into());
            }
            if let Some(d) = gpu.max_lease_duration {
                if d.get().is_zero() {
                    errors
                        .push("resources.gpu.max_lease_duration must be greater than zero".into());
                }
            }
            if let Some(s) = &gpu.schedule {
                errors.extend(
                    s.validate()
                        .into_iter()
                        .map(|e| format!("resources.gpu.schedule: {e}")),
                );
            }
        } else if self.sharing.enabled {
            warnings.push(
                "sharing is enabled but no resources are configured; every request will be denied"
                    .into(),
            );
        }

        if self.quotes.ttl.get().is_zero() || self.quotes.ttl.get().as_secs() > 24 * 3600 {
            errors.push("quotes.ttl must be between 1s and 24h".into());
        }

        // Rules.
        let mut names = HashSet::new();
        let mut catch_all: Option<&str> = None;
        let mut has_payment_rule = false;
        for (i, r) in self.rules.iter().enumerate() {
            let at = format!("rules[{i}] `{}`", r.name);
            if r.name.trim().is_empty() {
                errors.push(format!("rules[{i}]: name must not be empty"));
            }
            if !names.insert(r.name.as_str()) {
                errors.push(format!("{at}: duplicate rule name"));
            }
            if let Some(prev) = catch_all {
                errors.push(format!(
                    "{at}: unreachable because rule `{prev}` matches every request"
                ));
            }
            if let Some(p) = &r.purposes {
                if p.is_empty() {
                    errors.push(format!("{at}: purposes must not be an empty list"));
                }
            }
            if let Some(kind) = r.resource {
                if kind != ResourceKind::Gpu {
                    errors.push(format!(
                        "{at}: resource `{kind}` is not supported in policy version 1"
                    ));
                }
            }
            let rate_nonzero = r.rate.is_some_and(|a| !a.is_zero());
            match r.decision {
                RuleDecision::Allow if rate_nonzero => errors.push(format!(
                    "{at}: `allow` rules are free; use `require_payment` to charge a rate"
                )),
                RuleDecision::Deny if r.rate.is_some() => {
                    errors.push(format!("{at}: `deny` rules cannot have a rate"))
                }
                RuleDecision::RequirePayment => {
                    has_payment_rule = true;
                    let effective = r.rate.unwrap_or(self.pricing.gpu_hour);
                    if effective.is_zero() {
                        errors.push(format!(
                            "{at}: `require_payment` with a zero rate is contradictory; use `allow`"
                        ));
                    }
                }
                _ => {}
            }
            if (r.requester_category.is_some() || r.requester_id.is_some())
                && !self.sharing.require_verified_identity
            {
                // Still safe (only verified identities carry categories), but say so.
                warnings.push(format!(
                    "{at}: matches on identity, which only verified requesters have; \
                         unverified requesters will fall through to later rules"
                ));
            }
            if r.is_catch_all() && catch_all.is_none() {
                catch_all = Some(&r.name);
            }
        }
        if self.pricing.enabled && !has_payment_rule {
            warnings.push("pricing is enabled but no rule uses `require_payment`".into());
        }
        if !self.pricing.enabled && has_payment_rule && self.sharing.enabled {
            warnings.push(
                "monetisation is disabled: `require_payment` rules will deny until pricing.enabled is true".into(),
            );
        }

        if errors.is_empty() {
            let digest = self.digest();
            Ok(ValidatedPolicy {
                policy: self,
                digest,
                warnings,
            })
        } else {
            Err(PolicyError::Invalid(errors))
        }
    }
}
