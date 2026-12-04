# CLI reference

Every command accepts `--json` for machine-readable output and `--home DIR` to use a specific config/data
root (the same as setting `COMPUTE_TOLL_HOME`).

| Command | Purpose |
|---|---|
| `init [--simulate] [--force]` | Write the default policy, settings and trust store, and create the database. Existing files are kept unless `--force` is given. `--simulate` selects mock hardware and mock payments. |
| `status` | Sharing and monetisation state, list price, payments adapter, backends, devices and open leases. |
| `devices` | Discover devices and show telemetry. Unavailable metrics are shown as `unavailable (reason)`, never as 0. |
| `watch [--interval 2s] [--count N]` | Repeated telemetry samples (NDJSON with `--json`). |
| `policy show` | Print the active policy and its digest. |
| `policy validate [FILE]` | Validate a policy file (default: the active one). |
| `policy set PATH VALUE` | Edit by path, e.g. `pricing.gpu_hour 5.00`, `sharing.enabled true`, `rules.commercial-ai.rate 7.50`. Written only if the result validates. Comments are not preserved. |
| `identities list \| add ID --category CAT [--note] \| remove ID` | Manage the local trust store. |
| `quote --duration D [--quantity N] [--requester ID]` | Read-only price preview, with the policy decision if `--requester` is given. |
| `simulate-request --duration D [--requester ID] [--claim-category C] [--quantity N] [--purpose P] [--max-budget AMOUNT] [--accept]` | Submit a cooperative request. |
| `simulate-request --request-file FILE [--accept]` | Submit a protocol request from JSON (see `examples/request.json`). |
| `leases list [--state S] [--limit N]` | Leases, newest first. |
| `leases show ID` | One lease, with its history and receipt. |
| `leases approve ID` / `leases reject ID` | Owner decision on `awaiting_approval`. |
| `leases accept ID` | Accept a quote: re-check policy and capacity, authorise payment (simulated) and reserve devices. |
| `leases start ID` | Begin metering. Nothing is executed in v0.1. |
| `leases complete ID [--elapsed D]` | Finish, bill, capture and issue a receipt. |
| `leases receipt ID` | Print the receipt. |
| `revoke ID [--reason R] [--elapsed D]` | Owner revocation. Changes the lease record; it does not kill processes. |
| `audit list [--lease ID] [--kind K] [--limit N]` | Audit events. |
| `audit verify [--expect-head SEQ:HASH]` | Recompute the hash chain, check lease records and receipts against it, and print the head. Record the head somewhere off this machine; passing it back later detects truncation and rewrites. |
| `audit prune` | Delete events and finished leases older than `audit.retention_days`. |
| `config path` | Show file locations. |
| `doctor` | Check configuration, permissions, policy, audit chain, payments and hardware backends. |

Durations use `d`, `h`, `m` and `s`, for example `60m`, `1h30m` or `90s`. A bare number is rejected.

## Exit codes

| Code | Meaning |
|---|---|
| 0 | Success. A policy **decision**, including DENY, is a successful result. |
| 1 | Internal, I/O or storage error |
| 2 | Invalid command-line usage |
| 3 | Invalid policy or configuration |
| 4 | Not initialised |
| 5 | Not found |
| 6 | Invalid lease transition or conflict |
| 7 | Replay, expired request or expired quote |
| 8 | Invalid request |
| 9 | Capacity exhausted (`CAPACITY_EXHAUSTED`) or refused by the current policy at accept/start (`POLICY_REFUSED`) |
| 10 | Payment declined or payments disabled |
| 11 | Hardware error |

Human output escapes terminal control and bidi characters; a closed pipe (`| head`) ends output quietly.
In `--json` mode, errors are printed to stdout as `{"error": {"code": "...", "message": "..."}}`.

## File locations

`compute-toll config path` shows them. Without `COMPUTE_TOLL_HOME`, platform conventions apply. On macOS these
are `~/Library/Application Support/org.computetoll.compute-toll/` (config and data); on Linux
`~/.config/compute-toll/` and `~/.local/share/compute-toll/`. Files are created with mode 0600 and directories
with 0700 on Unix.
