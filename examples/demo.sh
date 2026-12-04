#!/usr/bin/env bash
# Compute Toll v0.1 walkthrough. Runs in a throwaway directory with mock
# hardware and mock payments: nothing is executed and no money moves.
#
#   ./examples/demo.sh                 # uses target/release or cargo run
#   CT=/path/to/compute-toll ./examples/demo.sh
set -euo pipefail

if [[ -z "${CT:-}" ]]; then
  if [[ -x target/release/compute-toll ]]; then CT=target/release/compute-toll
  else cargo build --quiet --release -p compute-toll; CT=target/release/compute-toll; fi
fi
export COMPUTE_TOLL_HOME="$(mktemp -d)"
trap 'rm -rf "$COMPUTE_TOLL_HOME"' EXIT

step() { printf '\n\033[1m$ compute-toll %s\033[0m\n' "$*"; "$CT" "$@"; }
lease_id() { grep -o 'ls_[a-f0-9]*' | head -1; }

step init --simulate
step devices
step simulate-request --duration 60m --requester acme-ai      # DENY: sharing is off by default

step policy set pricing.gpu_hour 5.00
step policy set sharing.enabled true
step policy set pricing.enabled true
step identities add lab.example.edu --category verified_academic
step identities add acme-ai --category verified_commercial
step identities add makerspace --category verified_community

step quote --duration 30m --requester acme-ai

echo; echo "== The four decisions =="
step simulate-request --duration 30m --requester lab.example.edu
step simulate-request --duration 30m --requester makerspace
step simulate-request --duration 30m --requester stranger --claim-category verified_academic

echo; echo "== A paid lease, 30 minutes at USD 5.00/h =="
ID=$("$CT" simulate-request --duration 60m --requester acme-ai | tee /dev/stderr | lease_id)
step leases accept "$ID"
step leases start "$ID"
step leases complete "$ID" --elapsed 30m
step leases receipt "$ID"

echo; echo "== Approval, then revocation =="
ID=$("$CT" simulate-request --duration 2h --requester makerspace | lease_id)
step leases approve "$ID"
step leases accept "$ID"
step revoke "$ID" --reason "owner needs the GPU"

step leases list
step audit list --limit 10
step audit verify
step status
