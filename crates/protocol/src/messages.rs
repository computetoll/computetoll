//! Protocol messages (version 1).
//!
//! Flow: discovery → request → identity verification → policy → quote (offer)
//! → explicit acceptance → payment authorisation if required → lease →
//! metering → completion/revocation → receipt.
//!
//! Messages are transport-independent JSON. HTTP 402 may be used as one
//! representation of `PAYMENT_REQUIRED`, but it is not a payment protocol.

use compute_toll_core::clock::{SignedDuration, Timestamp};
use compute_toll_core::{Amount, Currency, HumanDuration, Money, RequesterId, ResourceKind, ids};
use compute_toll_metering::{Bill, PriceTerms};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const PROTOCOL_VERSION: u32 = 1;
/// Requests may not claim to be valid for longer than this.
pub const MAX_REQUEST_LIFETIME_SECS: i64 = 3600;
pub const MAX_PURPOSE_LEN: usize = 200;
pub const MAX_QUANTITY: u32 = 64;
pub const MAX_DURATION_SECS: u64 = 30 * 24 * 3600;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RequesterClaim {
    pub id: RequesterId,
    /// Self-asserted category. Recorded, never trusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_category: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Budget {
    pub amount: Amount,
    pub currency: Currency,
}

impl Budget {
    pub fn to_money(&self) -> Result<Money, compute_toll_core::MoneyError> {
        Money::from_amount(self.amount, self.currency)
    }
}

/// A cooperative request for compute.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ComputeRequest {
    pub version: u32,
    pub id: String,
    pub requester: RequesterClaim,
    pub resource: ResourceKind,
    pub quantity: u32,
    pub duration: HumanDuration,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub purpose: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_budget: Option<Budget>,
    /// Unique per request; reused nonces are rejected as replays.
    pub nonce: String,
    pub expires_at: Timestamp,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RequestError {
    #[error("unsupported protocol version {0}; expected {PROTOCOL_VERSION}")]
    UnsupportedVersion(u32),
    #[error("invalid `{field}`: {detail}")]
    InvalidField { field: &'static str, detail: String },
    #[error("request expired at {0}")]
    Expired(Timestamp),
    #[error("request expiry is more than {MAX_REQUEST_LIFETIME_SECS}s in the future")]
    ExpiryTooFar,
}

fn invalid(field: &'static str, detail: impl Into<String>) -> RequestError {
    RequestError::InvalidField {
        field,
        detail: detail.into(),
    }
}

impl ComputeRequest {
    /// Build a request with a fresh id and nonce.
    pub fn new(
        requester: RequesterClaim,
        resource: ResourceKind,
        quantity: u32,
        duration: std::time::Duration,
        now: Timestamp,
    ) -> Self {
        ComputeRequest {
            version: PROTOCOL_VERSION,
            id: ids::new_id("req"),
            requester,
            resource,
            quantity,
            duration: HumanDuration(duration),
            purpose: None,
            max_budget: None,
            nonce: ids::new_nonce(),
            expires_at: compute_toll_core::clock::add(now, std::time::Duration::from_secs(300)),
        }
    }

    pub fn validate(&self, now: Timestamp) -> Result<(), RequestError> {
        if self.version != PROTOCOL_VERSION {
            return Err(RequestError::UnsupportedVersion(self.version));
        }
        if !ids::is_valid_id(&self.id) {
            return Err(invalid("id", "use 1-128 characters from [A-Za-z0-9_-]"));
        }
        if !(16..=128).contains(&self.nonce.len()) || !ids::is_valid_id(&self.nonce) {
            return Err(invalid("nonce", "use 16-128 characters from [A-Za-z0-9_-]"));
        }
        if self.quantity == 0 || self.quantity > MAX_QUANTITY {
            return Err(invalid("quantity", format!("must be 1-{MAX_QUANTITY}")));
        }
        let secs = self.duration.get().as_secs();
        if secs == 0 || secs > MAX_DURATION_SECS {
            return Err(invalid("duration", "must be between 1s and 30d"));
        }
        if let Some(p) = &self.purpose {
            if p.len() > MAX_PURPOSE_LEN || p.chars().any(char::is_control) {
                return Err(invalid(
                    "purpose",
                    format!("at most {MAX_PURPOSE_LEN} printable characters"),
                ));
            }
        }
        if let Some(b) = &self.max_budget {
            b.to_money()
                .map_err(|e| invalid("max_budget", e.to_string()))?;
        }
        if self.expires_at <= now {
            return Err(RequestError::Expired(self.expires_at));
        }
        if self.expires_at
            > now
                .saturating_add(SignedDuration::from_secs(MAX_REQUEST_LIFETIME_SECS))
                .unwrap_or(Timestamp::MAX)
        {
            return Err(RequestError::ExpiryTooFar);
        }
        Ok(())
    }

    /// SHA-256 of the canonical JSON encoding; used for idempotency checks.
    pub fn canonical_hash(&self) -> String {
        let json = serde_json::to_vec(self).unwrap_or_default();
        hex::encode(Sha256::digest(json))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceDescription {
    pub kind: ResourceKind,
    pub quantity: u32,
    /// Whole devices are reserved exclusively for the lease duration.
    pub allocation: String,
}

/// A quote. Unsigned in v0.1 (`signature` is always `None`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub version: u32,
    pub id: String,
    pub request_id: String,
    pub provider_id: String,
    pub resource: ResourceDescription,
    pub terms: PriceTerms,
    pub expires_at: Timestamp,
    pub conditions: Vec<String>,
    pub policy_version: u32,
    pub policy_digest: String,
    pub signature: Option<String>,
    /// True while the lease is simulated and no workload executes.
    pub simulated: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElapsedSource {
    /// Supplied by the operator for a simulation.
    Simulated,
    /// Difference between UTC timestamps across CLI invocations.
    WallClock,
    /// Measured by a monotonic clock in a long-lived process.
    Monotonic,
    /// The lease ran to its full reserved duration.
    FullReservation,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PaymentSummary {
    pub adapter: String,
    pub simulated: bool,
    pub authorization_id: Option<String>,
    pub capture_id: Option<String>,
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub version: u32,
    pub id: String,
    pub lease_id: String,
    pub request_id: String,
    pub offer_id: String,
    pub requester_id: RequesterId,
    pub provider_id: String,
    pub ended_by: compute_toll_metering::EndReason,
    pub elapsed_source: ElapsedSource,
    pub bill: Bill,
    pub payment: Option<PaymentSummary>,
    pub issued_at: Timestamp,
    pub simulated: bool,
}
