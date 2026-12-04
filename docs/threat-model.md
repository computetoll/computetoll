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
| Unauthorised local client | No listener exists; data files are 0600 and directories 0700 | Any process running as the owner's user can edit the files. The v0.2 daemon will use a Unix socket with peer-credential checks and a token. |
| Browser-to-daemon attacks | No HTTP listener | v0.2+: Unix sockets/named pipes preferred; any loopback HTTP will require a token and an Origin allowlist. |
| Malicious requester / forged identity | Identity is verified only through the owner's trust store; claimed categories are ignored | Trust-store entries are bearer names. Signed credentials (Ed25519) are planned before any remote transport. |
| Replay | Unique nonce (DB constraint); request expiry at most 1h ahead | Nonces of pruned leases are forgotten, but those requests are long expired. |
| Duplicate request / idempotency abuse | Same id + same hash returns the original; a different body returns `CONFLICT` | — |
| Quote or policy tampering | Quotes record the policy digest; acceptance re-checks current policy gates; quotes cannot be edited through the API | Offers are unsigned; anyone who can write the DB can alter them. |
| Double allocation / race | `BEGIN IMMEDIATE` plus compare-and-swap on lease state; capacity computed inside the transaction | — |
| Forged payment | Mock only; every record is labelled simulated | Real adapters must verify signed webhooks and use idempotency keys (v0.4). |
| Financial arithmetic errors | Exact decimals, integer minor units, single rounding, floats rejected at parse time | — |
| Resource exhaustion | Bounded request fields (quantity ≤ 64, duration ≤ 30d, purpose ≤ 200 chars, ids ≤ 128) | No rate limiting is needed without a listener; v0.2 adds it. |
| Audit tampering | SHA-256 hash chain; `audit verify` detects edits, insertions and deletions | Tamper-evident, **not** tamper-proof: a user with write access can rewrite the whole chain. External anchoring is future work. |
| Secret leakage | No secrets exist in v0.1; config contains no credentials | Real payment credentials must go in OS keychains, never config or logs. |
| Privilege escalation | Runs unprivileged; no setuid, drivers, hooks or injection; `unsafe_code = "forbid"` in all crates | Dependencies (SQLite via `rusqlite` bundled, NVML via `libloading`) do contain unsafe code. |
| Malicious workloads / GPU memory isolation | No workloads are executed | v0.6 isolated execution needs containers or VMs, and MIG where available. GPU memory isolation between processes is not guaranteed by consumer drivers. |
| Supply chain | `Cargo.lock` committed; `cargo-deny` (advisories, licences, sources) in CI; CI actions pinned to commit SHAs; SBOM attached to releases | Release signing is not yet implemented (see SECURITY.md). |
| Misleading claims | Docs and output distinguish observation, cooperative authorisation and enforcement; "SIMULATED" appears on payments and receipts | — |

## Explicit non-goals for v0.1

There is no arbitrary remote code execution, no kernel drivers, no GPU driver hooks, no DLL injection, no
interception of other applications and no OS process termination on revoke.
