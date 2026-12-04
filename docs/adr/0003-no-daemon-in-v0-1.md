# ADR 0003: No daemon in v0.1; the CLI uses the broker in-process

- Status: accepted (v0.1.0)

## Context

The release roadmap puts the daemon in v0.2, and the blueprint says to implement only commands that work.

## Decision

v0.1 ships no daemon and no `start`/`stop` commands. The CLI opens the broker library directly against the
local database. Cross-process safety comes from SQLite transactions. Elapsed time between `leases start` and
`leases complete` is measured as a wall-clock difference (labelled `wall_clock` on receipts) or supplied with
`--elapsed` (labelled `simulated`).

## Consequences

- There is no listener, so the local-client authentication surface does not exist yet.
- Monotonic metering arrives with the daemon (`metering::Meter` already exists and is tested).
- Automatic expiry runs lazily, whenever any command touches the broker (`sweep`), not on a timer.
