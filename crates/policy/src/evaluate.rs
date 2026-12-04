//! Deterministic policy evaluation.
//!
//! Evaluation is a pure function of (policy, request facts, verified identity,
//! environment). Identity and rule matching happen *before* hardware checks
//! so that denied requesters learn nothing about device state.

use crate::schedule::ScheduleCheck;
use crate::schema::{DefaultDecision, Policy, Rule, RuleDecision};
use compute_toll_core::Timestamp;
use compute_toll_core::{Amount, Money, ResolvedIdentity, ResourceKind, format_duration};
use compute_toll_hardware::Metric;
use compute_toll_metering::{self as metering, PriceTerms};
use jiff::tz::TimeZone;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::time::Duration;

/// What the requester asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct RequestFacts {
    pub resource: ResourceKind,
    pub quantity: u32,
    pub duration: Duration,
    pub purpose: Option<String>,
    pub max_budget: Option<Money>,
}

/// Observed state of one device at evaluation time.
#[derive(Clone, Debug, PartialEq)]
pub struct DeviceState {
    pub device_id: String,
    pub utilization_percent: Metric<u8>,
    pub temperature_celsius: Metric<i32>,
}

/// Everything about the owner's machine that the decision depends on.
#[derive(Clone, Debug, PartialEq)]
pub struct Environment {
    pub devices: Vec<DeviceState>,
    /// Devices already held by authorised or active leases.
    pub allocated_devices: Vec<String>,
    /// Number of authorised or active leases.
    pub active_leases: u32,
    pub now: Timestamp,
    /// The owner's time zone, for schedules in local time.
    pub time_zone: TimeZone,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Outcome {
    Allow,
    Deny,
    ApprovalRequired,
    PaymentRequired,
}

impl fmt::Display for Outcome {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Outcome::Allow => "ALLOW",
            Outcome::Deny => "DENY",
            Outcome::ApprovalRequired => "APPROVAL_REQUIRED",
            Outcome::PaymentRequired => "PAYMENT_REQUIRED",
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ReasonCode {
    SharingDisabled,
    IdentityUnverified,
    RuleMatched,
    NoMatchingRule,
    ResourceUnsupported,
    ResourceDisabled,
    InsufficientDevices,
    CapacityExhausted,
    DurationExceedsLimit,
    OutsideSchedule,
    OwnerReserved,
    DeviceBusy,
    DeviceTooHot,
    MetricUnavailable,
    MonetizationDisabled,
    BudgetExceeded,
    CurrencyMismatch,
    PricingError,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reason {
    pub code: ReasonCode,
    pub detail: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Decision {
    pub outcome: Outcome,
    pub reasons: Vec<Reason>,
    pub matched_rule: Option<String>,
    /// Price terms for every non-deny outcome (zero-priced when free).
    pub terms: Option<PriceTerms>,
    /// Devices that would be allocated if the request proceeds.
    pub candidate_devices: Vec<String>,
}

impl Decision {
    fn deny(code: ReasonCode, detail: impl Into<String>, rule: Option<&Rule>) -> Decision {
        Decision {
            outcome: Outcome::Deny,
            reasons: vec![Reason {
                code,
                detail: detail.into(),
            }],
            matched_rule: rule.map(|r| r.name.clone()),
            terms: None,
            candidate_devices: Vec::new(),
        }
    }
}

fn rule_matches(rule: &Rule, facts: &RequestFacts, identity: &ResolvedIdentity) -> bool {
    if let Some(cat) = &rule.requester_category {
        if identity.verified_category() != Some(cat) {
            return false;
        }
    }
    if let Some(id) = &rule.requester_id {
        if !identity.is_verified() || &identity.requester_id != id {
            return false;
        }
    }
    if let Some(purposes) = &rule.purposes {
        match &facts.purpose {
            Some(p) if purposes.iter().any(|x| x.eq_ignore_ascii_case(p.trim())) => {}
            _ => return false,
        }
    }
    if let Some(kind) = rule.resource {
        if kind != facts.resource {
            return false;
        }
    }
    if let Some(max) = rule.max_duration {
        if facts.duration > max.get() {
            return false;
        }
    }
    true
}

/// Evaluate a request. Never panics; every path yields a decision.
pub fn evaluate(
    policy: &Policy,
    facts: &RequestFacts,
    identity: &ResolvedIdentity,
    env: &Environment,
) -> Decision {
    use ReasonCode as R;

    // 1. Master switch.
    if !policy.sharing.enabled {
        return Decision::deny(
            R::SharingDisabled,
            "external sharing is disabled by the owner",
            None,
        );
    }

    // 2. Identity. Self-asserted categories are never consulted.
    if policy.sharing.require_verified_identity && !identity.is_verified() {
        return Decision::deny(
            R::IdentityUnverified,
            format!("requester `{}` is not verified", identity.requester_id),
            None,
        );
    }

    // 3. Rules: first match wins.
    let matched = policy
        .rules
        .iter()
        .find(|r| rule_matches(r, facts, identity));
    let (decision, rule) = match matched {
        Some(r) => (r.decision, Some(r)),
        None => match policy.sharing.default_decision {
            DefaultDecision::Deny => {
                return Decision::deny(
                    R::NoMatchingRule,
                    "no rule matched; default decision is deny",
                    None,
                );
            }
            DefaultDecision::RequireApproval => (RuleDecision::RequireApproval, None),
        },
    };
    let grant = match decision {
        RuleDecision::Deny => {
            let name = rule.map(|r| r.name.as_str()).unwrap_or("default");
            return Decision::deny(
                R::RuleMatched,
                format!("rule `{name}` denies this request"),
                rule,
            );
        }
        RuleDecision::Allow => Grant::Free,
        RuleDecision::RequirePayment => Grant::Payment,
        RuleDecision::RequireApproval => Grant::Approval,
    };

    // 4. Resource configuration and limits.
    if facts.resource != ResourceKind::Gpu {
        return Decision::deny(
            R::ResourceUnsupported,
            format!(
                "resource `{}` cannot be leased in this version",
                facts.resource
            ),
            rule,
        );
    }
    let Some(gpu) = policy.resources.gpu.as_ref().filter(|g| g.enabled) else {
        return Decision::deny(
            R::ResourceDisabled,
            "GPU sharing is disabled by the owner",
            rule,
        );
    };
    if let Some(max) = gpu.max_lease_duration {
        if facts.duration > max.get() {
            return Decision::deny(
                R::DurationExceedsLimit,
                format!(
                    "requested {} exceeds the limit of {}",
                    format_duration(facts.duration),
                    format_duration(max.get())
                ),
                rule,
            );
        }
    }
    if env.active_leases >= gpu.max_concurrent_leases {
        return Decision::deny(
            R::CapacityExhausted,
            format!(
                "{} of {} concurrent leases already in use",
                env.active_leases, gpu.max_concurrent_leases
            ),
            rule,
        );
    }
    if let Some(schedule) = &gpu.schedule {
        match schedule.check(env.now, facts.duration, &env.time_zone) {
            ScheduleCheck::Ok => {}
            ScheduleCheck::OutsideAllowed => {
                return Decision::deny(
                    R::OutsideSchedule,
                    "the lease does not fit an allowed sharing window",
                    rule,
                );
            }
            ScheduleCheck::Reserved => {
                return Decision::deny(
                    R::OwnerReserved,
                    "the lease overlaps time the owner has reserved",
                    rule,
                );
            }
        }
    }

    // 5. Device eligibility from observed telemetry.
    let mut eligible = Vec::new();
    let mut last_block: Option<(ReasonCode, String)> = None;
    for d in env
        .devices
        .iter()
        .filter(|d| !env.allocated_devices.contains(&d.device_id))
    {
        if gpu.idle_only {
            let threshold = gpu.max_utilization_percent.unwrap_or(0);
            match d.utilization_percent.value() {
                Some(u) if *u <= threshold => {}
                Some(u) => {
                    last_block = Some((
                        R::DeviceBusy,
                        format!(
                            "{} is {u}% utilised (idle threshold {threshold}%)",
                            d.device_id
                        ),
                    ));
                    continue;
                }
                None => {
                    last_block = Some((
                        R::MetricUnavailable,
                        format!(
                            "{} utilisation is unavailable, so idleness cannot be confirmed",
                            d.device_id
                        ),
                    ));
                    continue;
                }
            }
        }
        if let Some(max_t) = gpu.max_temperature_celsius {
            match d.temperature_celsius.value() {
                Some(t) if *t <= max_t => {}
                Some(t) => {
                    last_block = Some((
                        R::DeviceTooHot,
                        format!("{} is at {t}°C (limit {max_t}°C)", d.device_id),
                    ));
                    continue;
                }
                None => {
                    last_block = Some((
                        R::MetricUnavailable,
                        format!("{} temperature is unavailable", d.device_id),
                    ));
                    continue;
                }
            }
        }
        eligible.push(d.device_id.clone());
    }
    if (eligible.len() as u32) < facts.quantity {
        let (code, detail) = last_block.unwrap_or((
            R::InsufficientDevices,
            format!(
                "{} device(s) requested, {} available",
                facts.quantity,
                eligible.len()
            ),
        ));
        return Decision::deny(code, detail, rule);
    }
    eligible.truncate(facts.quantity as usize);

    // 6. Price.
    let pricing = &policy.pricing;
    let rate: Amount = match grant {
        Grant::Free => Amount::ZERO,
        Grant::Payment => rule.and_then(|r| r.rate).unwrap_or(pricing.gpu_hour),
        Grant::Approval => rule.and_then(|r| r.rate).unwrap_or(Amount::ZERO),
    };
    if !rate.is_zero() && !pricing.enabled {
        return Decision::deny(
            R::MonetizationDisabled,
            "this rule charges a rate but monetisation is disabled",
            rule,
        );
    }
    let terms = if rate.is_zero() {
        metering::free_terms(pricing.currency, facts.quantity, facts.duration)
    } else {
        match metering::quote(
            rate,
            pricing.currency,
            facts.quantity,
            facts.duration,
            pricing.minimum_charge_money(),
        ) {
            Ok(t) => t,
            Err(e) => return Decision::deny(R::PricingError, e.to_string(), rule),
        }
    };
    if let Some(budget) = facts.max_budget {
        if budget.currency() != terms.currency {
            return Decision::deny(
                R::CurrencyMismatch,
                format!(
                    "budget is in {}, price is in {}",
                    budget.currency(),
                    terms.currency
                ),
                rule,
            );
        }
        if terms.max_charge.exceeds(budget).unwrap_or(true) {
            return Decision::deny(
                R::BudgetExceeded,
                format!(
                    "maximum charge {} exceeds budget {budget}",
                    terms.max_charge
                ),
                rule,
            );
        }
    }

    let (outcome, detail) = match grant {
        Grant::Free => (Outcome::Allow, "allowed free of charge".to_string()),
        Grant::Payment => (
            Outcome::PaymentRequired,
            format!("payment of up to {} required", terms.max_charge),
        ),
        Grant::Approval => (
            Outcome::ApprovalRequired,
            "the owner must approve this request".to_string(),
        ),
    };
    let detail = match rule {
        Some(r) => format!("rule `{}`: {detail}", r.name),
        None => format!("default decision: {detail}"),
    };
    Decision {
        outcome,
        reasons: vec![Reason {
            code: if rule.is_some() {
                R::RuleMatched
            } else {
                R::NoMatchingRule
            },
            detail,
        }],
        matched_rule: rule.map(|r| r.name.clone()),
        terms: Some(terms),
        candidate_devices: eligible,
    }
}

/// Non-deny rule outcomes.
#[derive(Clone, Copy)]
enum Grant {
    Free,
    Payment,
    Approval,
}
