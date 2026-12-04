# Threat model (v0.1)

## Scope and trust boundaries

v0.1 is a single-user local tool. The CLI runs as the owner and reads and writes owner-only files. There is
**no network listener, no daemon, no IPC endpoint and no workload execution**. Requests are simulated by the owner.

Trusted: the owner's account, the OS, the Rust toolchain and the reviewed dependencies.
Untrusted: request contents (including request files), claimed identities and categories, declared purposes,
and any future remote client.

## Threats

| Threat | v0.1 mitigation | Residual risk / future work |
|---|---|---|
| Malicious native library (DLL/dylib planting) | NVML is compiled only on Linux and Windows. Windows loads `nvml.dll` only from absolute system or NVIDIA paths, and Linux uses the dynamic linker's search, which never includes the working directory. Hardware is loaded only by commands that need it. (v0.1.0 loaded a bare `nvml.dll` on macOS and Windows, which could execute a planted library; fixed in v0.1.1.) | A user who controls `LD_LIBRARY_PATH` can already run code as themselves. |
| Terminal injection through untrusted text | Claimed categories are validated (≤ 64 chars, `[A-Za-z0-9_.:-]`); purposes reject control and bidi characters; all human output and error messages escape C0/C1 controls and bidi overrides; JSON output escapes them too. Request files are limited to 64 KiB. | — |
| Unauthorised local client | No listener exists; data files are 0600 and directories 0700 | Any process running as the owner's user can edit the files. The v0.2 daemon will use a Unix socket with peer-credential checks and a token. |
| Browser-to-daemon attacks | No HTTP listener | v0.2+: Unix sockets/named pipes preferred; any loopback HTTP will require a token and an Origin allowlist. |
| Malicious requester / forged identity | A requester counts as "listed" only if its id is in the owner's trust store; claimed categories are ignored. Output says "name match only, not cryptographically authenticated". | Trust-store entries are bearer names: a request file can claim any listed id. Signed credentials (Ed25519) are planned before any remote transport. |
| Replay | Unique nonce (DB constraint); request expiry at most 1h ahead; audit retention must be at least 1 day, so a pruned nonce always belongs to an expired request | — |
| Duplicate request / idempotency abuse | Same id + same hash returns the original; a different body returns `CONFLICT` | — |
| Quote or policy tampering / stale authorisation | Quotes record the policy digest. `accept` re-evaluates current policy and refuses if it now denies, or now requires an approval the lease never received. `start` re-evaluates sharing, identity, rules, schedule (for the actual interval), idle and temperature limits on the lease's own devices. | Offers are unsigned; anyone who can write the DB can alter them, which `audit verify` detects. The quoted *price* is honoured until the quote expires. |
| Double allocation / race | `BEGIN IMMEDIATE` plus compare-and-swap on lease state; capacity computed inside the transaction; NVML devices are identified by UUID only (a device without a readable UUID is skipped) | — |
| Lost config edits | `policy set` and trust-store edits re-read and rewrite under the database write lock, through unique exclusively created temp files | — |
| Forged payment | Mock only; every record is labelled simulated | Real adapters must verify signed webhooks and use idempotency keys (v0.4). |
| Owner lock-out (one bad lease blocks everything) | Payments are settled with the adapter that authorised them, so changing `payments.adapter` cannot strand them. Capture and cancellation failures are recorded (`capture_failed`, `cancel_failed`) instead of aborting completion or revocation. Each lease is swept in its own transaction; one that cannot be processed is quarantined and reported by `status`. | — |
| Financial arithmetic errors | Exact decimals, integer minor units, single rounding, floats rejected at parse time | — |
| Resource exhaustion | Bounded request fields (quantity ≤ 64, duration ≤ 30d, purpose ≤ 200 chars, ids ≤ 128) | No rate limiting is needed without a listener; v0.2 adds it. |
| Audit tampering | SHA-256 hash chain covering sequence numbers (gaps are detected). Every lease event carries the hash of the lease record, so edits to leases and receipts are detected. `audit verify` prints the head (`SEQ:HASH`); `audit verify --expect-head` detects truncation of the newest events and wholesale rewrites, **if** you recorded the head somewhere else. Event timestamps are write times, and pruning only removes an all-old prefix. | Tamper-evident, **not** tamper-proof: without an externally recorded head, someone who can write the database can rebuild a consistent chain or delete the newest events. Deleting a whole lease row is not detected. Leases created by v0.1.0 are not covered by record hashes. |
| Secret leakage | No secrets exist in v0.1; config contains no credentials | Real payment credentials must go in OS keychains, never config or logs. |
| Privilege escalation | Runs unprivileged; no setuid, drivers, hooks or injection; `unsafe_code = "forbid"` in all crates | Dependencies (SQLite via `rusqlite` bundled, NVML via `libloading`) do contain unsafe code. |
| Malicious workloads / GPU memory isolation | No workloads are executed | v0.6 isolated execution needs containers or VMs, and MIG where available. GPU memory isolation between processes is not guaranteed by consumer drivers. |
| Supply chain | `Cargo.lock` committed; `cargo-deny` (advisories, licences, sources) in CI; actions pinned to commit SHAs; release build jobs have read-only tokens and the write-capable publish job runs no third-party build code; tools pinned to exact versions; SBOM and SHA-256 checksums on releases; Sigstore build-provenance attestations when the repository is public | Release artifacts are not otherwise signed. |
| Misleading claims | Docs and output distinguish observation, cooperative authorisation and enforcement; "SIMULATED" appears on payments and receipts | — |

## Explicit non-goals for v0.1

There is no arbitrary remote code execution, no kernel drivers, no GPU driver hooks, no DLL injection, no
interception of other applications and no OS process termination on revoke.
