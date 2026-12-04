# Security policy

## Reporting a vulnerability

Please **do not** open a public issue. Use GitHub's private vulnerability reporting ("Security" tab →
"Report a vulnerability") on this repository. Include affected versions, reproduction steps and impact.

We aim to acknowledge reports within 3 business days and to agree a disclosure timeline with you. We will
credit reporters who want credit.

## Supported versions

| Version | Supported |
|---|---|
| 0.1.x | ✅ (latest patch only) |

## Scope and current limits

See [docs/threat-model.md](docs/threat-model.md). In particular, v0.1:

- has no network listener and executes no workloads;
- **does not enforce** access to hardware at the OS level;
- simulates all payments;
- keeps a hash-chained audit log that is tamper-*evident*, not tamper-*proof*.

Claims that contradict these limits, in code, output or docs, are bugs. Please report them.

## Supply chain

- `Cargo.lock` is committed; CI builds with `--locked`.
- `cargo deny` checks RustSec advisories, licences, duplicate crates and sources on every push.
- GitHub Actions are pinned to full commit SHAs. Release build jobs run with read-only tokens; only a small
  publish job, which runs no third-party build code, can write release assets. Tools are pinned to exact versions.
- Each release attaches a CycloneDX SBOM, per-file `.sha256` files and a `SHA256SUMS` manifest.
- When the repository is public, releases carry Sigstore-signed build-provenance attestations
  (`gh attestation verify <file> --repo computetoll/computetoll`). Artifacts are not otherwise signed yet.

## Advisories

| Version | Issue | Fixed in |
|---|---|---|
| ≤ 0.1.0 | **High:** on macOS and Windows, `nvml.dll` was loaded by bare name, so a library planted in the working (or, on Windows, application) directory could execute as the user. | 0.1.1 |
| ≤ 0.1.0 | Medium: terminal escape injection through untrusted request text; unbounded `claimed_category`. | 0.1.1 |
| ≤ 0.1.0 | Medium: audit verification missed truncation of the newest events and edits to lease records/receipts. | 0.1.1 |
| ≤ 0.1.0 | Medium: one unprocessable lease (e.g. after changing the payment adapter) blocked all lease commands, including revoke. | 0.1.1 |
| ≤ 0.1.0 | Medium: accept/start did not re-check approval, schedule and idle gates added or violated after quoting. | 0.1.1 |
| ≤ 0.1.0 | Medium: the release workflow exposed a write token to jobs that ran unpinned third-party code. | 0.1.1 |
| ≤ 0.1.0 | Low: replay after pruning with zero retention; unstable NVML device ids; mock overflow; lost concurrent trust-store edits; prune order; "verified" wording. | 0.1.1 |

Upgrade to 0.1.1. Existing databases are migrated automatically.
