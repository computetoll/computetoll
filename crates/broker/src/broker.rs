//! The broker: the single local service every client (CLI today; daemon,
//! browser extension, SDKs and MCP later) goes through.
//!
//! Every state change happens inside an IMMEDIATE SQLite transaction with a
//! compare-and-swap on the lease state, so concurrent clients cannot double
//! authorise a lease or double allocate a device.

use crate::error::BrokerError;
use crate::paths::{self, Paths};
use crate::record::{LeaseRecord, PaymentRecord, TransitionEntry};
use crate::settings::{PaymentAdapterKind, PaymentSettings, Settings};
use crate::trust::{self, TrustStore, TrustedIdentity};
use compute_toll_audit::{AuditEvent, ChainReport, Db, EventFilter, Store, StoreError};
use compute_toll_core::clock::{self as ctime, Timestamp};
use compute_toll_core::{
    Category, Clock, RequesterId, ResolvedIdentity, ResourceKind, SystemClock, ids,
};
use compute_toll_hardware::{BackendStatus, Device, Hardware, Telemetry};
use compute_toll_metering::{self as metering, EndReason, PriceTerms};
use compute_toll_payments::{MockPayments, NoPayments, PaymentAdapter, PaymentError};
use compute_toll_policy::{
    DEFAULT_POLICY_YAML, Decision, DeviceState, Environment, Outcome, Policy, RequestFacts,
    ValidatedPolicy, evaluate,
};
use compute_toll_protocol::{
    ComputeRequest, ElapsedSource, LeaseState, Offer, PROTOCOL_VERSION, PaymentSummary, Receipt,
    RequesterClaim, ResourceDescription,
};
use serde::Serialize;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

type Result<T> = std::result::Result<T, BrokerError>;

/// Requests awaiting owner approval expire after this long.
pub const APPROVAL_TTL: Duration = Duration::from_secs(24 * 3600);

const OPEN_STATES: [&str; 5] = [
    "quoted",
    "awaiting_approval",
    "awaiting_payment",
    "authorized",
    "active",
];
const TERMINAL_STATES: [&str; 5] = ["denied", "completed", "revoked", "expired", "failed"];

pub struct Broker {
    paths: Paths,
    policy: ValidatedPolicy,
    settings: Settings,
    trust: TrustStore,
    store: Store,
    hardware: Hardware,
    payments: Box<dyn PaymentAdapter>,
    clock: Arc<dyn Clock>,
}

#[derive(Clone, Debug, Serialize)]
pub struct Submission {
    pub record: LeaseRecord,
    /// True when an identical request id + body was already processed.
    pub idempotent_replay: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct DeviceReport {
    pub device: Device,
    pub telemetry: Option<Telemetry>,
    pub error: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct QuotePreview {
    pub list_price: PriceTerms,
    pub monetization_enabled: bool,
    pub sharing_enabled: bool,
    pub requester: Option<ResolvedIdentity>,
    pub decision: Option<Decision>,
}

#[derive(Clone, Debug, Serialize)]
pub struct StatusReport {
    pub config_dir: String,
    pub data_dir: String,
    pub sharing_enabled: bool,
    pub monetization_enabled: bool,
    pub currency: String,
    pub gpu_hour: String,
    pub minimum_charge: Option<String>,
    pub policy_digest: String,
    pub policy_warnings: Vec<String>,
    pub payments_adapter: String,
    pub payments_simulated: bool,
    pub backends: Vec<BackendStatus>,
    pub devices: usize,
    pub trusted_identities: usize,
    pub open_leases: Vec<(String, usize)>,
    pub daemon: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct InitReport {
    pub created: Vec<String>,
    pub kept: Vec<String>,
    pub simulated: bool,
}

fn load_yaml<T: serde::de::DeserializeOwned>(path: &Path) -> Result<T> {
    let text = std::fs::read_to_string(path)?;
    serde_yaml_ng::from_str(&text).map_err(|e| BrokerError::Config {
        path: path.to_path_buf(),
        detail: e.to_string(),
    })
}

fn make_payments(s: &PaymentSettings) -> Box<dyn PaymentAdapter> {
    match s.adapter {
        PaymentAdapterKind::None => Box::new(NoPayments),
        PaymentAdapterKind::Mock => Box::new(MockPayments {
            outcome: s.mock_outcome,
        }),
    }
}

fn facts_for(request: &ComputeRequest) -> Result<RequestFacts> {
    Ok(RequestFacts {
        resource: request.resource,
        quantity: request.quantity,
        duration: request.duration.get(),
        purpose: request.purpose.clone(),
        max_budget: request
            .max_budget
            .as_ref()
            .map(|b| b.to_money())
            .transpose()
            .map_err(|e| BrokerError::InvalidInput(e.to_string()))?,
    })
}

fn environment(db: &Db<'_>, now: Timestamp, devices: Vec<DeviceState>) -> Result<Environment> {
    let holding = db.list_leases(&["authorized", "active"], u32::MAX)?;
    Ok(Environment {
        devices,
        allocated_devices: holding.iter().flat_map(|r| r.devices.clone()).collect(),
        active_leases: holding.len() as u32,
        now,
        time_zone: jiff::tz::TimeZone::system(),
    })
}

fn event(
    db: &Db<'_>,
    at: Timestamp,
    kind: &str,
    r: &LeaseRecord,
    data: serde_json::Value,
) -> Result<()> {
    db.append_event(at, kind, Some(&r.id), Some(&r.request.id), &data)?;
    Ok(())
}

fn save(db: &Db<'_>, r: &LeaseRecord, expected: LeaseState) -> Result<()> {
    db.update_lease(&r.to_row(), expected.as_str())?;
    Ok(())
}

fn load(db: &Db<'_>, id: &str) -> Result<LeaseRecord> {
    let row = db
        .get_lease(id)?
        .ok_or_else(|| BrokerError::NotFound(id.to_string()))?;
    Ok(LeaseRecord::from_row(&row)?)
}

fn make_offer(
    record: &LeaseRecord,
    terms: PriceTerms,
    policy: &ValidatedPolicy,
    provider_id: &str,
    now: Timestamp,
) -> Offer {
    let mut conditions = vec![
        "Billing basis: reserved wall-clock time from activation to completion or revocation, capped at the authorised duration.".to_string(),
        "Whole devices are reserved exclusively; utilisation is observed, not enforced.".to_string(),
        "The owner may revoke the lease; only elapsed time is then billed.".to_string(),
        "SIMULATION: no workload is executed and no money moves in this version.".to_string(),
    ];
    if let Some(min) = terms.minimum_charge {
        conditions.insert(
            1,
            format!("Minimum charge {min} applies to completed paid leases."),
        );
    }
    Offer {
        version: PROTOCOL_VERSION,
        id: ids::new_id("qt"),
        request_id: record.request.id.clone(),
        provider_id: provider_id.to_string(),
        resource: ResourceDescription {
            kind: record.request.resource,
            quantity: record.request.quantity,
            allocation: "exclusive_whole_device".into(),
        },
        terms,
        expires_at: ctime::add(now, policy.policy.quotes.ttl.get()),
        conditions,
        policy_version: policy.policy.version,
        policy_digest: policy.digest.clone(),
        signature: None,
        simulated: true,
    }
}

fn cancel_payment(
    db: &Db<'_>,
    payments: &dyn PaymentAdapter,
    record: &mut LeaseRecord,
    now: Timestamp,
) -> Result<()> {
    if let Some(p) = record.payment.as_mut().filter(|p| p.status == "authorized") {
        payments
            .cancel(&format!("{}:cancel", record.id), &p.authorization)
            .map_err(BrokerError::Payment)?;
        p.status = "cancelled".into();
        let auth = p.authorization.id.clone();
        event(
            db,
            now,
            "payment_cancelled",
            record,
            json!({"authorization_id": auth}),
        )?;
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn finish(
    db: &Db<'_>,
    payments: &dyn PaymentAdapter,
    provider_id: &str,
    record: &mut LeaseRecord,
    end: EndReason,
    elapsed: Duration,
    source: ElapsedSource,
    ended_at: Timestamp,
    note: &str,
) -> Result<()> {
    let expected = record.state;
    let offer = record
        .offer
        .clone()
        .ok_or_else(|| BrokerError::InvalidInput("lease has no offer".into()))?;
    let bill = metering::bill(&offer.terms, elapsed, end)
        .map_err(|e| BrokerError::InvalidInput(e.to_string()))?;
    let mut summary = None;
    if let Some(p) = record.payment.as_mut() {
        let cap = payments
            .capture(
                &format!("{}:capture", record.id),
                &p.authorization,
                bill.amount,
            )
            .map_err(BrokerError::Payment)?;
        p.capture = Some(cap.clone());
        p.status = "captured".into();
        summary = Some(PaymentSummary {
            adapter: p.adapter.clone(),
            simulated: p.simulated,
            authorization_id: Some(p.authorization.id.clone()),
            capture_id: Some(cap.id.clone()),
            status: "captured".into(),
        });
        event(
            db,
            ended_at,
            "payment_captured",
            record,
            json!({"capture_id": cap.id, "amount": cap.amount, "simulated": cap.simulated}),
        )?;
    }
    let receipt = Receipt {
        version: PROTOCOL_VERSION,
        id: ids::new_id("rc"),
        lease_id: record.id.clone(),
        request_id: record.request.id.clone(),
        offer_id: offer.id.clone(),
        requester_id: record.identity.requester_id.clone(),
        provider_id: provider_id.to_string(),
        ended_by: end,
        elapsed_source: source,
        bill: bill.clone(),
        payment: summary,
        issued_at: ended_at,
        simulated: true,
    };
    record.receipt = Some(receipt.clone());
    record.ended_at = Some(ended_at);
    let (to, kind) = match end {
        EndReason::Completed => (LeaseState::Completed, "lease_completed"),
        EndReason::RevokedByOwner => (LeaseState::Revoked, "lease_revoked"),
    };
    record.transition(to, ended_at, note)?;
    save(db, record, expected)?;
    event(
        db,
        ended_at,
        kind,
        record,
        json!({"billed_ms": bill.billed_ms, "elapsed_source": source, "amount": bill.amount, "note": note}),
    )?;
    event(
        db,
        ended_at,
        "receipt_issued",
        record,
        json!({"receipt_id": receipt.id, "amount": bill.amount}),
    )?;
    Ok(())
}

impl Broker {
    // ----- lifecycle -------------------------------------------------------

    /// Create config, policy, trust store and database. Never overwrites
    /// existing files unless `force` is set.
    pub fn init(paths: &Paths, simulate: bool, force: bool) -> Result<InitReport> {
        paths.ensure_dirs()?;
        let provider_id = ids::new_id("prov");
        let files = [
            (paths.policy_file(), DEFAULT_POLICY_YAML.to_string()),
            (
                paths.settings_file(),
                Settings::template(&provider_id, simulate),
            ),
            (paths.identities_file(), trust::TEMPLATE.to_string()),
        ];
        let mut report = InitReport {
            created: vec![],
            kept: vec![],
            simulated: simulate,
        };
        for (file, contents) in files {
            if file.exists() && !force {
                report.kept.push(file.display().to_string());
            } else {
                paths::write_private(&file, &contents)?;
                report.created.push(file.display().to_string());
            }
        }
        let db_path = paths.database_file();
        let store = Store::open(&db_path)?;
        paths::restrict_file(&db_path)?;
        store.db().append_event(
            Timestamp::now(),
            "initialized",
            None,
            None,
            &json!({"simulated": simulate, "created": report.created.len(), "kept": report.kept.len()}),
        )?;
        Ok(report)
    }

    pub fn open(paths: Paths) -> Result<Broker> {
        Broker::open_with_clock(paths, Arc::new(SystemClock))
    }

    pub fn open_with_clock(paths: Paths, clock: Arc<dyn Clock>) -> Result<Broker> {
        if !paths.is_initialized() {
            return Err(BrokerError::NotInitialized(paths.config_dir.clone()));
        }
        let policy_path = paths.policy_file();
        let text = std::fs::read_to_string(&policy_path)?;
        let policy = Policy::from_yaml(&text).map_err(|source| BrokerError::Policy {
            path: policy_path,
            source,
        })?;
        let settings: Settings = load_yaml(&paths.settings_file())?;
        let trust: TrustStore = if paths.identities_file().exists() {
            load_yaml(&paths.identities_file())?
        } else {
            TrustStore::default()
        };
        if trust.version != 1 {
            return Err(BrokerError::Config {
                path: paths.identities_file(),
                detail: format!("unsupported version {}", trust.version),
            });
        }
        let db_path = paths.database_file();
        let store = Store::open(&db_path)?;
        paths::restrict_file(&db_path)?;
        let hardware = Hardware::open(settings.hardware.backend, &settings.hardware.mock);
        let payments = make_payments(&settings.payments);
        Ok(Broker {
            paths,
            policy,
            settings,
            trust,
            store,
            hardware,
            payments,
            clock,
        })
    }

    pub fn paths(&self) -> &Paths {
        &self.paths
    }
    pub fn policy(&self) -> &ValidatedPolicy {
        &self.policy
    }
    pub fn settings(&self) -> &Settings {
        &self.settings
    }
    pub fn trust(&self) -> &TrustStore {
        &self.trust
    }
    pub fn hardware(&self) -> &Hardware {
        &self.hardware
    }
    pub fn payments_adapter(&self) -> &dyn PaymentAdapter {
        self.payments.as_ref()
    }
    pub fn now(&self) -> Timestamp {
        self.clock.now()
    }

    // ----- hardware --------------------------------------------------------

    pub fn devices(&self) -> (Vec<DeviceReport>, Vec<String>) {
        let (devices, warnings) = self.hardware.devices();
        let reports = devices
            .into_iter()
            .map(|d| match self.hardware.telemetry(&d) {
                Ok(t) => DeviceReport {
                    device: d,
                    telemetry: Some(t),
                    error: None,
                },
                Err(e) => DeviceReport {
                    device: d,
                    telemetry: None,
                    error: Some(e.to_string()),
                },
            })
            .collect();
        (reports, warnings)
    }

    fn device_states(&self) -> Vec<DeviceState> {
        let (reports, _) = self.devices();
        reports
            .into_iter()
            .filter(|r| r.device.kind == ResourceKind::Gpu)
            .map(|r| match r.telemetry {
                Some(t) => DeviceState {
                    device_id: r.device.id,
                    utilization_percent: t.utilization_percent,
                    temperature_celsius: t.temperature_celsius,
                },
                None => DeviceState {
                    device_id: r.device.id,
                    utilization_percent: compute_toll_hardware::Metric::unavailable(
                        compute_toll_hardware::Unavailable::DriverError,
                    ),
                    temperature_celsius: compute_toll_hardware::Metric::unavailable(
                        compute_toll_hardware::Unavailable::DriverError,
                    ),
                },
            })
            .collect()
    }

    // ----- requests and leases --------------------------------------------

    /// Build a request on behalf of a local simulated requester.
    pub fn new_request(
        &self,
        requester: RequesterId,
        claimed_category: Option<String>,
        quantity: u32,
        duration: Duration,
    ) -> ComputeRequest {
        ComputeRequest::new(
            RequesterClaim {
                id: requester,
                claimed_category,
            },
            ResourceKind::Gpu,
            quantity,
            duration,
            self.now(),
        )
    }

    /// Submit a request: validate, check replay/idempotency, verify identity,
    /// evaluate policy, and quote if appropriate.
    pub fn submit(&mut self, request: ComputeRequest) -> Result<Submission> {
        self.sweep()?;
        let now = self.now();
        if let Err(e) = request.validate(now) {
            self.store.db().append_event(
                now,
                "request_rejected",
                None,
                ids::is_valid_id(&request.id).then_some(request.id.as_str()),
                &json!({"reason": "INVALID_REQUEST", "detail": e.to_string()}),
            )?;
            return Err(BrokerError::Request(e));
        }
        let hash = request.canonical_hash();
        let facts = facts_for(&request)?;
        let identity = self.trust.resolve(&request.requester);
        let states = self.device_states();
        let policy = &self.policy;
        let provider_id = self.settings.provider_id.as_str();

        self.store.transaction(|db| -> Result<Result<Submission>> {
            if let Some(row) = db.get_lease_by_request_id(&request.id)? {
                if row.request_hash == hash {
                    return Ok(Ok(Submission { record: LeaseRecord::from_row(&row)?, idempotent_replay: true }));
                }
                db.append_event(now, "request_rejected", None, Some(&request.id), &json!({"reason": "CONFLICT"}))?;
                return Ok(Err(BrokerError::Conflict(request.id.clone())));
            }
            if db.nonce_used(&request.nonce)? {
                db.append_event(now, "request_rejected", None, Some(&request.id), &json!({"reason": "REPLAY"}))?;
                return Ok(Err(BrokerError::Replay));
            }
            let env = environment(db, now, states)?;
            let decision = evaluate(&policy.policy, &facts, &identity, &env);
            let mut record = LeaseRecord {
                id: ids::new_id("ls"),
                state: LeaseState::Requested,
                request: request.clone(),
                request_hash: hash.clone(),
                identity: identity.clone(),
                decision: decision.clone(),
                policy_version: policy.policy.version,
                policy_digest: policy.digest.clone(),
                offer: None,
                devices: Vec::new(),
                payment: None,
                approved_at: None,
                authorized_at: None,
                activated_at: None,
                ended_at: None,
                receipt: None,
                failure: None,
                history: vec![TransitionEntry { from: None, to: LeaseState::Requested, at: now, note: "request received".into() }],
                created_at: now,
                updated_at: now,
                simulated: true,
            };
            let note = decision.reasons.first().map(|r| r.detail.clone()).unwrap_or_default();
            match decision.outcome {
                Outcome::Deny => record.transition(LeaseState::Denied, now, note)?,
                Outcome::ApprovalRequired => record.transition(LeaseState::AwaitingApproval, now, note)?,
                Outcome::Allow | Outcome::PaymentRequired => {
                    let terms = decision.terms.clone().ok_or_else(|| BrokerError::InvalidInput("missing terms".into()))?;
                    record.offer = Some(make_offer(&record, terms, policy, provider_id, now));
                    record.transition(LeaseState::Quoted, now, note)?;
                }
            }
            match db.insert_lease(&record.to_row()) {
                Ok(()) => {}
                Err(StoreError::Duplicate("nonce")) => return Ok(Err(BrokerError::Replay)),
                Err(StoreError::Duplicate(_)) => return Ok(Err(BrokerError::Conflict(request.id.clone()))),
                Err(e) => return Err(e.into()),
            }
            event(db, now, "request_received", &record, json!({
                "requester_id": identity.requester_id,
                "verification": identity.verification,
                "verified_category": identity.verified_category(),
                "claimed_category": identity.claimed_category,
                "resource": request.resource,
                "quantity": request.quantity,
                "duration": request.duration,
                "purpose": request.purpose,
            }))?;
            event(db, now, "policy_decision", &record, json!({
                "outcome": decision.outcome,
                "reasons": decision.reasons,
                "matched_rule": decision.matched_rule,
                "policy_version": policy.policy.version,
                "policy_digest": policy.digest,
            }))?;
            if let Some(o) = &record.offer {
                event(db, now, "quote_issued", &record, json!({"offer_id": o.id, "max_charge": o.terms.max_charge, "expires_at": o.expires_at}))?;
            }
            Ok(Ok(Submission { record, idempotent_replay: false }))
        })?
    }

    pub fn approve(&mut self, lease_id: &str) -> Result<LeaseRecord> {
        self.sweep()?;
        let now = self.now();
        let policy = &self.policy;
        let provider_id = self.settings.provider_id.as_str();
        self.store.transaction(|db| {
            let mut r = load(db, lease_id)?;
            if r.state != LeaseState::AwaitingApproval {
                return Err(BrokerError::InvalidState { lease: r.id, state: r.state, action: "approve" });
            }
            let terms = r.decision.terms.clone().ok_or_else(|| BrokerError::InvalidInput("missing terms".into()))?;
            let offer = make_offer(&r, terms, policy, provider_id, now);
            r.offer = Some(offer.clone());
            r.approved_at = Some(now);
            r.transition(LeaseState::Quoted, now, "approved by owner")?;
            save(db, &r, LeaseState::AwaitingApproval)?;
            event(db, now, "approval_granted", &r, json!({}))?;
            event(db, now, "quote_issued", &r, json!({"offer_id": offer.id, "max_charge": offer.terms.max_charge, "expires_at": offer.expires_at}))?;
            Ok(r)
        })
    }

    pub fn reject(&mut self, lease_id: &str) -> Result<LeaseRecord> {
        self.sweep()?;
        let now = self.now();
        self.store.transaction(|db| {
            let mut r = load(db, lease_id)?;
            if r.state != LeaseState::AwaitingApproval {
                return Err(BrokerError::InvalidState {
                    lease: r.id,
                    state: r.state,
                    action: "reject",
                });
            }
            r.transition(LeaseState::Denied, now, "rejected by owner")?;
            save(db, &r, LeaseState::AwaitingApproval)?;
            event(db, now, "approval_rejected", &r, json!({}))?;
            Ok(r)
        })
    }

    /// Explicit acceptance of a quote. Re-checks current policy gates and
    /// capacity, authorises payment if required, and reserves devices.
    pub fn accept(&mut self, lease_id: &str) -> Result<LeaseRecord> {
        self.sweep()?;
        let now = self.now();
        let states = self.device_states();
        let policy = &self.policy;
        let trust = &self.trust;
        let payments = self.payments.as_ref();

        self.store.transaction(|db| -> Result<Result<LeaseRecord>> {
            let mut r = load(db, lease_id)?;
            match r.state {
                LeaseState::Quoted => {}
                LeaseState::Expired if r.offer.is_some() => {
                    let at = r.offer.as_ref().map(|o| o.expires_at).unwrap_or(now);
                    return Ok(Err(BrokerError::QuoteExpired { lease: r.id, at }));
                }
                s => return Ok(Err(BrokerError::InvalidState { lease: r.id, state: s, action: "accept" })),
            }
            let offer = r.offer.clone().ok_or_else(|| BrokerError::InvalidInput("lease has no offer".into()))?;
            if offer.expires_at <= now {
                return Ok(Err(BrokerError::QuoteExpired { lease: r.id, at: offer.expires_at }));
            }
            let paid = !offer.terms.is_free();
            if paid && payments.name() == "none" {
                return Ok(Err(BrokerError::Payment(PaymentError::Disabled)));
            }
            // Current policy still gates sharing, identity, capacity and
            // hardware. The quoted price is honoured until the quote expires.
            let identity = trust.resolve(&r.request.requester);
            let env = environment(db, now, states)?;
            let recheck = evaluate(&policy.policy, &facts_for(&r.request)?, &identity, &env);
            if recheck.outcome == Outcome::Deny {
                let detail = recheck.reasons.first().map(|x| x.detail.clone()).unwrap_or_default();
                event(db, now, "acceptance_refused", &r, json!({"reasons": recheck.reasons}))?;
                return Ok(Err(BrokerError::Capacity(detail)));
            }
            event(db, now, "quote_accepted", &r, json!({"offer_id": offer.id}))?;
            if paid {
                r.transition(LeaseState::AwaitingPayment, now, "awaiting payment authorisation")?;
                match payments.authorize(&format!("{}:authorize", r.id), offer.terms.max_charge) {
                    Ok(auth) => {
                        event(db, now, "payment_authorized", &r, json!({
                            "authorization_id": auth.id, "amount": auth.amount, "adapter": auth.adapter, "simulated": auth.simulated,
                        }))?;
                        r.payment = Some(PaymentRecord {
                            adapter: auth.adapter.clone(),
                            simulated: auth.simulated,
                            authorization: auth,
                            capture: None,
                            status: "authorized".into(),
                        });
                    }
                    Err(e) => {
                        r.failure = Some(e.to_string());
                        r.transition(LeaseState::Failed, now, e.to_string())?;
                        save(db, &r, LeaseState::Quoted)?;
                        event(db, now, "payment_declined", &r, json!({"detail": e.to_string()}))?;
                        return Ok(Err(BrokerError::Payment(e)));
                    }
                }
            }
            r.authorized_at = Some(now);
            r.transition(LeaseState::Authorized, now, "authorised; capacity reserved")?;
            r.devices = recheck.candidate_devices;
            save(db, &r, LeaseState::Quoted)?;
            event(db, now, "lease_authorized", &r, json!({"devices": r.devices}))?;
            Ok(Ok(r))
        })?
    }

    /// Mark an authorised lease active and start metering. No workload is
    /// executed in this version.
    pub fn start(&mut self, lease_id: &str) -> Result<LeaseRecord> {
        self.sweep()?;
        let now = self.now();
        self.store.transaction(|db| {
            let mut r = load(db, lease_id)?;
            if r.state != LeaseState::Authorized {
                return Err(BrokerError::InvalidState {
                    lease: r.id,
                    state: r.state,
                    action: "start",
                });
            }
            r.activated_at = Some(now);
            r.transition(
                LeaseState::Active,
                now,
                "activated (simulated; nothing executed)",
            )?;
            save(db, &r, LeaseState::Authorized)?;
            event(db, now, "lease_activated", &r, json!({"simulated": true}))?;
            Ok(r)
        })
    }

    fn elapsed_for(
        r: &LeaseRecord,
        now: Timestamp,
        simulated: Option<Duration>,
    ) -> (Duration, ElapsedSource) {
        match simulated {
            Some(d) => (d, ElapsedSource::Simulated),
            None => (
                ctime::elapsed(r.activated_at.unwrap_or(now), now),
                ElapsedSource::WallClock,
            ),
        }
    }

    /// Complete an active lease, bill reserved time, capture payment and
    /// issue a receipt. `simulated_elapsed` overrides measured time.
    pub fn complete(
        &mut self,
        lease_id: &str,
        simulated_elapsed: Option<Duration>,
    ) -> Result<LeaseRecord> {
        self.sweep()?;
        let now = self.now();
        let payments = self.payments.as_ref();
        let provider_id = self.settings.provider_id.as_str();
        self.store.transaction(|db| {
            let mut r = load(db, lease_id)?;
            if r.state != LeaseState::Active {
                return Err(BrokerError::InvalidState {
                    lease: r.id,
                    state: r.state,
                    action: "complete",
                });
            }
            let (elapsed, source) = Self::elapsed_for(&r, now, simulated_elapsed);
            finish(
                db,
                payments,
                provider_id,
                &mut r,
                EndReason::Completed,
                elapsed,
                source,
                now,
                "completed",
            )?;
            Ok(r)
        })
    }

    /// Owner revocation. Active leases are billed for elapsed time only (no
    /// minimum); earlier states release any payment hold. Revocation changes
    /// the lease record; it does not terminate OS processes.
    pub fn revoke(
        &mut self,
        lease_id: &str,
        reason: Option<&str>,
        simulated_elapsed: Option<Duration>,
    ) -> Result<LeaseRecord> {
        self.sweep()?;
        let now = self.now();
        let payments = self.payments.as_ref();
        let provider_id = self.settings.provider_id.as_str();
        let note = format!(
            "revoked by owner{}",
            reason.map(|x| format!(": {x}")).unwrap_or_default()
        );
        self.store.transaction(|db| {
            let mut r = load(db, lease_id)?;
            match r.state {
                LeaseState::Active => {
                    let (elapsed, source) = Self::elapsed_for(&r, now, simulated_elapsed);
                    finish(
                        db,
                        payments,
                        provider_id,
                        &mut r,
                        EndReason::RevokedByOwner,
                        elapsed,
                        source,
                        now,
                        &note,
                    )?;
                }
                s @ (LeaseState::AwaitingApproval
                | LeaseState::Quoted
                | LeaseState::AwaitingPayment
                | LeaseState::Authorized) => {
                    cancel_payment(db, payments, &mut r, now)?;
                    r.ended_at = Some(now);
                    r.transition(LeaseState::Revoked, now, note.clone())?;
                    save(db, &r, s)?;
                    event(db, now, "lease_revoked", &r, json!({"note": note}))?;
                }
                s => {
                    return Err(BrokerError::InvalidState {
                        lease: r.id,
                        state: s,
                        action: "revoke",
                    });
                }
            }
            Ok(r)
        })
    }

    /// Expire stale quotes/approvals/authorisations and complete leases whose
    /// reserved time has run out. Called before every operation.
    pub fn sweep(&mut self) -> Result<usize> {
        let now = self.now();
        let start_window = self.policy.policy.quotes.ttl.get();
        let payments = self.payments.as_ref();
        let provider_id = self.settings.provider_id.as_str();
        self.store.transaction(|db| {
            let mut changed = 0;
            for row in db.list_leases(&OPEN_STATES, u32::MAX)? {
                let mut r = LeaseRecord::from_row(&row)?;
                let state = r.state;
                let quote_expired = r.offer.as_ref().is_some_and(|o| o.expires_at <= now);
                let expire_note = match state {
                    LeaseState::Quoted | LeaseState::AwaitingPayment if quote_expired => {
                        Some("quote expired")
                    }
                    LeaseState::AwaitingApproval
                        if ctime::add(r.created_at, APPROVAL_TTL) <= now =>
                    {
                        Some("approval window expired")
                    }
                    LeaseState::Authorized
                        if r.authorized_at
                            .is_some_and(|a| ctime::add(a, start_window) <= now) =>
                    {
                        Some("not started within the start window")
                    }
                    _ => None,
                };
                if let Some(note) = expire_note {
                    cancel_payment(db, payments, &mut r, now)?;
                    r.transition(LeaseState::Expired, now, note)?;
                    save(db, &r, state)?;
                    event(db, now, "lease_expired", &r, json!({"note": note}))?;
                    changed += 1;
                    continue;
                }
                if state == LeaseState::Active {
                    let dur = r.request.duration.get();
                    if let Some(end) = r
                        .activated_at
                        .map(|a| ctime::add(a, dur))
                        .filter(|end| *end <= now)
                    {
                        finish(
                            db,
                            payments,
                            provider_id,
                            &mut r,
                            EndReason::Completed,
                            dur,
                            ElapsedSource::FullReservation,
                            end,
                            "reserved time elapsed",
                        )?;
                        changed += 1;
                    }
                }
            }
            Ok(changed)
        })
    }

    pub fn lease(&mut self, id: &str) -> Result<LeaseRecord> {
        self.sweep()?;
        load(&self.store.db(), id)
    }

    pub fn leases(&mut self, state: Option<LeaseState>, limit: u32) -> Result<Vec<LeaseRecord>> {
        self.sweep()?;
        let states: Vec<&str> = state.map(|s| vec![s.as_str()]).unwrap_or_default();
        self.store
            .db()
            .list_leases(&states, limit)?
            .iter()
            .map(|r| LeaseRecord::from_row(r).map_err(BrokerError::from))
            .collect()
    }

    // ----- quotes ----------------------------------------------------------

    /// Price preview without creating a request. With a requester, runs the
    /// full policy evaluation (read-only).
    pub fn preview_quote(
        &mut self,
        requester: Option<RequesterId>,
        quantity: u32,
        duration: Duration,
    ) -> Result<QuotePreview> {
        let p = &self.policy.policy;
        let list_price = metering::quote(
            p.pricing.gpu_hour,
            p.pricing.currency,
            quantity,
            duration,
            p.pricing.minimum_charge_money(),
        )
        .map_err(|e| BrokerError::InvalidInput(e.to_string()))?;
        let mut preview = QuotePreview {
            list_price,
            monetization_enabled: p.pricing.enabled,
            sharing_enabled: p.sharing.enabled,
            requester: None,
            decision: None,
        };
        if let Some(id) = requester {
            self.sweep()?;
            let identity = self.trust.resolve(&RequesterClaim {
                id,
                claimed_category: None,
            });
            let facts = RequestFacts {
                resource: ResourceKind::Gpu,
                quantity,
                duration,
                purpose: None,
                max_budget: None,
            };
            let env = environment(&self.store.db(), self.now(), self.device_states())?;
            preview.decision = Some(evaluate(&self.policy.policy, &facts, &identity, &env));
            preview.requester = Some(identity);
        }
        Ok(preview)
    }

    // ----- policy & identities --------------------------------------------

    /// Edit the policy by path; writes only if the result validates.
    pub fn set_policy(&mut self, path: &str, value: &str) -> Result<ValidatedPolicy> {
        let file = self.paths.policy_file();
        let text = std::fs::read_to_string(&file)?;
        let (yaml, validated) =
            compute_toll_policy::edit::set_path(&text, path, value).map_err(|source| {
                BrokerError::Policy {
                    path: file.clone(),
                    source,
                }
            })?;
        let header = "# Compute Toll policy (edited with `compute-toll policy set`; comments are not preserved).\n";
        paths::write_private(&file, &format!("{header}{yaml}"))?;
        let now = self.now();
        self.store.db().append_event(now, "policy_changed", None, None, &json!({
            "path": path, "value": value, "old_digest": self.policy.digest, "new_digest": validated.digest,
        }))?;
        self.policy = validated.clone();
        Ok(validated)
    }

    pub fn add_identity(
        &mut self,
        id: RequesterId,
        category: Category,
        note: Option<String>,
    ) -> Result<()> {
        self.trust.identities.retain(|t| t.id != id);
        self.trust.identities.push(TrustedIdentity {
            id: id.clone(),
            category: category.clone(),
            note,
        });
        paths::write_private(&self.paths.identities_file(), &self.trust.to_yaml())?;
        let now = self.now();
        self.store.db().append_event(
            now,
            "identity_trusted",
            None,
            None,
            &json!({"requester_id": id, "category": category}),
        )?;
        Ok(())
    }

    pub fn remove_identity(&mut self, id: &RequesterId) -> Result<bool> {
        let before = self.trust.identities.len();
        self.trust.identities.retain(|t| &t.id != id);
        if self.trust.identities.len() == before {
            return Ok(false);
        }
        paths::write_private(&self.paths.identities_file(), &self.trust.to_yaml())?;
        let now = self.now();
        self.store.db().append_event(
            now,
            "identity_untrusted",
            None,
            None,
            &json!({"requester_id": id}),
        )?;
        Ok(true)
    }

    // ----- audit & status --------------------------------------------------

    pub fn audit_events(&self, filter: &EventFilter) -> Result<Vec<AuditEvent>> {
        Ok(self.store.db().list_events(filter)?)
    }

    pub fn verify_audit(&self) -> Result<ChainReport> {
        Ok(self.store.db().verify_chain()?)
    }

    pub fn prune(&mut self) -> Result<(u64, u64)> {
        let retention = Duration::from_secs(u64::from(self.settings.audit.retention_days) * 86_400);
        let now = self.now();
        let (events, leases) = self
            .store
            .transaction(|db| db.prune(now, retention, &TERMINAL_STATES))?;
        self.store.db().append_event(
            now,
            "audit_pruned",
            None,
            None,
            &json!({"events": events, "leases": leases}),
        )?;
        Ok((events, leases))
    }

    pub fn status(&mut self) -> Result<StatusReport> {
        self.sweep()?;
        let p = &self.policy.policy;
        let mut open_leases = Vec::new();
        for s in OPEN_STATES {
            let n = self.store.db().list_leases(&[s], u32::MAX)?.len();
            if n > 0 {
                open_leases.push((s.to_string(), n));
            }
        }
        Ok(StatusReport {
            config_dir: self.paths.config_dir.display().to_string(),
            data_dir: self.paths.data_dir.display().to_string(),
            sharing_enabled: p.sharing.enabled,
            monetization_enabled: p.pricing.enabled,
            currency: p.pricing.currency.to_string(),
            gpu_hour: p.pricing.gpu_hour.to_string(),
            minimum_charge: p.pricing.minimum_charge.map(|m| m.to_string()),
            policy_digest: self.policy.digest.clone(),
            policy_warnings: self.policy.warnings.clone(),
            payments_adapter: self.payments.name().to_string(),
            payments_simulated: self.payments.is_simulated(),
            backends: self.hardware.statuses().to_vec(),
            devices: self.hardware.devices().0.len(),
            trusted_identities: self.trust.identities.len(),
            open_leases,
            daemon: "not implemented in v0.1 (the CLI talks to the local database directly)",
        })
    }
}
