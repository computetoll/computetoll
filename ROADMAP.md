# Roadmap

| Version | Milestone | Scope | Status |
|---|---|---|---|
| 0.1.0 | Compute sovereignty | Discovery (mock + NVML), policies, verified identities, simulated quotes, leases, metering, mock payments, audit | ✅ released (0.1.1 security update) |
| 0.2.0 | Local observability | Daemon on an authenticated local socket, live telemetry sampling, process attribution, CPU/RAM backend, monotonic metering | next |
| 0.3.0 | Consumer interface | Browser extension (Native Messaging), desktop dashboard | planned |
| 0.4.0 | Compute commerce | Optional real payment adapters (bring your own account; OS credential storage) | planned |
| 0.5.0 | AI interoperability | MCP server (`list_resources`, `get_resource_status`, `request_compute_quote`, `get_lease_status`, `request_compute_authorization`, `revoke_lease`), Python SDK, REST | planned |
| 0.6.0 | Controlled compute | Isolated, authorised execution (containers/VMs, MIG where available) | planned |
| 0.7.0 | Resource governance | Supported platform enforcement (cgroups, MIG, OS policies), with no driver hooks | planned |
| 1.0.0 | Open compute standard | Stable protocol and integrations, signed offers and credentials | planned |

Hardware backends planned beyond NVIDIA: AMD SMI/ROCm, Apple Silicon telemetry, Intel Level Zero, WebGPU.

Deferred until there is a clear, safe design: arbitrary remote execution, a marketplace, distributed
scheduling, and kernel-level enforcement.
