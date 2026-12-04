# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.0] - 2026-12-03

First release: a working local vertical slice. **Everything is simulated**: no workloads run and no money moves.

### Added
- Cargo workspace: `core`, `hardware`, `metering`, `policy`, `protocol`, `payments`, `audit`, `broker` and the
  `compute-toll` CLI.
- Hardware discovery and telemetry: NVIDIA NVML backend (runtime-loaded, no CUDA Toolkit) and a configurable
  mock backend. Unavailable metrics are explicit, never zero. `auto` never falls back to mock.
- Policy engine (schema v1): sharing and monetisation switches, verified-identity requirement, ordered rules
  (category, requester id, purpose, resource, max duration), idle, temperature, capacity and duration limits,
  schedules with allowed and reserved windows (time-zone and DST aware). It produces allow, deny,
  approval-required and payment-required decisions, rejects contradictory policies, and supports
  `policy set` with validation before write.
- Identity: the owner's local trust store; self-asserted categories are recorded but never trusted.
- Protocol v1: requests with nonce and expiry, replay rejection, idempotent retries, conflict detection, and
  unsigned offers carrying the policy digest.
- Lease state machine: requested, denied, quoted, awaiting approval, awaiting payment, authorized, active,
  completed, revoked, expired, failed. Includes approval flow, automatic expiry, auto-completion at the end of
  the reservation, owner revocation, and no double allocation.
- Metering: reserved wall-clock billing in integer minor units, a minimum charge, revocation without a minimum,
  and a cap at the quoted maximum. At $5/h, 30 minutes = $2.50.
- Payments: `none` and `mock` adapters (approve or decline), idempotent, labelled simulated.
- Audit: SQLite store with a SHA-256 hash chain, `audit verify`, and retention via `audit prune`.
- CLI: `init`, `status`, `devices`, `watch`, `policy show|validate|set`, `identities`, `quote`,
  `simulate-request` (flags or JSON file), `leases …`, `revoke`, `audit list|verify|prune`, `config path`,
  `doctor`. `--json` on every command, plus stable exit codes.
- Docs: architecture, threat model, protocol, policy, pricing, hardware support, privacy, CLI reference and ADRs.
- CI: fmt, clippy (`-D warnings`) and tests on Linux, macOS and Windows; a no-NVML build; `cargo deny`. The
  release workflow attaches binaries, checksums and a CycloneDX SBOM.

### Known limitations
- No daemon; `start`/`stop` arrive in v0.2.
- No OS-level enforcement; cooperative authorisation only.
- The NVML backend has not yet been validated on physical NVIDIA hardware.
- Offers are unsigned; release artifacts are not yet signed.
- `policy set` rewrites the policy file without its comments.

[Unreleased]: https://github.com/computetoll/computetoll/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/computetoll/computetoll/releases/tag/v0.1.0
