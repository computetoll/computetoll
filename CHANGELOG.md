# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses
[Semantic Versioning](https://semver.org/).

## [Unreleased]

## [0.1.1] - 2026-12-04

Security release. **All v0.1.0 users should upgrade.** Existing databases migrate automatically. See
SECURITY.md for the advisory table.

### Security
- **High:** NVML is no longer compiled on macOS. On Windows, `nvml.dll` is loaded only from absolute system or
  NVIDIA paths, never by bare name, so a library planted in the working or application directory can no longer
  execute. Hardware is now opened only by commands that need it.
- Terminal-injection hardening: all human output and error messages escape C0/C1 controls and bidi overrides,
  and JSON output escapes them too. `claimed_category` is validated (1–64 chars, `[A-Za-z0-9_.:-]`), purposes
  reject bidi characters, and request files are capped at 64 KiB.
- Audit integrity: the v2 event hash covers sequence numbers with length-prefixed, domain-separated fields,
  and gaps are detected. Lease events carry `record_sha256`, so edited lease records and receipts are
  detected. `audit verify` prints the head, and `--expect-head SEQ:HASH` detects truncation. Events use write
  timestamps, and pruning removes only an all-old prefix. v0.1.0 events still verify.
- Owner lock-out: payments settle with the adapter that authorised them. Capture and cancel failures are
  recorded instead of blocking completion or revocation. Each lease is swept in its own transaction; a lease
  that cannot be processed is quarantined and shown in `status`.
- Policy gates: `accept` refuses when the current policy requires an approval the lease never received.
  `start` re-checks schedule, idle, temperature, sharing, identity and rules for the actual interval. New
  error code `POLICY_REFUSED` (exit 9).
- Release workflow: build jobs have read-only tokens, a separate publish job uploads, `cargo-cyclonedx` is
  pinned, `gh` is called by absolute path, a `SHA256SUMS` manifest is added, and Sigstore build-provenance
  attestations are created when the repository is public.
- `audit.retention_days` must be at least 1, so replay protection survives pruning.
- NVML devices are identified by UUID only. Mock telemetry uses checked arithmetic. Trust-store and policy
  edits are serialised under the database lock and written through unique, exclusively created temp files.
- Output says "name match only, not cryptographically authenticated" for trust-store matches.

### Fixed
- `compute-toll … | head` no longer panics on a closed pipe.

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

[Unreleased]: https://github.com/computetoll/computetoll/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/computetoll/computetoll/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/computetoll/computetoll/releases/tag/v0.1.0
