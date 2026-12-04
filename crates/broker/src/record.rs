//! The persisted lease record: one record per request, covering the whole
//! lifecycle from `requested` to a terminal state.

use compute_toll_audit::LeaseRow;
use compute_toll_core::ResolvedIdentity;
use compute_toll_core::Timestamp;
use compute_toll_payments::{Authorization, Capture};
use compute_toll_policy::Decision;
use compute_toll_protocol::{ComputeRequest, LeaseState, Offer, Receipt, TransitionError};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TransitionEntry {
    pub from: Option<LeaseState>,
    pub to: LeaseState,
    pub at: Timestamp,
    pub note: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PaymentRecord {
    pub adapter: String,
    pub simulated: bool,
    pub authorization: Authorization,
    pub capture: Option<Capture>,
    /// authorized | captured | cancelled
    pub status: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct LeaseRecord {
    pub id: String,
    pub state: LeaseState,
    pub request: ComputeRequest,
    pub request_hash: String,
    pub identity: ResolvedIdentity,
    pub decision: Decision,
    pub policy_version: u32,
    pub policy_digest: String,
    pub offer: Option<Offer>,
    /// Devices held while authorised or active.
    pub devices: Vec<String>,
    pub payment: Option<PaymentRecord>,
    pub approved_at: Option<Timestamp>,
    pub authorized_at: Option<Timestamp>,
    pub activated_at: Option<Timestamp>,
    pub ended_at: Option<Timestamp>,
    pub receipt: Option<Receipt>,
    pub failure: Option<String>,
    pub history: Vec<TransitionEntry>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    /// Always true in v0.1: no workload is executed.
    pub simulated: bool,
}

impl LeaseRecord {
    pub fn transition(
        &mut self,
        to: LeaseState,
        at: Timestamp,
        note: impl Into<String>,
    ) -> Result<(), TransitionError> {
        let next = self.state.transition(to)?;
        self.history.push(TransitionEntry {
            from: Some(self.state),
            to: next,
            at,
            note: note.into(),
        });
        self.state = next;
        self.updated_at = at;
        if !next.holds_capacity() {
            self.devices.clear();
        }
        Ok(())
    }

    pub fn to_row(&self) -> LeaseRow {
        LeaseRow {
            id: self.id.clone(),
            request_id: self.request.id.clone(),
            request_hash: self.request_hash.clone(),
            nonce: self.request.nonce.clone(),
            requester_id: self.identity.requester_id.to_string(),
            state: self.state.as_str().to_string(),
            devices: if self.state.holds_capacity() {
                self.devices.clone()
            } else {
                Vec::new()
            },
            created_at: self.created_at,
            updated_at: self.updated_at,
            record: serde_json::to_string(self).unwrap_or_default(),
        }
    }

    pub fn from_row(row: &LeaseRow) -> Result<LeaseRecord, compute_toll_audit::StoreError> {
        serde_json::from_str(&row.record)
            .map_err(|e| compute_toll_audit::StoreError::Corrupt(e.to_string()))
    }
}
