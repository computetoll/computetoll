# ADR 0004: Identity is verified only through the owner's trust store (v0.1)

- Status: accepted (v0.1.0)

## Decision

A request carries a claimed `requester.id` and an optional `claimed_category`. The broker treats a requester
as verified only if the owner listed that id in `identities.yaml`, and the category used by policy comes
from that entry. Claimed categories are stored for audit and never used for decisions.

## Consequences

This matches v0.1's threat model (no remote clients). Before any remote transport exists, verification must
move to cryptographic credentials (for example Ed25519-signed requester keys), because a bare id is a
bearer name.
