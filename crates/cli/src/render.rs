//! Human-readable output.

use crate::Out;
use compute_toll_audit::AuditEvent;
use compute_toll_broker::{
    DeviceReport, InitReport, LeaseRecord, Paths, QuotePreview, StatusReport, TrustStore,
};
use compute_toll_core::{VerificationStatus, format_duration};
use compute_toll_hardware::{BackendState, BackendStatus, Metric};
use compute_toll_metering::PriceTerms;
use compute_toll_policy::{Outcome, ValidatedPolicy};
use compute_toll_protocol::{LeaseState, Receipt};
use std::time::Duration;

const MIB: f64 = 1024.0 * 1024.0;

fn yes_no(b: bool) -> &'static str {
    if b { "Yes" } else { "No" }
}

fn on_off(b: bool) -> &'static str {
    if b { "enabled" } else { "disabled" }
}

pub fn init(r: &InitReport, paths: &Paths) {
    println!("Compute Toll initialised in {}", paths.config_dir.display());
    for f in &r.created {
        println!("  created  {f}");
    }
    for f in &r.kept {
        println!("  kept     {f} (already exists; use --force to overwrite)");
    }
    println!("  database {}", paths.database_file().display());
    if r.simulated {
        println!("\nSimulation mode: mock hardware and mock payments. No money moves.");
    }
    println!(
        "\nDefaults are conservative: sharing and monetisation are OFF; unknown requesters are denied."
    );
    println!("Next: compute-toll status   |   compute-toll devices   |   compute-toll policy show");
}

pub fn status(s: &StatusReport) {
    println!("Compute Toll {}", env!("CARGO_PKG_VERSION"));
    println!("  sharing        {}", on_off(s.sharing_enabled));
    println!("  monetisation   {}", on_off(s.monetization_enabled));
    let min = s
        .minimum_charge
        .as_deref()
        .map(|m| format!(", minimum {} {m}", s.currency))
        .unwrap_or_default();
    println!(
        "  list price     {} {} per reserved GPU-hour{min}",
        s.currency, s.gpu_hour
    );
    println!(
        "  payments       {}{}",
        s.payments_adapter,
        if s.payments_simulated {
            " (SIMULATED — no money moves)"
        } else {
            ""
        }
    );
    println!("  devices        {}", s.devices);
    let active: Vec<String> = s
        .backends
        .iter()
        .filter(|b| b.state == BackendState::Active)
        .map(|b| b.name.clone())
        .collect();
    println!(
        "  backends       {}",
        if active.is_empty() {
            "none active".into()
        } else {
            active.join(", ")
        }
    );
    println!(
        "  trusted        {} identit{}",
        s.trusted_identities,
        if s.trusted_identities == 1 {
            "y"
        } else {
            "ies"
        }
    );
    if s.open_leases.is_empty() {
        println!("  open leases    none");
    } else {
        let parts: Vec<String> = s
            .open_leases
            .iter()
            .map(|(k, n)| format!("{n} {k}"))
            .collect();
        println!("  open leases    {}", parts.join(", "));
    }
    println!("  policy digest  {}", &s.policy_digest[..16]);
    println!("  daemon         {}", s.daemon);
    for w in &s.policy_warnings {
        println!("  warning        {w}");
    }
    for w in &s.warnings {
        println!("  attention      {w}");
    }
}

fn metric_pct(m: &Metric<u8>) -> String {
    m.value()
        .map(|v| format!("{v} %"))
        .unwrap_or_else(|| m.to_string())
}

pub fn devices(reports: &[DeviceReport], warnings: &[String], backends: &[BackendStatus]) {
    if reports.is_empty() {
        println!("No supported devices found.");
    }
    for r in reports {
        let d = &r.device;
        println!("{}  {}  [{}]", d.id, d.name, d.backend);
        if let Some(v) = d.driver_version.value() {
            println!("  driver        {v}");
        }
        match &r.telemetry {
            Some(t) => {
                println!("  utilization   {}", metric_pct(&t.utilization_percent));
                let mem = match (t.memory_used_bytes.value(), t.memory_total_bytes.value()) {
                    (Some(u), Some(tot)) => {
                        format!("{:.0} MiB / {:.0} MiB", *u as f64 / MIB, *tot as f64 / MIB)
                    }
                    _ => t.memory_used_bytes.to_string(),
                };
                println!("  memory        {mem}");
                println!(
                    "  temperature   {}",
                    t.temperature_celsius
                        .value()
                        .map(|v| format!("{v} °C"))
                        .unwrap_or_else(|| t.temperature_celsius.to_string())
                );
                println!(
                    "  power         {}",
                    t.power_milliwatts
                        .value()
                        .map(|v| format!("{:.1} W", *v as f64 / 1000.0))
                        .unwrap_or_else(|| t.power_milliwatts.to_string())
                );
                match t.processes.value() {
                    Some(p) => println!("  processes     {} attributed by the driver", p.len()),
                    None => println!("  processes     {}", t.processes.as_ref_display()),
                }
            }
            None => println!(
                "  telemetry     unavailable: {}",
                r.error.as_deref().unwrap_or("unknown error")
            ),
        }
    }
    for w in warnings {
        println!("warning: {w}");
    }
    println!("\nBackends:");
    for b in backends {
        println!(
            "  {:<11} {:<12} {}",
            b.name,
            format!("{:?}", b.state).to_lowercase(),
            b.detail
        );
    }
}

trait DisplayMetricVec {
    fn as_ref_display(&self) -> String;
}

impl<T> DisplayMetricVec for Metric<T> {
    fn as_ref_display(&self) -> String {
        match self {
            Metric::Available { .. } => "available".into(),
            Metric::Unavailable { reason } => format!("unavailable ({reason})"),
        }
    }
}

pub fn watch_line(reports: &[DeviceReport]) {
    let now = jiff::ZonedDateTime::now().strftime("%H:%M:%S");
    if reports.is_empty() {
        println!("{now}  no devices");
    }
    for r in reports {
        match &r.telemetry {
            Some(t) => println!(
                "{now}  {:<14} util {:>6}  temp {:>8}  power {:>8}",
                r.device.id,
                metric_pct(&t.utilization_percent),
                t.temperature_celsius
                    .value()
                    .map(|v| format!("{v}°C"))
                    .unwrap_or_else(|| "n/a".into()),
                t.power_milliwatts
                    .value()
                    .map(|v| format!("{:.1}W", *v as f64 / 1000.0))
                    .unwrap_or_else(|| "n/a".into()),
            ),
            None => println!("{now}  {:<14} telemetry unavailable", r.device.id),
        }
    }
}

pub fn policy_valid(out: &Out, v: &ValidatedPolicy) {
    let j = serde_json::json!({"valid": true, "digest": v.digest, "warnings": v.warnings});
    out.emit(&j, || {
        println!(
            "Policy is valid (version {}, digest {}).",
            v.policy.version,
            &v.digest[..16]
        );
        for w in &v.warnings {
            println!("warning: {w}");
        }
    });
}

pub fn identities(t: &TrustStore) {
    if t.identities.is_empty() {
        println!(
            "No trusted identities. Add one with: compute-toll identities add <id> --category <category>"
        );
        return;
    }
    for i in &t.identities {
        println!(
            "{:<28} {:<24} {}",
            i.id,
            i.category,
            i.note.as_deref().unwrap_or("")
        );
    }
}

fn describe_terms(t: &PriceTerms) -> String {
    if t.is_free() {
        return format!("{} 0 (free)", t.currency);
    }
    let dur = format_duration(Duration::from_secs(t.duration_secs));
    let mut s = format!(
        "{} — {} GPU × {dur} × {} {}/GPU-hour (reserved wall-clock)",
        t.max_charge, t.quantity, t.currency, t.rate_per_hour
    );
    if let Some(min) = t.minimum_charge {
        s.push_str(&format!("; minimum {min}"));
    }
    s
}

pub fn quote(q: &QuotePreview) {
    println!("List price  {}", describe_terms(&q.list_price));
    if !q.monetization_enabled {
        println!("            (monetisation is disabled; paid rules currently deny)");
    }
    if !q.sharing_enabled {
        println!("            (sharing is disabled; every request is currently denied)");
    }
    if let (Some(who), Some(d)) = (&q.requester, &q.decision) {
        println!("Requester   {}", identity_line(who));
        println!(
            "Decision    {}{}",
            d.outcome,
            d.matched_rule
                .as_ref()
                .map(|r| format!(" (rule {r})"))
                .unwrap_or_default()
        );
        if let Some(reason) = d.reasons.first() {
            println!("Reason      {}", reason.detail);
        }
        if let Some(t) = &d.terms {
            println!("Price       {}", describe_terms(t));
        }
    }
}

fn identity_line(id: &compute_toll_core::ResolvedIdentity) -> String {
    match &id.verification {
        VerificationStatus::Verified { .. } => format!(
            "{} (listed in your trust store as {}; name match only, not cryptographically authenticated)",
            id.requester_id,
            id.verified_category()
                .map(|c| c.to_string())
                .unwrap_or_default()
        ),
        VerificationStatus::Unverified => {
            let claim = id
                .claimed_category
                .as_ref()
                .map(|c| format!("; claimed `{c}` is ignored"))
                .unwrap_or_default();
            format!("{} (unverified{claim})", id.requester_id)
        }
    }
}

pub fn simulation(r: &LeaseRecord, replay: bool) {
    println!(
        "Simulated request {} — nothing is executed and no money moves.",
        r.request.id
    );
    if replay {
        println!("  (identical request already processed; returning the original result)");
    }
    println!("  Requester   {}", identity_line(&r.identity));
    println!(
        "  Decision    {}{}",
        r.decision.outcome,
        r.decision
            .matched_rule
            .as_ref()
            .map(|x| format!(" (rule {x})"))
            .unwrap_or_default()
    );
    for reason in &r.decision.reasons {
        println!("  Reason      {}", reason.detail);
    }
    if r.decision.outcome != Outcome::Deny {
        if let Some(t) = &r.decision.terms {
            println!("  Price       {}", describe_terms(t));
        }
    }
    println!("  Allocated   {}", yes_no(r.state.holds_capacity()));
    lease_state_line(r);
    next_step(r);
}

fn lease_state_line(r: &LeaseRecord) {
    let extra = match (&r.state, &r.offer) {
        (LeaseState::Quoted, Some(o)) => format!(
            ", quote expires {}",
            o.expires_at.strftime("%Y-%m-%d %H:%M:%S UTC")
        ),
        _ => String::new(),
    };
    println!("  Lease       {} ({}{extra})", r.id, r.state);
}

fn next_step(r: &LeaseRecord) {
    let hint = match r.state {
        LeaseState::Quoted => format!("compute-toll leases accept {}", r.id),
        LeaseState::AwaitingApproval => {
            format!("compute-toll leases approve {}   (or reject)", r.id)
        }
        LeaseState::Authorized => format!("compute-toll leases start {}", r.id),
        LeaseState::Active => format!("compute-toll leases complete {} [--elapsed 30m]", r.id),
        LeaseState::Completed | LeaseState::Revoked if r.receipt.is_some() => {
            format!("compute-toll leases receipt {}", r.id)
        }
        _ => return,
    };
    println!("  Next        {hint}");
}

pub fn lease_summary(r: &LeaseRecord) {
    println!("Lease {} is now {}.", r.id, r.state);
    if let Some(p) = &r.payment {
        println!(
            "  Payment     {} {} via {}{}",
            p.status,
            p.capture
                .as_ref()
                .map(|c| c.amount)
                .unwrap_or(p.authorization.amount),
            p.adapter,
            if p.simulated { " (SIMULATED)" } else { "" }
        );
    }
    if !r.devices.is_empty() {
        println!("  Devices     {}", r.devices.join(", "));
    }
    if let Some(rc) = &r.receipt {
        println!(
            "  Charged     {} for {} billed",
            rc.bill.amount,
            format_duration(Duration::from_millis(rc.bill.billed_ms))
        );
    }
    next_step(r);
}

pub fn lease_table(list: &[LeaseRecord]) {
    if list.is_empty() {
        println!("No leases.");
        return;
    }
    println!(
        "{:<36} {:<18} {:<20} {:<18} {:>8}  PRICE",
        "LEASE", "STATE", "REQUESTER", "DECISION", "DURATION"
    );
    for r in list {
        let price = r
            .receipt
            .as_ref()
            .map(|rc| format!("{} charged", rc.bill.amount))
            .or_else(|| {
                r.offer
                    .as_ref()
                    .map(|o| format!("{} max", o.terms.max_charge))
            })
            .unwrap_or_else(|| "-".into());
        println!(
            "{:<36} {:<18} {:<20} {:<18} {:>8}  {}",
            r.id,
            r.state.as_str(),
            r.identity.requester_id.as_str(),
            r.decision.outcome.to_string(),
            r.request.duration.to_string(),
            price
        );
    }
}

pub fn lease_detail(r: &LeaseRecord) {
    println!("Lease {} ({})", r.id, r.state);
    println!(
        "  Request     {}  {} × {} for {}",
        r.request.id, r.request.quantity, r.request.resource, r.request.duration
    );
    println!("  Requester   {}", identity_line(&r.identity));
    println!("  Decision    {}", r.decision.outcome);
    for reason in &r.decision.reasons {
        println!("              {:?}: {}", reason.code, reason.detail);
    }
    println!(
        "  Policy      v{} digest {}",
        r.policy_version,
        &r.policy_digest[..16]
    );
    if let Some(o) = &r.offer {
        println!("  Offer       {} — {}", o.id, describe_terms(&o.terms));
        println!(
            "              expires {}",
            o.expires_at.strftime("%Y-%m-%d %H:%M:%S UTC")
        );
    }
    if let Some(p) = &r.payment {
        println!(
            "  Payment     {} ({}){}",
            p.status,
            p.authorization.id,
            if p.simulated { " SIMULATED" } else { "" }
        );
    }
    println!("  History");
    for h in &r.history {
        let from = h.from.map(|f| f.to_string()).unwrap_or_else(|| "-".into());
        println!(
            "    {}  {from:>17} → {:<17} {}",
            h.at.strftime("%Y-%m-%d %H:%M:%S"),
            h.to.to_string(),
            h.note
        );
    }
    if let Some(rc) = &r.receipt {
        receipt(rc);
    }
}

pub fn receipt(rc: &Receipt) {
    println!(
        "Receipt {}{}",
        rc.id,
        if rc.simulated { " (SIMULATED)" } else { "" }
    );
    println!("  Lease       {}", rc.lease_id);
    println!("  Requester   {}", rc.requester_id);
    println!("  Ended by    {:?}", rc.ended_by);
    println!(
        "  Basis       {} ({:?} elapsed)",
        rc.bill.basis, rc.elapsed_source
    );
    println!(
        "  Authorised  {}",
        format_duration(Duration::from_secs(rc.bill.authorized_secs))
    );
    println!(
        "  Billed      {}",
        format_duration(Duration::from_millis(rc.bill.billed_ms))
    );
    println!("  Time charge {}", rc.bill.time_charge);
    if rc.bill.minimum_applied {
        println!("  Minimum     applied");
    }
    println!("  Total       {}", rc.bill.amount);
    if let Some(p) = &rc.payment {
        println!(
            "  Payment     {} via {} ({}){}",
            p.status,
            p.adapter,
            p.capture_id.as_deref().unwrap_or("-"),
            if p.simulated { " SIMULATED" } else { "" }
        );
    }
}

pub fn audit(events: &[AuditEvent]) {
    if events.is_empty() {
        println!("No audit events.");
        return;
    }
    for e in events {
        println!(
            "{:>5}  {}  {:<20} {:<36} {}",
            e.seq,
            e.ts,
            e.kind,
            e.lease_id.as_deref().unwrap_or("-"),
            serde_json::to_string(&e.data).unwrap_or_default()
        );
    }
}
