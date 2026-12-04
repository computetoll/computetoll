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
- GitHub Actions are pinned to full commit SHAs, and workflows request minimal permissions.
- Each release attaches a CycloneDX SBOM and SHA-256 checksums for its binaries.
- **Release signing is not yet implemented.** The plan is keyless Sigstore signing (or minisign) of release
  artifacts once the project has a stable release identity. Until then, verify checksums against the release
  page and build from source if you need stronger assurance.
