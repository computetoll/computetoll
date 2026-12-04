use compute_toll_audit::StoreError;
use compute_toll_core::ErrorCode;
use compute_toll_core::Timestamp;
use compute_toll_payments::PaymentError;
use compute_toll_policy::PolicyError;
use compute_toll_protocol::{LeaseState, RequestError, TransitionError};
use std::path::PathBuf;

#[derive(Debug, thiserror::Error)]
pub enum BrokerError {
    #[error("Compute Toll is not initialised in {0}; run `compute-toll init`")]
    NotInitialized(PathBuf),
    #[error("{path}: {source}")]
    Policy { path: PathBuf, source: PolicyError },
    #[error("invalid configuration in {path}: {detail}")]
    Config { path: PathBuf, detail: String },
    #[error("{0}")]
    Request(RequestError),
    #[error("replay rejected: nonce has already been used")]
    Replay,
    #[error("request id `{0}` was already used with different contents")]
    Conflict(String),
    #[error("lease `{0}` not found")]
    NotFound(String),
    #[error("cannot {action} lease `{lease}` in state `{state}`")]
    InvalidState {
        lease: String,
        state: LeaseState,
        action: &'static str,
    },
    #[error("{0}")]
    Transition(#[from] TransitionError),
    #[error("quote for lease `{lease}` expired at {at}")]
    QuoteExpired { lease: String, at: Timestamp },
    #[error("cannot authorise: {0}")]
    Capacity(String),
    #[error("refused by current policy: {0}")]
    PolicyRefused(String),
    #[error("{0}")]
    Payment(PaymentError),
    #[error("{0}")]
    InvalidInput(String),
    #[error("{0}")]
    Store(#[from] StoreError),
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

impl BrokerError {
    pub fn code(&self) -> ErrorCode {
        match self {
            BrokerError::NotInitialized(_) => ErrorCode::NotInitialized,
            BrokerError::Policy { .. } => ErrorCode::InvalidPolicy,
            BrokerError::Config { .. } => ErrorCode::InvalidConfig,
            BrokerError::Request(RequestError::Expired(_)) => ErrorCode::RequestExpired,
            BrokerError::Request(_) | BrokerError::InvalidInput(_) => ErrorCode::InvalidRequest,
            BrokerError::Replay => ErrorCode::Replay,
            BrokerError::Conflict(_) => ErrorCode::Conflict,
            BrokerError::NotFound(_) => ErrorCode::NotFound,
            BrokerError::InvalidState { .. } | BrokerError::Transition(_) => {
                ErrorCode::InvalidTransition
            }
            BrokerError::QuoteExpired { .. } => ErrorCode::QuoteExpired,
            BrokerError::Capacity(_) => ErrorCode::CapacityExhausted,
            BrokerError::PolicyRefused(_) => ErrorCode::PolicyRefused,
            BrokerError::Payment(PaymentError::Disabled) => ErrorCode::PaymentsDisabled,
            BrokerError::Payment(_) => ErrorCode::PaymentDeclined,
            BrokerError::Store(StoreError::Conflict) => ErrorCode::Conflict,
            BrokerError::Store(_) => ErrorCode::Storage,
            BrokerError::Io(_) => ErrorCode::Io,
        }
    }
}
