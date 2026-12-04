//! Lease lifecycle state machine.
//!
//! ```text
//! requested ──► denied
//!     │
//!     ├──► awaiting_approval ──► quoted | denied | expired
//!     └──► quoted ──► awaiting_payment ──► authorized | failed | expired
//!             │                               ▲
//!             └───────────────────────────────┘ (free)
//! authorized ──► active ──► completed | revoked | failed
//!     └──► revoked | expired
//! quoted / awaiting_* ──► revoked
//! ```
//!
//! Authorisation does not mean execution: `authorized` reserves capacity;
//! `active` starts metering. Terminal states never change.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LeaseState {
    Requested,
    Denied,
    Quoted,
    AwaitingApproval,
    AwaitingPayment,
    Authorized,
    Active,
    Completed,
    Revoked,
    Expired,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("invalid lease transition: {from} → {to}")]
pub struct TransitionError {
    pub from: LeaseState,
    pub to: LeaseState,
}

impl LeaseState {
    pub const ALL: [LeaseState; 11] = [
        LeaseState::Requested,
        LeaseState::Denied,
        LeaseState::Quoted,
        LeaseState::AwaitingApproval,
        LeaseState::AwaitingPayment,
        LeaseState::Authorized,
        LeaseState::Active,
        LeaseState::Completed,
        LeaseState::Revoked,
        LeaseState::Expired,
        LeaseState::Failed,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            LeaseState::Requested => "requested",
            LeaseState::Denied => "denied",
            LeaseState::Quoted => "quoted",
            LeaseState::AwaitingApproval => "awaiting_approval",
            LeaseState::AwaitingPayment => "awaiting_payment",
            LeaseState::Authorized => "authorized",
            LeaseState::Active => "active",
            LeaseState::Completed => "completed",
            LeaseState::Revoked => "revoked",
            LeaseState::Expired => "expired",
            LeaseState::Failed => "failed",
        }
    }

    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            LeaseState::Denied
                | LeaseState::Completed
                | LeaseState::Revoked
                | LeaseState::Expired
                | LeaseState::Failed
        )
    }

    /// States that hold device capacity.
    pub fn holds_capacity(self) -> bool {
        matches!(self, LeaseState::Authorized | LeaseState::Active)
    }

    pub fn can_transition_to(self, to: LeaseState) -> bool {
        use LeaseState::*;
        matches!(
            (self, to),
            (Requested, Denied | Quoted | AwaitingApproval)
                | (AwaitingApproval, Quoted | Denied | Expired | Revoked)
                | (Quoted, AwaitingPayment | Authorized | Expired | Revoked)
                | (AwaitingPayment, Authorized | Failed | Expired | Revoked)
                | (Authorized, Active | Revoked | Expired)
                | (Active, Completed | Revoked | Failed)
        )
    }

    pub fn transition(self, to: LeaseState) -> Result<LeaseState, TransitionError> {
        if self.can_transition_to(to) {
            Ok(to)
        } else {
            Err(TransitionError { from: self, to })
        }
    }
}

impl fmt::Display for LeaseState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl std::str::FromStr for LeaseState {
    type Err = String;
    fn from_str(s: &str) -> Result<Self, String> {
        LeaseState::ALL
            .iter()
            .copied()
            .find(|st| st.as_str() == s.trim())
            .ok_or_else(|| format!("unknown lease state `{s}`"))
    }
}

#[cfg(test)]
mod tests {
    use super::LeaseState::*;
    use super::*;

    #[test]
    fn happy_paths() {
        assert!(Requested.can_transition_to(Quoted));
        assert!(Quoted.can_transition_to(AwaitingPayment));
        assert!(AwaitingPayment.can_transition_to(Authorized));
        assert!(Quoted.can_transition_to(Authorized));
        assert!(Authorized.can_transition_to(Active));
        assert!(Active.can_transition_to(Completed));
        assert!(Active.can_transition_to(Revoked));
    }

    #[test]
    fn terminal_states_are_final() {
        for from in LeaseState::ALL.into_iter().filter(|s| s.is_terminal()) {
            for to in LeaseState::ALL {
                assert!(from.transition(to).is_err(), "{from} → {to}");
            }
        }
    }

    #[test]
    fn invalid_transitions_rejected() {
        assert!(Requested.transition(Active).is_err());
        assert!(Quoted.transition(Active).is_err());
        assert!(Denied.transition(Quoted).is_err());
        assert!(AwaitingApproval.transition(Authorized).is_err());
        assert!(Active.transition(Expired).is_err());
    }

    #[test]
    fn round_trips_names() {
        for s in LeaseState::ALL {
            assert_eq!(s.as_str().parse::<LeaseState>().unwrap(), s);
        }
    }
}
