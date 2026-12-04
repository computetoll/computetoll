# Policy reference (version 1)

The policy lives in `compute-toll.yaml`. It is validated on every load. Unknown keys, unsupported versions and
contradictions are errors, and an invalid edit is never written to disk.

```yaml
version: 1
sharing:
  enabled: false                  # master switch; false denies everything
  default_decision: deny          # deny | require_approval  (allow is intentionally unsupported)
  require_verified_identity: true
resources:
  gpu:
    enabled: true
    idle_only: true               # offer only devices at or below the utilisation threshold
    max_utilization_percent: 40   # required when idle_only is true
    max_temperature_celsius: 75
    max_concurrent_leases: 1
    max_lease_duration: 8h
    schedule:                     # optional
      timezone: local             # local | utc
      allowed:                    # empty = any time
        - { days: [mon, tue, wed, thu, fri], start: "22:00", end: "07:00" }
        - { days: [sat, sun], start: "00:00", end: "00:00" }   # start == end means 24h
      reserved:                   # times you keep for yourself
        - { days: [fri], start: "18:00", end: "23:00" }
pricing:
  enabled: false                  # the monetisation switch
  currency: USD
  gpu_hour: "5.00"
  minimum_charge: "0.50"
quotes:
  ttl: 15m
rules:                            # first match wins
  - name: academic-research
    requester_category: verified_academic
    decision: allow
    rate: "0.00"
  - name: commercial-ai
    requester_category: verified_commercial
    decision: require_payment     # uses pricing.gpu_hour unless `rate` is set
  - name: community
    requester_category: verified_community
    decision: require_approval
  - name: unknown
    decision: deny
```

## Rule conditions

All conditions on a rule must match. A rule with no conditions matches everything, and any rule after it is
rejected as unreachable.

| Condition | Matches |
|---|---|
| `requester_category` | The **verified** category from the trust store. Self-asserted categories never match. |
| `requester_id` | A verified requester id. |
| `purposes` | The declared purpose (case-insensitive). Purpose is self-declared and not verified. |
| `resource` | `gpu` |
| `max_duration` | Requests at or below this duration. |

## Evaluation order

1. `sharing.enabled` false → `SHARING_DISABLED`
2. Unverified and `require_verified_identity` → `IDENTITY_UNVERIFIED`
3. First matching rule; if none matches, `default_decision`. A `deny` rule stops here.
4. Resource enabled and supported; `max_lease_duration`; `max_concurrent_leases`
5. Schedule: the whole lease must fit inside the merged allowed windows and must not overlap a reserved window
6. Devices: not already reserved; utilisation ≤ threshold (if `idle_only`); temperature ≤ limit. An
   **unavailable metric makes the device ineligible**, because idleness that cannot be confirmed is not
   treated as idleness.
7. Price, monetisation switch and budget

Identical inputs always produce identical decisions.

## Validation errors (examples)

- `version` other than 1
- a price given as a number instead of a quoted string
- an `allow` rule with a non-zero rate; a `require_payment` rule with a zero effective rate; a `deny` rule with a rate
- `idle_only: true` without `max_utilization_percent`; utilisation outside 0–100; temperature outside 1–120
- duplicate or empty rule names; unreachable rules; empty `purposes`
- `minimum_charge` more precise than the currency allows
- bad schedule times (`HH:MM` required)

## Intent vs enforcement

The policy states your terms. In v0.1 those terms bind only clients that ask the broker. A program that never
asks can still use your GPU. See [architecture.md](architecture.md).

## Time zones

`timezone: local` uses the machine's system time zone (IANA rules, daylight saving aware). Both ends of a
lease are converted from absolute time, so a lease that crosses a DST change is checked against the correct
local clock times. `timezone: utc` ignores the local zone.
