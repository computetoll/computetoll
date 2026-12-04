//! Compute Toll policy engine.
//!
//! Policies are versioned YAML documents (see `default-policy.yaml` and
//! `schemas/policy.v1.schema.json`). Evaluation is deterministic and default
//! deny. A policy expresses *intent*; whether it is enforced depends on the
//! client cooperating with the broker (see `docs/architecture.md`).

pub mod edit;
pub mod evaluate;
pub mod schedule;
pub mod schema;

pub use evaluate::{
    Decision, DeviceState, Environment, Outcome, Reason, ReasonCode, RequestFacts, evaluate,
};
pub use schema::{Policy, PolicyError, RuleDecision, SCHEMA_VERSION, ValidatedPolicy};

/// The policy written by `compute-toll init`.
pub const DEFAULT_POLICY_YAML: &str = include_str!("../default-policy.yaml");

#[cfg(test)]
mod tests;
