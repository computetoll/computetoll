# Pricing and metering

Pricing in Compute Toll is set by the owner, it is optional, and it can be explained line by line.
This page describes exactly what v0.1 computes.

## Inputs

| Setting | Default | Meaning |
|---|---|---|
| `pricing.enabled` | `false` | The monetisation switch. When `false`, `require_payment` rules deny with `MONETIZATION_DISABLED`. |
| `pricing.currency` | `USD` | ISO 4217 code. Supported: USD, EUR, GBP, CAD, AUD, CHF, JPY. |
| `pricing.gpu_hour` | `"5.00"` | List price per **reserved** GPU-hour. |
| `pricing.minimum_charge` | `"0.50"` | Floor for completed paid leases. Optional. |
| `rules[].rate` | none | Per-rule override of `gpu_hour`. `allow` rules must be free; `require_payment` rules must not be free. |
| `quotes.ttl` | `15m` | How long a quote can be accepted, and how long an authorised lease has to start. |

Amounts are quoted decimal strings. `gpu_hour: 5.00` without quotes is **rejected**, because YAML would parse
it as a floating-point number.

## Which rate applies

1. The first matching rule decides.
2. `allow` → free.
3. `require_payment` → `rule.rate`, or `pricing.gpu_hour` if the rule has no rate.
4. `require_approval` → `rule.rate` if one is set, otherwise free.
5. A non-zero rate while `pricing.enabled: false` → **deny**.

## The quote

```
estimate   = round(rate × quantity × duration_ms / 3,600,000)
estimate   = max(estimate, minimum_charge)        # paid quotes only
max_charge = estimate
```

Rounding happens once, to the currency's minor unit, half away from zero. All arithmetic uses exact decimals
(`rust_decimal`), and results are stored as integer minor units (cents).

If the request carries `max_budget` and `max_charge` exceeds it, the request is denied with `BUDGET_EXCEEDED`.
A budget in a different currency is denied with `CURRENCY_MISMATCH`.

## The bill

The MVP bills **reserved wall-clock time**: the time from `leases start` until completion or revocation, capped
at the quoted duration.

| How the lease ended | Billed time | Minimum charge |
|---|---|---|
| `leases complete` | elapsed, capped at the quoted duration | applies |
| Reserved time ran out (automatic) | the full quoted duration | applies |
| Owner `revoke` while active | elapsed | **waived** |
| `revoke` before `start` | nothing; the payment hold is cancelled | n/a |

The charge can never exceed the quote's `max_charge`.

### Worked examples (USD 5.00/GPU-hour, minimum 0.50)

| Lease | Calculation | Charge |
|---|---|---|
| 1 GPU, 60m | 5.00 × 1 × 60/60 | **5.00** |
| 1 GPU, 30m | 5.00 × 1 × 30/60 | **2.50** |
| 2 GPUs, 30m | 5.00 × 2 × 30/60 | **5.00** |
| 1 GPU, 1m, completed | 0.0833 → 0.08, raised to the minimum | **0.50** |
| 1 GPU, 1m, revoked by owner | 0.0833 → 0.08, no minimum | **0.08** |
| 1 GPU, quoted 30m, ran 90m | capped at 30m | **2.50** |
| JPY 750/hour, 30m | 375 (no minor unit) | **JPY 375** |

## Where elapsed time comes from

Each receipt records `elapsed_source`:

- `simulated`: you passed `--elapsed` (demos and tests).
- `wall_clock`: the difference between the UTC timestamps of `start` and `complete`. The v0.1 CLI is not a
  long-running process, so it cannot use a monotonic clock across commands. A system clock change between
  the two commands would affect this value.
- `full_reservation`: the reservation ran out and the lease was closed automatically.
- `monotonic`: reserved for the v0.2 daemon, which measures elapsed time in-process with a monotonic clock.

## What is *not* billed (yet)

Observed utilisation, energy, memory and fractional sharing are not billed. Sampled utilisation is not a
precise measure of execution time, and v0.1 cannot enforce a fractional allocation. Any future metering mode
will be opt-in and will be labelled in quotes and receipts.

## Payments

v0.1 ships two adapters:

- `none` (default): paid quotes cannot be accepted (`PAYMENTS_DISABLED`). Free leases work.
- `mock`: a **simulated** authorisation (hold for `max_charge`) and capture (actual bill). Every record is
  labelled `simulated: true`. Set `payments.mock_outcome: decline` to test failure paths.

A compute request never creates an enforceable debt. Real adapters (Stripe, Shopify, webhooks) are planned for
v0.4. They will be optional, you will bring your own account, and secrets will be kept in OS credential
storage, never in config files.
