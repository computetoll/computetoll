# computetoll

**Compute Toll**: local-first governance for privately owned compute.

> Idle does not mean available. Your hardware. Your rules. Your rate.

Compute Toll lets the owner of a machine **see** their hardware, **decide** who may use it and on what
terms (free, paid, approval-only or denied), and **keep an auditable record** of every decision. It
has no marketplace and no cloud account, and collects no telemetry. Payment is optional, and nothing
leaves your machine unless you send it.

## Status: v0.1.0 is a local simulation

| | v0.1.0 |
|---|---|
| Hardware discovery and telemetry | ✅ NVIDIA via NVML (runtime-loaded, no CUDA Toolkit needed); ✅ mock devices |
| Policy engine: allow, deny, approval-required, payment-required | ✅ |
| Verified identities (owner's local trust store) | ✅ |
| Quotes, explicit acceptance, lease state machine, expiry, revocation | ✅ |
| Metering: reserved wall-clock time, integer minor units | ✅ |
| Payments | ⚠️ **Mock only.** No money moves. |
| Hash-chained audit log in SQLite | ✅ (tamper-evident, not tamper-proof) |
| Running workloads | ❌ Nothing is executed. Leases are simulated. |
| OS-level enforcement | ❌ Compute Toll observes and authorises cooperatively; it does not stop other programs from using your GPU |
| Daemon, live process attribution | ❌ planned for v0.2 |
| Browser extension, desktop UI, SDKs, MCP | ❌ planned (see [ROADMAP.md](ROADMAP.md)) |
| AMD, Apple Silicon, Intel GPU telemetry | ❌ planned |

## Quick start (no GPU needed)

```sh
cargo build --release
alias compute-toll=./target/release/compute-toll

compute-toll init --simulate          # mock GPU + mock payments; sharing and pricing start OFF
compute-toll devices                  # discover hardware and show telemetry

compute-toll policy set pricing.gpu_hour 5.00
compute-toll policy set sharing.enabled true
compute-toll policy set pricing.enabled true    # the monetisation toggle
compute-toll identities add acme-ai --category verified_commercial

compute-toll simulate-request --duration 60m --requester acme-ai
#   Decision    PAYMENT_REQUIRED (rule commercial-ai)
#   Price       USD 5.00 — 1 GPU × 1h × USD 5.00/GPU-hour (reserved wall-clock); minimum USD 0.50
#   Allocated   No
#   Lease       ls_… (quoted, quote expires …)

compute-toll leases accept   ls_…     # simulated payment authorisation; GPU reserved
compute-toll leases start    ls_…     # metering starts (nothing actually runs)
compute-toll leases complete ls_… --elapsed 30m
#   Charged     USD 2.50 for 30m billed
compute-toll leases receipt  ls_…
compute-toll audit list
compute-toll audit verify
```

[`examples/demo.sh`](examples/demo.sh) runs the full walkthrough in a throwaway directory, including all
four decisions, approval, revocation and replay rejection.

Without `--simulate`, `init` uses real hardware discovery. On a machine with no NVIDIA driver (for example
a Mac), `devices` reports no supported devices and every GPU request is denied with
`INSUFFICIENT_DEVICES`. Compute Toll never invents devices: mock hardware is used only when you select it.

## How pricing works

Full details are in [docs/pricing.md](docs/pricing.md).

- **You set the rate.** `pricing.gpu_hour` is the list price per *reserved GPU-hour*. A rule can override it
  (`rules.<name>.rate`). Prices are decimal strings such as `"5.00"`, never floating point.
- **Monetisation is a switch.** While `pricing.enabled` is `false`, rules that require payment deny instead of
  charging. Free (`allow`) rules keep working.
- **What is billed:** the wall-clock time a lease holds whole devices, from `start` until completion or
  revocation, capped at the duration that was quoted. Actual GPU utilisation, energy and memory are *not* billed.
- **Arithmetic:** `rate × GPUs × milliseconds ÷ 3,600,000`, computed exactly and rounded once (half away from
  zero) to cents. At $5.00/hour, 30 minutes costs **$2.50**, 1 hour costs $5.00, and 2 GPUs for 30 minutes cost $5.00.
- **Minimum charge** (`pricing.minimum_charge`, default `0.50`) applies to completed paid leases. A 1-minute
  lease is billed $0.50, not $0.08.
- **Owner revocation** bills only the elapsed time, with no minimum. Revoking before `start` releases the payment
  hold and charges nothing.
- **Quotes are binding until they expire** (`quotes.ttl`, default 15m). The requester can never be charged more
  than the quote's maximum charge, and a `max_budget` lower than that maximum is denied up front.
- **In v0.1 every payment is simulated** with the `mock` adapter. With `payments.adapter: none`, paid quotes
  cannot be accepted. Real payment adapters are planned for v0.4 and will always be optional.

```sh
compute-toll quote --duration 30m                       # list price only
compute-toll quote --duration 30m --requester acme-ai   # also preview the policy decision
```

## Concepts

- **Policy** (`compute-toll.yaml`): versioned and validated, default deny. Contradictory policies are
  rejected, for example a priced `allow` rule, a zero-rate `require_payment` rule or an unreachable rule.
  See [`examples/policies/`](examples/policies) and [docs/policy.md](docs/policy.md).
- **Identity**: a request *claims* an identity. It gets a category only if you listed that id in `identities.yaml`
  (`compute-toll identities add`). In v0.1 this is a name match, not cryptographic authentication. A
  self-asserted category is recorded but never used.
- **Lease lifecycle**: `requested → quoted | awaiting_approval | denied → awaiting_payment → authorized → active
  → completed | revoked`, plus `expired` and `failed`. Authorisation reserves capacity; it does not execute anything.
- **Audit**: every request, decision, quote, payment step, transition and policy change is recorded in SQLite
  with a SHA-256 hash chain that also covers lease records and receipts. `audit verify` prints a head hash; keep
  it somewhere else to detect truncation later. No prompts, model data, documents or unrelated process data are
  stored.

## Commands

`init`, `status`, `devices`, `watch`, `policy show|validate|set`, `identities list|add|remove`, `quote`,
`simulate-request`, `leases list|show|approve|reject|accept|start|complete|receipt`, `revoke`,
`audit list|verify|prune`, `config path` and `doctor`. Every command accepts `--json`. Exit codes are listed
in [docs/cli.md](docs/cli.md). `start` and `stop` (the daemon) arrive in v0.2.

## Build and test

```sh
cargo fmt --all -- --check
cargo check --workspace
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace            # no GPU required
cargo check -p compute-toll --no-default-features   # build without NVML
```

Rust stable (pinned in `rust-toolchain.toml`).

## Documentation

- [Architecture](docs/architecture.md) and [ADRs](docs/adr/)
- [Threat model](docs/threat-model.md) and [Privacy](docs/privacy.md)
- [Protocol](docs/protocol.md), [Policy](docs/policy.md) and [Pricing](docs/pricing.md)
- [Hardware support](docs/hardware-support.md)
- [CLI reference](docs/cli.md)
- [Roadmap](ROADMAP.md), [Changelog](CHANGELOG.md), [Security](SECURITY.md), [Contributing](CONTRIBUTING.md) and
  [Governance](GOVERNANCE.md)

## Licence

Apache-2.0. See [LICENSE](LICENSE).
