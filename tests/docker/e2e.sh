#!/usr/bin/env bash
# Two-container end-to-end test: node-a creates a network, node-b joins with the
# live invite, then node-a SSHes into node-b over the VPN virtual IP.
# Uses only the scriptable CLI (`--json`, `config set`, `wait`), no UI.
#
# Usage (repo root): tests/docker/e2e.sh   [KEEP=1 to leave containers running]
set -euo pipefail

IMAGE=${IMAGE:-p2p-vpn-e2e}
NET=p2pvpn-e2e
CFG=/etc/p2p-vpn/config.toml
SOCK=/run/p2p-vpn.sock

log() { printf '\n\033[1;34m== %s\033[0m\n' "$*"; }
in_a() { docker exec pvpn-a "$@"; }
in_b() { docker exec pvpn-b "$@"; }
json_field() { sed -n "s/^ *\"$1\": \"\{0,1\}\([^\",]*\)\"\{0,1\},\{0,1\}$/\1/p" | head -1; }

cleanup() {
  if [[ ${KEEP:-0} != 1 ]]; then
    docker rm -f pvpn-a pvpn-b >/dev/null 2>&1 || true
    docker network rm "$NET" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT
cleanup

log "starting containers"
docker network create "$NET" >/dev/null
for n in a b; do
  docker run -d --name "pvpn-$n" --hostname "node-$n" --network "$NET" \
    --cap-add NET_ADMIN --device /dev/net/tun "$IMAGE" sleep infinity >/dev/null
done

start_daemon() { # container
  docker exec -d "$1" sh -c "RUST_LOG=info,iroh=warn p2p-vpn up --config $CFG --control-sock $SOCK >/var/log/p2p-vpn.log 2>&1"
}

log "node-a: init + config via CLI"
in_a p2p-vpn --json init --config "$CFG" --name e2e --hostname node-a
in_a p2p-vpn config set --config "$CFG" discovery.bind_port=41641 interface.mtu=1380
start_daemon pvpn-a
in_a p2p-vpn wait --peers 0 --timeout 30 --control-sock "$SOCK"

log "node-a: live invite"
TOKEN=$(in_a p2p-vpn --json invite --config "$CFG" --control-sock "$SOCK" | json_field invite)
echo "${TOKEN:0:60}..."

log "node-b: join + up"
in_b p2p-vpn --json join "$TOKEN" --config "$CFG" --hostname node-b
start_daemon pvpn-b

log "waiting for the mesh"
in_b p2p-vpn wait --peer node-a --timeout 90 --control-sock "$SOCK"
in_a p2p-vpn wait --peer node-b --timeout 90 --control-sock "$SOCK"
A_IP=$(in_a p2p-vpn config get --config "$CFG" interface.ip)
B_IP=$(in_b p2p-vpn config get --config "$CFG" interface.ip)
echo "node-a=$A_IP node-b=$B_IP"
in_a p2p-vpn status --control-sock "$SOCK"

log "ping over the tunnel"
in_a ping -c 3 -W 2 "$B_IP"

log "sshd on node-b, key from node-a"
in_b ssh-keygen -A >/dev/null
in_a ssh-keygen -q -t ed25519 -N '' -f /root/.ssh/id_ed25519
PUB=$(in_a cat /root/.ssh/id_ed25519.pub)
in_b sh -c "mkdir -p /root/.ssh && chmod 700 /root/.ssh && echo '$PUB' > /root/.ssh/authorized_keys && chmod 600 /root/.ssh/authorized_keys"
# Listen only on the VPN address: SSH can succeed solely through the tunnel.
in_b /usr/sbin/sshd -o ListenAddress="$B_IP" -o PasswordAuthentication=no

SSH=(ssh -o StrictHostKeyChecking=no -o UserKnownHostsFile=/dev/null -o LogLevel=ERROR -o ConnectTimeout=10 "root@$B_IP")

log "ssh node-a -> node-b over $B_IP"
OUT=$(in_a "${SSH[@]}" 'echo "hello from $(hostname)"; ip -br addr show p2pvpn0')
echo "$OUT"
grep -q "hello from node-b" <<<"$OUT"

log "bulk transfer: 64 MiB through ssh"
in_a sh -c "dd if=/dev/urandom of=/tmp/blob bs=1M count=64 status=none"
LOCAL_SUM=$(in_a sh -c "sha256sum < /tmp/blob")
REMOTE_SUM=$(in_a sh -c "${SSH[*]} 'sha256sum' < /tmp/blob")
echo "local  $LOCAL_SUM"; echo "remote $REMOTE_SUM"
[[ "$LOCAL_SUM" == "$REMOTE_SUM" ]]
in_a bash -c "time (dd if=/dev/zero bs=1M count=64 status=none | ${SSH[*]} 'cat > /dev/null')"

log "path + counters"
in_a p2p-vpn --json status --control-sock "$SOCK" | grep -E '"(hostname|state|path|rtt_ms|tx_bytes|rx_bytes)"'
in_b p2p-vpn peer list --config "$CFG" --control-sock "$SOCK"

log "PASS"
