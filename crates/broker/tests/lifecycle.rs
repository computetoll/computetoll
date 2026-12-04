#![allow(clippy::unwrap_used)]
//! End-to-end lifecycle tests against a real (temporary) SQLite database,
//! mock hardware and mock payments, with a manual clock. No GPU required.

use compute_toll_audit::EventFilter;
use compute_toll_broker::{Broker, BrokerError, Paths};
use compute_toll_core::{Category, ErrorCode, ManualClock, RequesterId};
use compute_toll_policy::Outcome;
use compute_toll_protocol::{ElapsedSource, LeaseState};
use std::sync::Arc;
use std::time::Duration;

const MIN: Duration = Duration::from_secs(60);

struct Fixture {
    _dir: tempfile::TempDir,
    paths: Paths,
    clock: Arc<ManualClock>,
    broker: Broker,
}

fn rid(s: &str) -> RequesterId {
    RequesterId::new(s).unwrap()
}

fn fixture_with(enable: bool) -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let paths = Paths::under(dir.path());
    Broker::init(&paths, true, false).unwrap();
    let clock = Arc::new(ManualClock::new(compute_toll_core::clock::ts(
        "2026-12-02T12:00:00Z",
    )));
    let mut broker = Broker::open_with_clock(paths.clone(), clock.clone()).unwrap();
    if enable {
        broker.set_policy("sharing.enabled", "true").unwrap();
        broker.set_policy("pricing.enabled", "true").unwrap();
    }
    for (id, cat) in [
        ("lab.example.edu", "verified_academic"),
        ("acme-ai", "verified_commercial"),
        ("makerspace", "verified_community"),
    ] {
        broker
            .add_identity(rid(id), Category::new(cat).unwrap(), None)
            .unwrap();
    }
    Fixture {
        _dir: dir,
        paths,
        clock,
        broker,
    }
}

fn fixture() -> Fixture {
    fixture_with(true)
}

fn submit(f: &mut Fixture, who: &str, d: Duration) -> compute_toll_broker::LeaseRecord {
    let req = f.broker.new_request(rid(who), None, 1, d);
    f.broker.submit(req).unwrap().record
}

fn reopen_with_settings(f: &mut Fixture, from: &str, to: &str) {
    let file = f.paths.settings_file();
    let s = std::fs::read_to_string(&file).unwrap().replace(from, to);
    std::fs::write(&file, s).unwrap();
    f.broker = Broker::open_with_clock(f.paths.clone(), f.clock.clone()).unwrap();
}

#[test]
fn sharing_disabled_by_default() {
    let mut f = fixture_with(false);
    let r = submit(&mut f, "lab.example.edu", 60 * MIN);
    assert_eq!(r.state, LeaseState::Denied);
    assert_eq!(r.decision.outcome, Outcome::Deny);
}

#[test]
fn unknown_requester_denied_even_when_claiming_a_category() {
    let mut f = fixture();
    let req = f.broker.new_request(
        rid("mallory"),
        Some("verified_academic".into()),
        1,
        60 * MIN,
    );
    let r = f.broker.submit(req).unwrap().record;
    assert_eq!(r.state, LeaseState::Denied);
    assert!(!r.identity.is_verified());
}

#[test]
fn paid_lease_full_lifecycle_thirty_minutes_costs_two_fifty() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    assert_eq!(r.decision.outcome, Outcome::PaymentRequired);
    assert_eq!(r.state, LeaseState::Quoted);
    assert_eq!(
        r.offer.as_ref().unwrap().terms.max_charge.to_string(),
        "USD 5.00"
    );

    let r = f.broker.accept(&r.id).unwrap();
    assert_eq!(r.state, LeaseState::Authorized);
    assert_eq!(r.devices, vec!["mock:0".to_string()]);
    assert!(r.payment.as_ref().unwrap().simulated);

    let r = f.broker.start(&r.id).unwrap();
    assert_eq!(r.state, LeaseState::Active);
    f.clock.advance(30 * MIN);
    let r = f.broker.complete(&r.id, None).unwrap();
    assert_eq!(r.state, LeaseState::Completed);
    let receipt = r.receipt.unwrap();
    assert_eq!(receipt.bill.amount.to_string(), "USD 2.50");
    assert_eq!(receipt.elapsed_source, ElapsedSource::WallClock);
    assert_eq!(receipt.payment.unwrap().status, "captured");
}

#[test]
fn simulated_elapsed_override() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    f.broker.accept(&r.id).unwrap();
    f.broker.start(&r.id).unwrap();
    let r = f.broker.complete(&r.id, Some(30 * MIN)).unwrap();
    let rc = r.receipt.unwrap();
    assert_eq!(rc.bill.amount.to_string(), "USD 2.50");
    assert_eq!(rc.elapsed_source, ElapsedSource::Simulated);
}

#[test]
fn free_lease_needs_no_payment() {
    let mut f = fixture();
    reopen_with_settings(&mut f, "adapter: mock", "adapter: none");
    let r = submit(&mut f, "lab.example.edu", 60 * MIN);
    assert_eq!(r.decision.outcome, Outcome::Allow);
    let r = f.broker.accept(&r.id).unwrap();
    assert!(r.payment.is_none());
    f.broker.start(&r.id).unwrap();
    let r = f.broker.complete(&r.id, Some(60 * MIN)).unwrap();
    assert!(r.receipt.unwrap().bill.amount.is_zero());
}

#[test]
fn approval_flow_and_rejection() {
    let mut f = fixture();
    let r = submit(&mut f, "makerspace", 60 * MIN);
    let r2 = submit(&mut f, "makerspace", 30 * MIN);
    assert_eq!(r.state, LeaseState::AwaitingApproval);
    assert_eq!(r.decision.outcome, Outcome::ApprovalRequired);
    let err = f.broker.accept(&r.id).unwrap_err();
    assert_eq!(err.code(), ErrorCode::InvalidTransition);
    let r = f.broker.approve(&r.id).unwrap();
    assert_eq!(r.state, LeaseState::Quoted);
    assert_eq!(
        f.broker.accept(&r.id).unwrap().state,
        LeaseState::Authorized
    );

    assert_eq!(f.broker.reject(&r2.id).unwrap().state, LeaseState::Denied);
    assert!(f.broker.approve(&r2.id).is_err());
}

#[test]
fn expired_quote_cannot_be_accepted() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    f.clock.advance(16 * MIN); // default quote ttl is 15m
    let err = f.broker.accept(&r.id).unwrap_err();
    assert_eq!(err.code(), ErrorCode::QuoteExpired);
    assert_eq!(f.broker.lease(&r.id).unwrap().state, LeaseState::Expired);
}

#[test]
fn invalid_transitions_are_rejected() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    assert!(matches!(
        f.broker.start(&r.id),
        Err(BrokerError::InvalidState { .. })
    ));
    assert!(matches!(
        f.broker.complete(&r.id, None),
        Err(BrokerError::InvalidState { .. })
    ));
    f.broker.accept(&r.id).unwrap();
    assert!(matches!(
        f.broker.accept(&r.id),
        Err(BrokerError::InvalidState { .. })
    ));
    assert_eq!(
        f.broker.lease("ls_missing").unwrap_err().code(),
        ErrorCode::NotFound
    );
}

#[test]
fn duplicate_request_is_idempotent_and_conflicts_are_rejected() {
    let mut f = fixture();
    let req = f.broker.new_request(rid("acme-ai"), None, 1, 60 * MIN);
    let a = f.broker.submit(req.clone()).unwrap();
    let b = f.broker.submit(req.clone()).unwrap();
    assert!(!a.idempotent_replay);
    assert!(b.idempotent_replay);
    assert_eq!(a.record.id, b.record.id);
    assert_eq!(f.broker.leases(None, 100).unwrap().len(), 1);

    let mut changed = req;
    changed.quantity = 2;
    assert_eq!(
        f.broker.submit(changed).unwrap_err().code(),
        ErrorCode::Conflict
    );
}

#[test]
fn replayed_nonce_is_rejected() {
    let mut f = fixture();
    let first = f.broker.new_request(rid("acme-ai"), None, 1, 60 * MIN);
    f.broker.submit(first.clone()).unwrap();
    let mut replay = f.broker.new_request(rid("acme-ai"), None, 1, 60 * MIN);
    replay.nonce = first.nonce;
    assert_eq!(
        f.broker.submit(replay).unwrap_err().code(),
        ErrorCode::Replay
    );
}

#[test]
fn expired_request_is_rejected() {
    let mut f = fixture();
    let req = f.broker.new_request(rid("acme-ai"), None, 1, 60 * MIN);
    f.clock.advance(6 * MIN);
    assert_eq!(
        f.broker.submit(req).unwrap_err().code(),
        ErrorCode::RequestExpired
    );
}

#[test]
fn failed_mock_payment_fails_the_lease() {
    let mut f = fixture();
    reopen_with_settings(&mut f, "mock_outcome: approve", "mock_outcome: decline");
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    let err = f.broker.accept(&r.id).unwrap_err();
    assert_eq!(err.code(), ErrorCode::PaymentDeclined);
    let r = f.broker.lease(&r.id).unwrap();
    assert_eq!(r.state, LeaseState::Failed);
    assert!(r.devices.is_empty());
}

#[test]
fn payments_disabled_leaves_quote_open() {
    let mut f = fixture();
    reopen_with_settings(&mut f, "adapter: mock", "adapter: none");
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    assert_eq!(
        f.broker.accept(&r.id).unwrap_err().code(),
        ErrorCode::PaymentsDisabled
    );
    assert_eq!(f.broker.lease(&r.id).unwrap().state, LeaseState::Quoted);
}

#[test]
fn no_double_allocation() {
    let mut f = fixture();
    let a = submit(&mut f, "acme-ai", 60 * MIN);
    let b = submit(&mut f, "lab.example.edu", 60 * MIN);
    f.broker.accept(&a.id).unwrap();
    // The single mock GPU is reserved, so the second quote cannot be authorised.
    assert_eq!(
        f.broker.accept(&b.id).unwrap_err().code(),
        ErrorCode::CapacityExhausted
    );
    // New requests are denied while capacity is held.
    let c = submit(&mut f, "lab.example.edu", 60 * MIN);
    assert_eq!(c.state, LeaseState::Denied);
    // Releasing capacity allows the second quote through.
    f.broker
        .revoke(&a.id, Some("owner needs the GPU"), None)
        .unwrap();
    assert_eq!(
        f.broker.accept(&b.id).unwrap().state,
        LeaseState::Authorized
    );
}

#[test]
fn revocation_of_active_lease_bills_elapsed_without_minimum() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    f.broker.accept(&r.id).unwrap();
    f.broker.start(&r.id).unwrap();
    f.clock.advance(MIN);
    let r = f.broker.revoke(&r.id, None, None).unwrap();
    assert_eq!(r.state, LeaseState::Revoked);
    let rc = r.receipt.unwrap();
    assert_eq!(rc.bill.amount.to_string(), "USD 0.08");
    assert!(!rc.bill.minimum_applied);
    assert!(f.broker.revoke(&r.id, None, None).is_err());
}

#[test]
fn revocation_before_activation_cancels_payment_hold() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    f.broker.accept(&r.id).unwrap();
    let r = f.broker.revoke(&r.id, None, None).unwrap();
    assert_eq!(r.payment.unwrap().status, "cancelled");
    assert!(r.receipt.is_none());
}

#[test]
fn leases_expire_and_auto_complete() {
    let mut f = fixture();
    // Authorised but never started → expires after the start window.
    let a = submit(&mut f, "lab.example.edu", 30 * MIN);
    f.broker.accept(&a.id).unwrap();
    f.clock.advance(16 * MIN);
    assert_eq!(f.broker.lease(&a.id).unwrap().state, LeaseState::Expired);

    // Active lease past its reservation completes at the full duration.
    let b = submit(&mut f, "acme-ai", 30 * MIN);
    f.broker.accept(&b.id).unwrap();
    f.broker.start(&b.id).unwrap();
    f.clock.advance(45 * MIN);
    let b = f.broker.lease(&b.id).unwrap();
    assert_eq!(b.state, LeaseState::Completed);
    let rc = b.receipt.unwrap();
    assert_eq!(rc.elapsed_source, ElapsedSource::FullReservation);
    assert_eq!(rc.bill.amount.to_string(), "USD 2.50");
}

#[test]
fn removing_trust_blocks_acceptance() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    f.broker.remove_identity(&rid("acme-ai")).unwrap();
    assert_eq!(
        f.broker.accept(&r.id).unwrap_err().code(),
        ErrorCode::PolicyRefused
    );
}

#[test]
fn audit_trail_persists_and_verifies() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    f.broker.accept(&r.id).unwrap();
    f.broker.start(&r.id).unwrap();
    f.broker.complete(&r.id, Some(30 * MIN)).unwrap();
    drop(f.broker);
    let broker = Broker::open_with_clock(f.paths.clone(), f.clock.clone()).unwrap();
    let events = broker
        .audit_events(&EventFilter {
            lease_id: Some(r.id.clone()),
            ..Default::default()
        })
        .unwrap();
    let kinds: Vec<&str> = events.iter().map(|e| e.kind.as_str()).collect();
    for k in [
        "request_received",
        "policy_decision",
        "quote_issued",
        "quote_accepted",
        "payment_authorized",
        "lease_authorized",
        "lease_activated",
        "payment_captured",
        "lease_completed",
        "receipt_issued",
    ] {
        assert!(kinds.contains(&k), "missing {k} in {kinds:?}");
    }
    assert!(broker.verify_audit(None).unwrap().ok);
    // No request payload beyond the declared fields is stored.
    let json = serde_json::to_string(&events).unwrap();
    assert!(!json.contains("prompt"));
}

#[test]
fn quote_preview_is_deterministic_and_read_only() {
    let mut f = fixture();
    let a = f
        .broker
        .preview_quote(Some(rid("acme-ai")), 1, 30 * MIN)
        .unwrap();
    let b = f
        .broker
        .preview_quote(Some(rid("acme-ai")), 1, 30 * MIN)
        .unwrap();
    assert_eq!(a.decision, b.decision);
    assert_eq!(a.list_price.estimate.to_string(), "USD 2.50");
    assert!(f.broker.leases(None, 10).unwrap().is_empty());
}

#[test]
fn policy_changes_are_validated_and_audited() {
    let mut f = fixture();
    assert!(f.broker.set_policy("pricing.gpu_hour", "abc").is_err());
    let v = f.broker.set_policy("pricing.gpu_hour", "8.00").unwrap();
    assert_eq!(v.policy.pricing.gpu_hour.to_string(), "8.00");
    let r = submit(&mut f, "acme-ai", 30 * MIN);
    assert_eq!(r.offer.unwrap().terms.max_charge.to_string(), "USD 4.00");
    let changes = f
        .broker
        .audit_events(&EventFilter {
            kind: Some("policy_changed".into()),
            ..Default::default()
        })
        .unwrap();
    assert_eq!(changes.len(), 3);
}

#[cfg(unix)]
#[test]
fn files_are_owner_only() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    for p in [
        f.paths.policy_file(),
        f.paths.settings_file(),
        f.paths.identities_file(),
        f.paths.database_file(),
    ] {
        let mode = std::fs::metadata(&p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{}", p.display());
    }
    let mode = std::fs::metadata(&f.paths.config_dir)
        .unwrap()
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700);
}

#[test]
fn init_preserves_existing_files() {
    let f = fixture();
    let before = std::fs::read_to_string(f.paths.policy_file()).unwrap();
    let report = Broker::init(&f.paths, false, false).unwrap();
    assert!(report.created.is_empty());
    assert_eq!(
        std::fs::read_to_string(f.paths.policy_file()).unwrap(),
        before
    );
}

#[test]
fn not_initialized_is_reported() {
    let dir = tempfile::tempdir().unwrap();
    let err = Broker::open(Paths::under(dir.path())).err().unwrap();
    assert_eq!(err.code(), ErrorCode::NotInitialized);
}

// ----- v0.1.1 security regressions -----------------------------------------

fn reopen(f: &mut Fixture) {
    f.broker = Broker::open_with_clock(f.paths.clone(), f.clock.clone()).unwrap();
}

/// Finding 5: switching payment adapters with a paid lease outstanding must
/// not lock the owner out; settlement uses the adapter that authorised it.
#[test]
fn adapter_switch_does_not_block_revocation_or_other_commands() {
    let mut f = fixture();
    // A paid quote that will expire after the switch, and a paid active lease.
    let quoted = submit(&mut f, "acme-ai", 30 * MIN);
    let active = submit(&mut f, "acme-ai", 30 * MIN);
    f.broker.accept(&active.id).unwrap();
    f.broker.start(&active.id).unwrap();
    reopen_with_settings(&mut f, "adapter: mock", "adapter: none");
    f.broker.status().unwrap();
    let r = f.broker.revoke(&active.id, None, Some(10 * MIN)).unwrap();
    assert_eq!(r.state, LeaseState::Revoked);
    assert_eq!(r.payment.unwrap().status, "captured");
    f.clock.advance(60 * MIN);
    f.broker.leases(None, 10).unwrap();
    assert_eq!(
        f.broker.lease(&quoted.id).unwrap().state,
        LeaseState::Expired
    );
    assert!(f.broker.status().unwrap().warnings.is_empty());
}

/// Finding 5: one unreadable lease record is quarantined instead of making
/// every command fail.
#[test]
fn corrupt_lease_is_quarantined_not_blocking() {
    let mut f = fixture();
    let a = submit(&mut f, "acme-ai", 30 * MIN);
    let b = submit(&mut f, "lab.example.edu", 30 * MIN);
    let conn = rusqlite_open(&f.paths);
    conn.execute(
        "UPDATE leases SET record = '{broken' WHERE id = ?1",
        [&a.id],
    )
    .unwrap();
    drop(conn);
    // Commands keep working; the broken lease is reported.
    let s = f.broker.status().unwrap();
    assert!(
        s.warnings.iter().any(|w| w.contains(&a.id)),
        "{:?}",
        s.warnings
    );
    assert_eq!(
        f.broker.accept(&b.id).unwrap().state,
        LeaseState::Authorized
    );
    assert!(f.broker.revoke(&b.id, None, None).is_ok());
}

fn rusqlite_open(paths: &Paths) -> rusqlite::Connection {
    rusqlite::Connection::open(paths.database_file()).unwrap()
}

/// Finding 6: a quote issued before a rule changed to require approval cannot
/// be accepted without that approval.
#[test]
fn accept_requires_approval_added_after_quote() {
    let mut f = fixture();
    let r = submit(&mut f, "lab.example.edu", 30 * MIN);
    assert_eq!(r.state, LeaseState::Quoted);
    f.broker
        .set_policy("rules.academic-research.decision", "require_approval")
        .unwrap();
    let err = f.broker.accept(&r.id).unwrap_err();
    assert_eq!(err.code(), ErrorCode::PolicyRefused, "{err}");
    assert_eq!(f.broker.lease(&r.id).unwrap().state, LeaseState::Quoted);
}

/// Finding 6: accepting early must not let a lease start inside time the
/// owner reserved.
#[test]
fn start_rechecks_schedule() {
    let mut f = fixture();
    let file = f.paths.policy_file();
    let text = std::fs::read_to_string(&file)
        .unwrap()
        .replace("  ttl: 15m", "  ttl: 2h");
    let text = text.replace(
        "    max_lease_duration: 8h",
        "    max_lease_duration: 8h\n    schedule:\n      timezone: utc\n      reserved:\n        - { days: [wed], start: \"13:00\", end: \"15:00\" }",
    );
    std::fs::write(&file, text).unwrap();
    reopen(&mut f);
    // 12:00 UTC Wednesday: a 30m lease is fine now.
    let r = submit(&mut f, "acme-ai", 30 * MIN);
    assert_eq!(r.state, LeaseState::Quoted, "{:?}", r.decision);
    f.broker.accept(&r.id).unwrap();
    // 13:30: inside the reserved window.
    f.clock.advance(90 * MIN);
    let err = f.broker.start(&r.id).unwrap_err();
    assert_eq!(err.code(), ErrorCode::PolicyRefused, "{err}");
    assert_eq!(f.broker.lease(&r.id).unwrap().state, LeaseState::Authorized);
}

/// Finding 6: a device that became busy since acceptance blocks start.
#[test]
fn start_rechecks_idle_state() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 30 * MIN);
    f.broker.accept(&r.id).unwrap();
    reopen_with_settings(&mut f, "utilization_percent: 3", "utilization_percent: 95");
    assert_eq!(
        f.broker.start(&r.id).unwrap_err().code(),
        ErrorCode::PolicyRefused
    );
}

/// Finding 7: retention below one day would let replays through after prune.
#[test]
fn retention_below_one_day_is_rejected() {
    let mut f = fixture();
    let file = f.paths.settings_file();
    let s = std::fs::read_to_string(&file)
        .unwrap()
        .replace("retention_days: 365", "retention_days: 0");
    std::fs::write(&file, s).unwrap();
    let err = Broker::open_with_clock(f.paths.clone(), f.clock.clone())
        .err()
        .unwrap();
    assert_eq!(err.code(), ErrorCode::InvalidConfig);
    f.paths = f.paths.clone();
}

/// Finding 4: editing a receipt in the database is detected by verify.
#[test]
fn receipt_tampering_is_detected() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 60 * MIN);
    f.broker.accept(&r.id).unwrap();
    f.broker.start(&r.id).unwrap();
    f.broker.complete(&r.id, Some(30 * MIN)).unwrap();
    let ok = f.broker.verify_audit(None).unwrap();
    assert!(ok.ok, "{ok:?}");
    assert!(ok.leases_checked >= 1);
    let conn = rusqlite_open(&f.paths);
    let rec: String = conn
        .query_row("SELECT record FROM leases WHERE id = ?1", [&r.id], |x| {
            x.get(0)
        })
        .unwrap();
    let tampered = rec.replace("\"minor_units\":250", "\"minor_units\":9999");
    assert_ne!(rec, tampered);
    conn.execute(
        "UPDATE leases SET record = ?1 WHERE id = ?2",
        [&tampered, &r.id],
    )
    .unwrap();
    drop(conn);
    let bad = f.broker.verify_audit(None).unwrap();
    assert!(!bad.ok);
}

/// Finding 11: concurrent trust-store edits from two processes are not lost.
#[test]
fn concurrent_trust_edits_are_not_lost() {
    let mut f = fixture();
    let mut other = Broker::open_with_clock(f.paths.clone(), f.clock.clone()).unwrap();
    f.broker
        .add_identity(
            rid("first"),
            Category::new("verified_academic").unwrap(),
            None,
        )
        .unwrap();
    other
        .add_identity(
            rid("second"),
            Category::new("verified_academic").unwrap(),
            None,
        )
        .unwrap();
    reopen(&mut f);
    let ids: Vec<String> = f
        .broker
        .trust()
        .identities
        .iter()
        .map(|t| t.id.to_string())
        .collect();
    assert!(
        ids.contains(&"first".to_string()) && ids.contains(&"second".to_string()),
        "{ids:?}"
    );
}

/// Finding 12: events are stamped with write time; a back-dated completion
/// records its effective end in the event data instead.
#[test]
fn audit_timestamps_are_write_time() {
    let mut f = fixture();
    let r = submit(&mut f, "acme-ai", 30 * MIN);
    f.broker.accept(&r.id).unwrap();
    f.broker.start(&r.id).unwrap();
    f.clock.advance(3 * 60 * MIN);
    f.broker.lease(&r.id).unwrap();
    let events = f
        .broker
        .audit_events(&EventFilter {
            lease_id: Some(r.id.clone()),
            ..Default::default()
        })
        .unwrap();
    let ts: Vec<&str> = events.iter().map(|e| e.ts.as_str()).collect();
    let mut sorted = ts.clone();
    sorted.sort();
    assert_eq!(ts, sorted, "event timestamps must be non-decreasing");
    let done = events.iter().find(|e| e.kind == "lease_completed").unwrap();
    assert!(done.data.get("ended_at").is_some());
}
