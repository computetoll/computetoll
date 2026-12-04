# Protocol (version 1)

Transport-independent JSON messages. In v0.1 they are exchanged in-process through the CLI.

```
discovery → request → identity verification → policy → quote (offer) → explicit acceptance
          → payment authorisation (if required) → lease → metering → completion | revocation → receipt
```

## Request

```json
{
  "version": 1,
  "id": "req_example_1",
  "requester": { "id": "acme-ai", "claimed_category": "verified_commercial" },
  "resource": "gpu",
  "quantity": 1,
  "duration": "45m",
  "purpose": "fine-tuning",
  "max_budget": { "amount": "10.00", "currency": "USD" },
  "nonce": "a-unique-random-string-16-to-128-chars",
  "expires_at": "2026-12-03T20:00:00Z"
}
```

| Field | Rules |
|---|---|
| `version` | Must be `1`. |
| `id` | 1–128 chars `[A-Za-z0-9_-]`. Idempotency key: the same id with the same body returns the original result; the same id with a different body is rejected with `CONFLICT`. |
| `requester.id` | 1–128 chars `[A-Za-z0-9._:@-]`. Verified only if present in the owner's trust store. |
| `requester.claimed_category` | Optional, 1–64 chars `[A-Za-z0-9_.:-]`. Recorded for audit. **Never used for decisions.** |
| `resource` | `gpu` (the only leasable resource in v0.1). |
| `quantity` | 1–64 whole devices. |
| `duration` | `1s`–`30d`. |
| `purpose` | Optional, ≤ 200 chars; control and bidirectional-override characters are rejected. Self-declared and unverified. |
| `max_budget` | Optional. A quote with a higher `max_charge` is denied. |
| `nonce` | 16–128 chars. A nonce that was already used is rejected with `REPLAY`. |
| `expires_at` | Must be in the future, and no more than 1 hour ahead. |

Unknown fields are rejected. Request documents larger than 64 KiB are refused.

## Offer (quote)

```json
{
  "version": 1,
  "id": "qt_…",
  "request_id": "req_…",
  "provider_id": "prov_…",
  "resource": { "kind": "gpu", "quantity": 1, "allocation": "exclusive_whole_device" },
  "terms": {
    "currency": "USD", "rate_per_hour": "5.00", "unit": "gpu_hour_reserved",
    "quantity": 1, "duration_secs": 3600,
    "estimate":   { "currency": "USD", "minor_units": 500, "amount": "5.00" },
    "max_charge": { "currency": "USD", "minor_units": 500, "amount": "5.00" },
    "minimum_charge": { "currency": "USD", "minor_units": 50, "amount": "0.50" }
  },
  "expires_at": "…",
  "conditions": ["Billing basis: reserved wall-clock time …", "…"],
  "policy_version": 1,
  "policy_digest": "sha256 hex of the canonical policy",
  "signature": null,
  "simulated": true
}
```

The `provider_id` is random and generated at `init`. Offers do not disclose device models, serial numbers or
telemetry. In v0.1 offers are **unsigned** (`signature: null`); Ed25519-signed offers are planned for when
offers leave the machine.

## Receipt

Includes the lease, request and offer ids, `ended_by` (`completed` | `revoked_by_owner`), `elapsed_source`, the
full bill (authorised, elapsed and billed time; time charge; whether the minimum applied; amount) and a payment
summary. In v0.1 it is always `simulated: true`.

## Lease states

```
requested ─► denied
    ├─► awaiting_approval ─► quoted | denied | expired | revoked
    └─► quoted ─► awaiting_payment ─► authorized | failed | expired | revoked
           └────────────────────────► authorized (free)
authorized ─► active | revoked | expired
active ─► completed | revoked | failed
```

Terminal: `denied`, `completed`, `revoked`, `expired`, `failed`. `accept` re-evaluates the current policy (and
refuses if it now denies or now requires an approval the lease never got); `start` re-evaluates it again for the
actual interval on the lease's own devices. An approval request expires after 24h. A
quote expires after `quotes.ttl`. An authorised lease that is not started within `quotes.ttl` expires. An
active lease completes automatically when its reserved duration ends.

## HTTP 402

A future HTTP binding may return `402 Payment Required` for `PAYMENT_REQUIRED`. That status code is one way to
represent the decision. It is not a payment protocol and does not establish interoperability with any
particular payment system.

## Error codes

`NOT_INITIALIZED`, `INVALID_CONFIG`, `INVALID_POLICY`, `INVALID_REQUEST`, `NOT_FOUND`, `INVALID_TRANSITION`,
`CONFLICT`, `REPLAY`, `REQUEST_EXPIRED`, `QUOTE_EXPIRED`, `CAPACITY_EXHAUSTED`, `POLICY_REFUSED`, `PAYMENT_DECLINED`,
`PAYMENTS_DISABLED`, `HARDWARE`, `STORAGE`, `IO`, `INTERNAL`.

Decision reason codes include `SHARING_DISABLED`, `IDENTITY_UNVERIFIED`, `RULE_MATCHED`, `NO_MATCHING_RULE`,
`RESOURCE_UNSUPPORTED`, `RESOURCE_DISABLED`, `INSUFFICIENT_DEVICES`, `CAPACITY_EXHAUSTED`,
`DURATION_EXCEEDS_LIMIT`, `OUTSIDE_SCHEDULE`, `OWNER_RESERVED`, `DEVICE_BUSY`, `DEVICE_TOO_HOT`,
`METRIC_UNAVAILABLE`, `MONETIZATION_DISABLED`, `BUDGET_EXCEEDED`, `CURRENCY_MISMATCH` and `PRICING_ERROR`.
