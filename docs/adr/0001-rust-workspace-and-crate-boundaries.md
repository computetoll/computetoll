# ADR 0001: Rust workspace and crate boundaries

- Status: accepted (v0.1.0)

## Context

The blueprint proposes Rust and lists `core, cli, daemon, hardware, telemetry, identity, policy, protocol,
metering, payments, audit` crates, but says not to create empty crates just to match a layout.

## Decision

A stable-Rust Cargo workspace with these crates:

| Crate | Why it is separate |
|---|---|
| `core` | I/O-free domain types every other crate needs (money, durations, identity, clock, error codes). |
| `hardware` | Observation only; its optional NVML dependency is isolated behind a feature. |
| `metering` | Pure pricing and billing arithmetic, tested on its own. |
| `policy` | Pure, deterministic decision function plus schema/validation. |
| `protocol` | Transport-independent wire types and the lease state machine. |
| `payments` | Adapter trait; real adapters will bring heavy dependencies later. |
| `audit` | The SQLite store (leases, nonces, hash-chained events). |
| `broker` | The local service that composes the above. The CLI uses it now; the daemon will wrap it. |
| `cli` | The `compute-toll` binary. |

Not created in v0.1: `daemon` (v0.2), `telemetry` (folded into `hardware` until sampling and history exist),
and `identity` (types live in `core`, the trust store in `broker`; a crate will be split out when signed
credentials arrive).

## Consequences

Policy and metering can be tested exhaustively without I/O. Every client shares one broker implementation. All
crates set `unsafe_code = "forbid"`.
