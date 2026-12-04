//! The Compute Toll local service.
//!
//! In v0.1 the CLI uses the broker in-process against the local SQLite
//! database. The v0.2 daemon wraps the same broker behind an authenticated
//! local socket so every client shares one implementation of the rules.

pub mod broker;
pub mod error;
pub mod paths;
pub mod record;
pub mod settings;
pub mod trust;

pub use broker::{Broker, DeviceReport, InitReport, QuotePreview, StatusReport, Submission};
pub use error::BrokerError;
pub use paths::Paths;
pub use record::LeaseRecord;
pub use settings::Settings;
pub use trust::TrustStore;
