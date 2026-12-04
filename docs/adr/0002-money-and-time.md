# ADR 0002: Money, time and dependency choices

- Status: accepted (v0.1.0)

## Money

Money is stored as integer minor units (`i64`) with an ISO 4217 currency. Prices and rates are parsed from
strings into `rust_decimal::Decimal`. Deserialising a number into an amount is rejected, so a YAML `5.00`
cannot become a float. Rounding happens once per bill, half away from zero, to the minor unit.

## Time

UTC instants use `jiff::Timestamp`; schedules use `jiff` civil time with IANA time zones. During v0.1
development `chrono` was replaced after `cargo deny` reported RUSTSEC-2026-0543 (chrono unmaintained, no fixed
version). `jiff` 1.x is stable, maintained, MIT/Unlicense, and handles DST correctly for local schedules.
The clock is injected (`Clock` trait) so that every expiry is tested deterministically.

## YAML

`serde_yaml` is deprecated. We use `serde_yaml_ng` (MIT), a maintained fork with the same API. It is used
only for owner-authored config files, never for untrusted network input; protocol messages are JSON.

## Storage

SQLite through `rusqlite` with the `bundled` feature, so there is no system-library dependency. WAL mode;
`BEGIN IMMEDIATE` plus compare-and-swap on lease state prevents double transitions across processes.
