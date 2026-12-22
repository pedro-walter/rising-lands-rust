#!/bin/bash
# Start-up script of a cloud worker VM (tools/rlq/rlq.py): runs worker.py until it has been idle for a while, then
# deletes the VM. The VM also has a hard --max-run-duration.
MD=http://metadata.google.internal/computeMetadata/v1
md() { curl -sf -H 'Metadata-Flavor: Google' "$MD/$1"; }
NAME=$(md instance/name); ZONE=$(md instance/zone | awk -F/ '{print $4}'); PROJECT=$(md project/project-id)

mkdir -p /var/rlq/root
md instance/attributes/rlq-worker >/var/rlq/worker.py
export HOME=/root PATH=/opt/cargo/bin:$PATH CARGO_HOME=/opt/cargo RUSTUP_HOME=/opt/rustup CARGO_NET_OFFLINE=true
ulimit -n 65536
python3 -I /var/rlq/worker.py serve /var/rlq/root "$(md instance/attributes/bucket)" "$NAME" "$(md instance/attributes/idle)"

TOKEN=$(md instance/service-accounts/default/token | sed 's/.*"access_token":"\([^"]*\)".*/\1/')
curl -s -X DELETE -H "Authorization: Bearer $TOKEN" \
  "https://compute.googleapis.com/compute/v1/projects/$PROJECT/zones/$ZONE/instances/$NAME" >/dev/null || poweroff
