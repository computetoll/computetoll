# Architecture

Compute Toll separates five concerns that are easy to conflate:

| Concern | Crate | What it does | What it does **not** do |
|---|---|---|---|
| Observation | `compute-toll-hardware` | Discovers devices and reads telemetry (NVML, mock) | Restrict anything |
| Identity | `compute-toll-core` (types), `compute-toll-broker` (trust store) | Turns a *claimed* requester into a verified or unverified identity | Trust self-asserted categories |
| Policy | `compute-toll-policy` | Makes deterministic decisions from policy + identity + environment | Execute or block workloads |
| Commerce | `compute-toll-metering`, `compute-toll-payments` | Quotes, bills reserved time, simulates payment | Move real money (v0.1) |
| Record | `compute-toll-audit` | Persists leases, nonces and a hash-chained audit log | Claim tamper-proofness |

`compute-toll-protocol` defines the transport-independent wire types (request, offer, receipt) and the lease
state machine. `compute-toll-broker` is the **local service**: the one place where these pieces are combined.
Every client goes through it: the CLI today; the daemon, browser extension, desktop UI, SDKs and MCP server later.

```
            ┌──────────── clients ────────────┐
            │ CLI (v0.1)   daemon socket (v0.2) │
            │ browser / desktop / SDK / MCP …   │
            └───────────────┬──────────────────┘
                            ▼
                    compute-toll-broker
     ┌──────────┬──────────┼───────────┬────────────┬───────────┐
     ▼          ▼          ▼           ▼            ▼           ▼
  hardware   policy    protocol    metering     payments     audit
  (observe)  (decide)  (messages,  (price,      (none,       (SQLite,
                        leases)     bill)        mock)        hash chain)
                            ▲
                          core (money, durations, identity, clock, error codes)
```

## Observation vs cooperative authorisation vs enforcement

- **Observation**: reading utilisation, temperature, memory and attributed processes. v0.1 does this.
- **Cooperative authorisation**: a client that wants compute asks the broker, receives a decision and a quote,
  accepts it, and receives a lease. v0.1 does this, as a simulation.
- **Enforcement**: actually stopping unauthorised use of the hardware. v0.1 does **not** do this. Any program
  on the machine can still use the GPU. Enforcement depends on the platform and is planned for v0.6/v0.7,
  only through supported mechanisms (containers, cgroups, MIG and similar). There will be no driver hooks or
  injection.

## Request flow (v0.1)

1. `submit`: validate the request (version, fields, expiry window); reject a reused nonce (replay); return the
   original result for an identical request id (idempotency); reject the same id with a different body (conflict).
2. Resolve identity through the trust store.
3. Evaluate policy in this order: sharing switch → identity → rule match → resource limits → schedule →
   device eligibility → price → budget. Identity and rules are checked before hardware so that denied
   requesters learn nothing about device state.
4. Persist the lease (`denied`, `quoted` or `awaiting_approval`) and audit events in one transaction.
5. `accept`: re-check current policy gates and capacity, authorise payment if needed, reserve whole devices.
   This is a compare-and-swap on the lease state inside an `IMMEDIATE` transaction.
6. `start` re-evaluates the policy for the actual interval on the lease's own devices (schedule, idle,
   temperature, sharing, identity, rules). Then `complete` or `revoke` bills reserved time, captures payment
   with the adapter that authorised it, and issues a receipt. Payment failures are recorded and never block
   completion or revocation.
7. `sweep` runs before every operation: expires stale quotes, approvals and authorisations, and completes
   leases whose reservation has run out. Each lease is processed in its own transaction; a lease that cannot be
   processed is quarantined and reported, so it never blocks other operations.

## Concurrency and double allocation

All writes use SQLite `BEGIN IMMEDIATE`, which serialises writers across processes. Lease updates are
`UPDATE … WHERE state = <expected>`; if the update affects zero rows, it fails with `CONFLICT`. Capacity
(`max_concurrent_leases` and the set of devices already held) is computed inside the same transaction that
authorises.

## Configuration

- `compute-toll.yaml`: the owner's access policy (versioned schema).
- `config.yaml`: local settings (hardware backend, payment adapter, audit retention, random provider id).
- `identities.yaml`: the trust store.
- `compute-toll.db`: SQLite (WAL mode).

## Why no daemon in v0.1

The roadmap puts the daemon in v0.2. v0.1 ships only commands that work, so `start` and `stop` are absent. The
broker is already a library, so the daemon will wrap it rather than reimplement it. See ADR 0003.
