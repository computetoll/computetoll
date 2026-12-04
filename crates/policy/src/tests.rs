use crate::edit::set_path;
use crate::*;
use compute_toll_core::{
    Amount, Category, Currency, Money, RequesterId, ResolvedIdentity, ResourceKind,
    VerificationMethod,
};
use compute_toll_hardware::{Metric, Unavailable};
use std::time::Duration;

const MIN: Duration = Duration::from_secs(60);

fn enabled_policy() -> Policy {
    let text = DEFAULT_POLICY_YAML
        .replace("sharing:\n  enabled: false", "sharing:\n  enabled: true")
        .replace("pricing:\n  enabled: false", "pricing:\n  enabled: true");
    Policy::from_yaml(&text).unwrap().policy
}

fn verified(id: &str, cat: &str) -> ResolvedIdentity {
    ResolvedIdentity::verified(
        RequesterId::new(id).unwrap(),
        VerificationMethod::OwnerTrustStore,
        Category::new(cat).unwrap(),
        None,
    )
}

fn unverified(id: &str, claim: Option<&str>) -> ResolvedIdentity {
    ResolvedIdentity::unverified(RequesterId::new(id).unwrap(), claim.map(String::from))
}

fn facts(duration: Duration) -> RequestFacts {
    RequestFacts {
        resource: ResourceKind::Gpu,
        quantity: 1,
        duration,
        purpose: None,
        max_budget: None,
    }
}

fn env_with(util: Metric<u8>, temp: Metric<i32>) -> Environment {
    Environment {
        devices: vec![DeviceState {
            device_id: "mock:0".into(),
            utilization_percent: util,
            temperature_celsius: temp,
        }],
        allocated_devices: vec![],
        active_leases: 0,
        now: compute_toll_core::clock::ts("2026-12-02T12:00:00Z"),
        time_zone: jiff::tz::TimeZone::UTC,
    }
}

fn idle_env() -> Environment {
    env_with(Metric::available(5), Metric::available(45))
}

fn usd(s: &str) -> Money {
    Money::from_amount(Amount::parse(s).unwrap(), Currency::Usd).unwrap()
}

#[test]
fn default_policy_is_valid_and_denies_everything() {
    let v = Policy::from_yaml(DEFAULT_POLICY_YAML).unwrap();
    assert!(!v.policy.sharing.enabled);
    assert!(!v.policy.pricing.enabled);
    let d = evaluate(
        &v.policy,
        &facts(60 * MIN),
        &verified("lab", "verified_academic"),
        &idle_env(),
    );
    assert_eq!(d.outcome, Outcome::Deny);
    assert_eq!(d.reasons[0].code, ReasonCode::SharingDisabled);
}

#[test]
fn all_four_outcomes() {
    let p = enabled_policy();
    let env = idle_env();
    let f = facts(60 * MIN);
    assert_eq!(
        evaluate(&p, &f, &verified("lab", "verified_academic"), &env).outcome,
        Outcome::Allow
    );
    let paid = evaluate(&p, &f, &verified("acme", "verified_commercial"), &env);
    assert_eq!(paid.outcome, Outcome::PaymentRequired);
    assert_eq!(paid.terms.unwrap().max_charge, usd("5.00"));
    assert_eq!(
        evaluate(&p, &f, &verified("club", "verified_community"), &env).outcome,
        Outcome::ApprovalRequired
    );
    assert_eq!(
        evaluate(&p, &f, &verified("x", "verified_other"), &env).outcome,
        Outcome::Deny
    );
}

#[test]
fn unknown_requester_denied_and_self_asserted_category_ignored() {
    let p = enabled_policy();
    let d = evaluate(
        &p,
        &facts(60 * MIN),
        &unverified("mallory", Some("verified_academic")),
        &idle_env(),
    );
    assert_eq!(d.outcome, Outcome::Deny);
    assert_eq!(d.reasons[0].code, ReasonCode::IdentityUnverified);
}

#[test]
fn self_asserted_category_ignored_even_without_verification_requirement() {
    let mut p = enabled_policy();
    p.sharing.require_verified_identity = false;
    let d = evaluate(
        &p,
        &facts(60 * MIN),
        &unverified("mallory", Some("verified_academic")),
        &idle_env(),
    );
    // Falls through to the `unknown` catch-all rather than matching academic.
    assert_eq!(d.outcome, Outcome::Deny);
    assert_eq!(d.matched_rule.as_deref(), Some("unknown"));
}

#[test]
fn thirty_minutes_quotes_two_fifty() {
    let p = enabled_policy();
    let d = evaluate(
        &p,
        &facts(30 * MIN),
        &verified("acme", "verified_commercial"),
        &idle_env(),
    );
    let t = d.terms.unwrap();
    assert_eq!(t.estimate, usd("2.50"));
}

#[test]
fn minimum_charge_applies_to_short_quotes() {
    let p = enabled_policy();
    let d = evaluate(
        &p,
        &facts(MIN),
        &verified("acme", "verified_commercial"),
        &idle_env(),
    );
    assert_eq!(d.terms.unwrap().estimate, usd("0.50"));
}

#[test]
fn monetization_toggle() {
    let mut p = enabled_policy();
    p.pricing.enabled = false;
    let d = evaluate(
        &p,
        &facts(60 * MIN),
        &verified("acme", "verified_commercial"),
        &idle_env(),
    );
    assert_eq!(d.reasons[0].code, ReasonCode::MonetizationDisabled);
    // Free access still works with monetisation off.
    let d = evaluate(
        &p,
        &facts(60 * MIN),
        &verified("lab", "verified_academic"),
        &idle_env(),
    );
    assert_eq!(d.outcome, Outcome::Allow);
}

#[test]
fn busy_hot_and_unreadable_devices_are_not_offered() {
    let p = enabled_policy();
    let who = verified("lab", "verified_academic");
    let busy = env_with(Metric::available(90), Metric::available(45));
    assert_eq!(
        evaluate(&p, &facts(MIN), &who, &busy).reasons[0].code,
        ReasonCode::DeviceBusy
    );
    let hot = env_with(Metric::available(5), Metric::available(90));
    assert_eq!(
        evaluate(&p, &facts(MIN), &who, &hot).reasons[0].code,
        ReasonCode::DeviceTooHot
    );
    let unknown = env_with(
        Metric::unavailable(Unavailable::NotSupported),
        Metric::available(40),
    );
    assert_eq!(
        evaluate(&p, &facts(MIN), &who, &unknown).reasons[0].code,
        ReasonCode::MetricUnavailable
    );
}

#[test]
fn capacity_duration_and_budget_limits() {
    let p = enabled_policy();
    let who = verified("acme", "verified_commercial");
    let mut env = idle_env();
    env.active_leases = 1;
    assert_eq!(
        evaluate(&p, &facts(MIN), &who, &env).reasons[0].code,
        ReasonCode::CapacityExhausted
    );
    assert_eq!(
        evaluate(&p, &facts(9 * 60 * MIN), &who, &idle_env()).reasons[0].code,
        ReasonCode::DurationExceedsLimit
    );
    let mut f = facts(60 * MIN);
    f.max_budget = Some(usd("4.99"));
    assert_eq!(
        evaluate(&p, &f, &who, &idle_env()).reasons[0].code,
        ReasonCode::BudgetExceeded
    );
    f.max_budget = Some(usd("5.00"));
    assert_eq!(
        evaluate(&p, &f, &who, &idle_env()).outcome,
        Outcome::PaymentRequired
    );
    f.quantity = 2;
    f.max_budget = None;
    assert_eq!(
        evaluate(&p, &f, &who, &idle_env()).reasons[0].code,
        ReasonCode::InsufficientDevices
    );
}

#[test]
fn unsupported_resource_denied() {
    let p = enabled_policy();
    let mut f = facts(MIN);
    f.resource = ResourceKind::Cpu;
    let d = evaluate(&p, &f, &verified("lab", "verified_academic"), &idle_env());
    assert_eq!(d.reasons[0].code, ReasonCode::ResourceUnsupported);
}

#[test]
fn evaluation_is_deterministic() {
    let p = enabled_policy();
    let who = verified("acme", "verified_commercial");
    let a = evaluate(&p, &facts(45 * MIN), &who, &idle_env());
    let b = evaluate(&p, &facts(45 * MIN), &who, &idle_env());
    assert_eq!(a, b);
}

#[test]
fn rejects_invalid_and_contradictory_policies() {
    let cases = [
        ("version: 2\n", "unsupported"),
        (
            &DEFAULT_POLICY_YAML.replace("gpu_hour: \"5.00\"", "gpu_hour: 5.00"),
            "quoted string",
        ),
        (
            &DEFAULT_POLICY_YAML.replace(
                "decision: allow\n    rate: \"0.00\"",
                "decision: allow\n    rate: \"1.00\"",
            ),
            "allow",
        ),
        (
            &DEFAULT_POLICY_YAML.replace(
                "max_utilization_percent: 40",
                "max_utilization_percent: 140",
            ),
            "0-100",
        ),
        (
            &DEFAULT_POLICY_YAML.replace("default_decision: deny", "default_decision: allow"),
            "unknown variant",
        ),
        (
            &DEFAULT_POLICY_YAML.replace(
                "  - name: unknown\n    decision: deny",
                "  - name: unknown\n    decision: deny\n  - name: later\n    decision: allow",
            ),
            "unreachable",
        ),
        (
            &DEFAULT_POLICY_YAML.replace("minimum_charge: \"0.50\"", "minimum_charge: \"0.505\""),
            "decimal places",
        ),
        (
            &DEFAULT_POLICY_YAML.replace("quotes:", "surprise: 1\nquotes:"),
            "unknown field",
        ),
        (
            &DEFAULT_POLICY_YAML.replace("  - name: community", "  - name: academic-research"),
            "duplicate",
        ),
    ];
    for (text, needle) in cases {
        let err = Policy::from_yaml(text).expect_err(needle).to_string();
        assert!(err.contains(needle), "expected `{needle}` in: {err}");
    }
}

#[test]
fn zero_rate_payment_rule_is_contradictory() {
    let text = DEFAULT_POLICY_YAML.replace("gpu_hour: \"5.00\"", "gpu_hour: \"0.00\"");
    let err = Policy::from_yaml(&text).unwrap_err().to_string();
    assert!(err.contains("zero rate"), "{err}");
}

#[test]
fn set_path_edits_and_validates() {
    let (yaml, v) = set_path(DEFAULT_POLICY_YAML, "pricing.gpu_hour", "7.25").unwrap();
    assert_eq!(v.policy.pricing.gpu_hour.to_string(), "7.25");
    assert!(Policy::from_yaml(&yaml).is_ok());
    let (_, v) = set_path(&yaml, "sharing.enabled", "true").unwrap();
    assert!(v.policy.sharing.enabled);
    let (_, v) = set_path(DEFAULT_POLICY_YAML, "rules.commercial-ai.rate", "9.00").unwrap();
    assert_eq!(v.policy.rules[1].rate.unwrap().to_string(), "9.00");
    assert!(set_path(DEFAULT_POLICY_YAML, "pricing.gpu_hour", "-1").is_err());
    assert!(set_path(DEFAULT_POLICY_YAML, "pricing.bogus", "1").is_err());
    assert!(set_path(DEFAULT_POLICY_YAML, "rules.nope.rate", "1.00").is_err());
}

#[test]
fn digest_changes_with_content() {
    let a = Policy::from_yaml(DEFAULT_POLICY_YAML).unwrap();
    let (_, b) = set_path(DEFAULT_POLICY_YAML, "pricing.gpu_hour", "6.00").unwrap();
    assert_ne!(a.digest, b.digest);
    assert_eq!(a.digest.len(), 64);
}

#[test]
fn example_policies_are_valid() {
    for (name, text) in [
        (
            "default",
            include_str!("../../../examples/policies/default.yaml"),
        ),
        (
            "night-owl",
            include_str!("../../../examples/policies/night-owl.yaml"),
        ),
        (
            "free-for-friends",
            include_str!("../../../examples/policies/free-for-friends.yaml"),
        ),
    ] {
        if let Err(e) = Policy::from_yaml(text) {
            panic!("examples/policies/{name}.yaml: {e}");
        }
    }
    assert_eq!(
        include_str!("../../../examples/policies/default.yaml"),
        DEFAULT_POLICY_YAML
    );
}
