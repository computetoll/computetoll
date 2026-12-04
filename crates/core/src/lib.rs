//! Core domain types for Compute Toll.
//!
//! This crate has no I/O. It defines money (integer minor units, decimal
//! parsing, no floats), durations, requester identity, clocks, identifiers and
//! stable error codes shared by every other crate.

pub mod clock;
pub mod duration;
pub mod error;
pub mod identity;
pub mod ids;
pub mod money;
pub mod resource;
pub mod text;

pub use clock::{Clock, ManualClock, SystemClock, Timestamp};
pub use duration::{HumanDuration, format_duration, parse_duration};
pub use error::ErrorCode;
pub use identity::{
    Category, RequesterId, ResolvedIdentity, VerificationMethod, VerificationStatus,
};
pub use money::{Amount, Currency, Money, MoneyError};
pub use resource::ResourceKind;
