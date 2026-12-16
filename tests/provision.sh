#!/usr/bin/env bash
# Exercise enrollment without a running daemon, network access or TUN privileges.
set -euo pipefail
vpn=${1:?path to p2p-vpn}
umask 077
tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
export P2P_VPN_CONFIG="$tmp/hub.toml" P2P_VPN_SOCK="$tmp/no-daemon.sock"
cat > "$tmp/hub-settings" <<'TOML'
network.name = "ci"
network.subnet = "10.66.0.0/24"
interface.ip = "10.66.0.1"
topology.role = "hub"
topology.forward_between_spokes = true
discovery.mdns = false
TOML
"$vpn" provision --init --settings "$tmp/hub-settings"
"$vpn" invite > "$tmp/invite"
client=("$vpn" --json --profile laptop provision --invite-file "$tmp/invite")
"${client[@]}" > "$tmp/first"
rm "$tmp/invite"
cat > "$tmp/policy" <<'TOML'
interface.mtu = 1410
discovery.bind_port = 42000
security.require_approval = true
security.firewall.enabled = true
security.firewall.default_policy = "deny"
[[security.firewall.rules]]
action = "allow"
proto = "tcp"
port_start = 443
TOML
"${client[@]}" --settings "$tmp/policy" > "$tmp/second"
cmp "$tmp/first" "$tmp/second"
profile="$tmp/profiles/laptop.toml"
[[ $(stat -c %a "$profile") == 600 ]]
"$vpn" provision --config-file "$profile" --config "$tmp/copy.toml"
cmp "$profile" "$tmp/copy.toml"
python3 - "$profile" <<'PY'
import sys, tomllib
with open(sys.argv[1], 'rb') as f:
    cfg = tomllib.load(f)
assert cfg['network']['name'] == 'ci'
assert cfg['interface']['name'] == 'p2pvpn-laptop'
assert cfg['interface']['mtu'] == 1410
assert cfg['topology']['role'] == 'spoke'
assert cfg['topology']['hubs'] == [cfg['peers'][0]['endpoint_id']]
assert cfg['security']['require_approval']
assert cfg['security']['firewall']['rules'][0]['port_start'] == 443
assert cfg['discovery']['bind_port'] == 42000
PY
expect_failure() {
  if "$vpn" provision "$@" > "$tmp/log" 2>&1; then
    echo "unexpected successful provisioning: $*" >&2
    exit 1
  fi
}
expect_failure --init --invite-file "$tmp/invite"
expect_failure --config "$tmp/new.toml"
printf 'invalid\n' > "$tmp/invite"
expect_failure --config "$tmp/new.toml" --invite-file "$tmp/invite"
[[ ! -e $tmp/new.toml ]]
for invalid in 'interface.mtu = 18' 'interface.ip = "10.66.0.1"' 'discovery.mdsn = false' 'network.secret_key_hex = "not-public"'; do
  printf '%s\n' "$invalid" > "$tmp/bad"
  expect_failure --config "$profile" --settings "$tmp/bad"
  cmp "$profile" "$tmp/copy.toml"
done
