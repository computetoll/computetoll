//! A metric value that is either available or explicitly unavailable.
//!
//! Unavailable metrics are never represented as zero: a GPU reporting 0%
//! utilisation and a GPU whose utilisation cannot be read are different facts.

use serde::{Deserialize, Serialize};
use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Unavailable {
    /// The device or driver does not support this metric.
    NotSupported,
    /// The current user lacks permission to read it.
    NoPermission,
    /// The driver returned an error.
    DriverError,
    /// The device disappeared or stopped responding.
    DeviceLost,
    /// Compute Toll does not implement this metric for this backend yet.
    NotImplemented,
}

impl fmt::Display for Unavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Unavailable::NotSupported => "not supported",
            Unavailable::NoPermission => "no permission",
            Unavailable::DriverError => "driver error",
            Unavailable::DeviceLost => "device lost",
            Unavailable::NotImplemented => "not implemented",
        })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum Metric<T> {
    Available { value: T },
    Unavailable { reason: Unavailable },
}

impl<T> Metric<T> {
    pub fn available(value: T) -> Self {
        Metric::Available { value }
    }
    pub fn unavailable(reason: Unavailable) -> Self {
        Metric::Unavailable { reason }
    }
    pub fn value(&self) -> Option<&T> {
        match self {
            Metric::Available { value } => Some(value),
            Metric::Unavailable { .. } => None,
        }
    }
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> Metric<U> {
        match self {
            Metric::Available { value } => Metric::Available { value: f(value) },
            Metric::Unavailable { reason } => Metric::Unavailable { reason },
        }
    }
    pub fn from_option(v: Option<T>, reason: Unavailable) -> Self {
        match v {
            Some(value) => Metric::available(value),
            None => Metric::unavailable(reason),
        }
    }
}

impl<T: fmt::Display> fmt::Display for Metric<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Metric::Available { value } => write!(f, "{value}"),
            Metric::Unavailable { reason } => write!(f, "unavailable ({reason})"),
        }
    }
}
