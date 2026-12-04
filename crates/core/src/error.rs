//! Stable, machine-readable error codes shared by every client.

use serde::Serialize;
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ErrorCode {
    NotInitialized,
    InvalidConfig,
    InvalidPolicy,
    InvalidRequest,
    NotFound,
    InvalidTransition,
    Conflict,
    Replay,
    RequestExpired,
    QuoteExpired,
    CapacityExhausted,
    /// The current policy no longer permits this step (e.g. approval now
    /// required, outside the schedule, device busy).
    PolicyRefused,
    PaymentDeclined,
    PaymentsDisabled,
    Hardware,
    Storage,
    Io,
    Internal,
}

impl ErrorCode {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorCode::NotInitialized => "NOT_INITIALIZED",
            ErrorCode::InvalidConfig => "INVALID_CONFIG",
            ErrorCode::InvalidPolicy => "INVALID_POLICY",
            ErrorCode::InvalidRequest => "INVALID_REQUEST",
            ErrorCode::NotFound => "NOT_FOUND",
            ErrorCode::InvalidTransition => "INVALID_TRANSITION",
            ErrorCode::Conflict => "CONFLICT",
            ErrorCode::Replay => "REPLAY",
            ErrorCode::RequestExpired => "REQUEST_EXPIRED",
            ErrorCode::QuoteExpired => "QUOTE_EXPIRED",
            ErrorCode::CapacityExhausted => "CAPACITY_EXHAUSTED",
            ErrorCode::PolicyRefused => "POLICY_REFUSED",
            ErrorCode::PaymentDeclined => "PAYMENT_DECLINED",
            ErrorCode::PaymentsDisabled => "PAYMENTS_DISABLED",
            ErrorCode::Hardware => "HARDWARE",
            ErrorCode::Storage => "STORAGE",
            ErrorCode::Io => "IO",
            ErrorCode::Internal => "INTERNAL",
        }
    }

    /// Process exit code used by the CLI. Documented in `docs/cli.md`.
    pub fn exit_code(self) -> i32 {
        match self {
            ErrorCode::Internal | ErrorCode::Io | ErrorCode::Storage => 1,
            ErrorCode::InvalidConfig | ErrorCode::InvalidPolicy => 3,
            ErrorCode::NotInitialized => 4,
            ErrorCode::NotFound => 5,
            ErrorCode::InvalidTransition | ErrorCode::Conflict => 6,
            ErrorCode::Replay | ErrorCode::RequestExpired | ErrorCode::QuoteExpired => 7,
            ErrorCode::InvalidRequest => 8,
            ErrorCode::CapacityExhausted | ErrorCode::PolicyRefused => 9,
            ErrorCode::PaymentDeclined | ErrorCode::PaymentsDisabled => 10,
            ErrorCode::Hardware => 11,
        }
    }
}

impl fmt::Display for ErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}
