# Privacy

Compute Toll is local-first. In v0.1:

- **No network access.** No telemetry, analytics, update checks or cloud account. Nothing is sent anywhere.
- **No hardware information leaves the machine.** Offers carry a random provider id and the resource kind and
  quantity. They do not include device names, serial numbers, UUIDs or telemetry.
- **The audit log records** request ids, requester ids, verification status, verified and claimed categories,
  resource, quantity, duration, the declared purpose (≤ 200 chars), policy decisions and reasons, policy
  digests, quote ids and prices, payment references (simulated), lease transitions, billed time, receipts,
  policy changes and trust-store changes.
- **It never records** prompts, model inputs or outputs, documents, browsing history, credentials, or data about
  unrelated processes.
- **Process attribution:** `devices` shows the PIDs and GPU memory that NVML attributes to each device. This
  is displayed only; it is not stored in the audit log.
- **Retention:** `audit.retention_days` (default 365, minimum 1). `compute-toll audit prune` deletes older events and
  finished leases.
- **File permissions:** config, trust store and database are created owner-only (0600; directories 0700) on Unix.

If a future version adds any network feature, such as remote requesters, signed offers or payment adapters, it
will be off by default and documented here first.
