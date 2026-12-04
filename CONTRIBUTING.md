# Contributing

Thank you for helping. Compute Toll aims to be correct, honest about its limits, and safe by default.

## Ground rules

- **Accurate capability language.** Never describe observation as enforcement, or a simulation as settlement.
  If a feature is partial, say so in the code, the CLI output and the docs.
- **Default deny.** New features must not widen access unless the owner explicitly configures it.
- **No telemetry, no mandatory services.** Nothing leaves the machine unless the owner initiates it.
- **No floats for money.** Use `Amount` and `Money` from `compute-toll-core`.
- **Unavailable is not zero.** Use `Metric::Unavailable` for metrics you cannot read.
- `unsafe` code is forbidden in this workspace.

## Development

```sh
cargo fmt --all
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo deny check            # install with: cargo install cargo-deny --locked
```

Tests must run without a GPU. Hardware-specific behaviour belongs behind the mock backend, or in clearly
marked tests that skip when the hardware is missing. Never claim a test passed if it did not run.

## Pull requests

- Keep PRs focused, and include tests for new behaviour and for every bug fix.
- Update `CHANGELOG.md` under "Unreleased".
- Record significant design changes as an ADR in `docs/adr/`.
- New dependencies need a reason in the PR description: maintenance status, licence and why std or an existing
  dependency isn't enough. `cargo deny` must pass.

## Licence

By contributing, you agree that your contributions are licensed under Apache-2.0.
