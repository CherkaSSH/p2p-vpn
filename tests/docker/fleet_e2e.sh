#!/usr/bin/env bash
# Six-container fleet test: two hub-and-spoke networks, a lazy spoke, a node on
# both networks (one multi-mesh `up` process), hub-to-hub merge and a graceful
# drain unmerge that keeps an in-flight TCP transfer intact.
#
#   pvpn-hub1  hub-1     hub of mesh-one (10.111.0.0/20)
#   pvpn-s1a   spoke-1a  spoke of hub-1
#   pvpn-s1b   spoke-1b  lazy spoke of hub-1 (idle disconnect 4s)
#   pvpn-hub2  hub-2     hub of mesh-two (10.112.0.0/20)
#   pvpn-s2a   spoke-2a  spoke of hub-2
#   pvpn-multi multi     spoke of hub-1 (profile m1) and hub-2 (profile m2)
#
# Uses only the scriptable CLI; parses JSON with grep/sed (no jq/python in the image).
# Usage (repo root): tests/docker/fleet_e2e.sh   [KEEP=1 to leave containers running]
set -Eeuo pipefail

IMAGE=${IMAGE:-p2p-vpn-e2e}
NET=p2pvpn-fleet
KEEP=${KEEP:-0}
CFG=/etc/p2p-vpn/config.toml
SOCK=/run/p2p-vpn.sock
M1_SOCK=/run/p2p-vpn-m1.sock
M2_SOCK=/run/p2p-vpn-m2.sock
CONTAINERS=(pvpn-hub1 pvpn-s1a pvpn-s1b pvpn-hub2 pvpn-s2a pvpn-multi)
DISCOVERY=(discovery.disable_relays=true discovery.pkarr_dns=false discovery.mdns=false)
PAYLOAD_BYTES=$((12 * 1024 * 1024))

log() { printf '\n\033[1;34m== %s\033[0m\n' "$*"; }
pass() { printf '\033[1;32mPASS\033[0m %s\n' "$*"; }
ex() { local c=$1; shift; docker exec "$c" "$@"; }
pv() { local c=$1; shift; docker exec "$c" p2p-vpn "$@"; }
# Background job body: its own failure is the caller's `wait` status, not an ERR dump.
job() { trap - ERR; "$@"; }
json_field() { sed -n "s/^ *\"$1\": \"\{0,1\}\([^\",]*\)\"\{0,1\},\{0,1\}$/\1/p" | head -1; }
lan_ip() { docker inspect -f "{{(index .NetworkSettings.Networks \"$NET\").IPAddress}}" "$1"; }

DUMPED=0
dump_logs() {
  [[ $DUMPED == 1 ]] && return
  DUMPED=1
  local c s
  for c in "${CONTAINERS[@]}"; do
    docker inspect "$c" >/dev/null 2>&1 || continue
    printf '\n\033[1;33m---- %s: daemon log (tail) ----\033[0m\n' "$c" >&2
    docker exec "$c" sh -c 'tail -n 80 /var/log/p2p-vpn.log 2>/dev/null' >&2 || true
    printf '\033[1;33m---- %s: status / interfaces / routes ----\033[0m\n' "$c" >&2
    for s in $SOCK $M1_SOCK $M2_SOCK; do
      docker exec "$c" test -S "$s" 2>/dev/null || continue
      docker exec "$c" p2p-vpn status --control-sock "$s" >&2 || true
      docker exec "$c" p2p-vpn hub status --control-sock "$s" >&2 || true
    done
    docker exec "$c" ip -br addr >&2 || true
    docker exec "$c" ip route >&2 || true
  done
}
fail() {
  printf '\n\033[1;31mFAIL: %s\033[0m\n' "$*" >&2
  dump_logs
  exit 1
}
on_err() { printf '\n\033[1;31mERROR: line %s: %s (exit %s)\033[0m\n' "$1" "$2" "$3" >&2; dump_logs; }
trap 'on_err "$LINENO" "$BASH_COMMAND" "$?"' ERR

cleanup() {
  [[ -n ${SENDER_PID:-} ]] && kill "$SENDER_PID" 2>/dev/null || true
  if [[ $KEEP != 1 ]]; then
    docker rm -f "${CONTAINERS[@]}" >/dev/null 2>&1 || true
    docker network rm "$NET" >/dev/null 2>&1 || true
  fi
}
trap cleanup EXIT
KEEP=0 cleanup

# Runs CMD... until it succeeds or TIMEOUT seconds pass.
wait_until() { # timeout description cmd...
  local deadline=$((SECONDS + $1)) desc=$2
  shift 2
  until "$@"; do
    if ((SECONDS >= deadline)); then fail "timed out: $desc"; fi
    sleep 0.5
  done
}

# Fixed-string match of an IPv4 address not embedded in a longer number.
has_ip() { # text ip
  grep -qE "(^|[^0-9.])${2//./\\.}([^0-9]|$)" <<<"$1"
}

status_json() { pv "$1" --json status --control-sock "$2"; }
hub_json() { pv "$1" --json hub status --control-sock "$SOCK"; }
connected_count() { status_json "$1" "$2" | grep -c '"state": "connected"' || true; }
peer_count() { grep -c '"counters":' <<<"$1" || true; }
pipe_count() { hub_json "$1" | grep -c '"active_flows":' || true; }
has_direct_addrs() { ! status_json "$1" "$2" | grep -q '"direct_addrs": \[\]'; }
connected_is() { [[ $(connected_count "$1" "$2") == "$3" ]]; }
pipe_state_is() { # container state
  local j
  j=$(hub_json "$1")
  [[ $(grep -c '"active_flows":' <<<"$j" || true) == 1 ]] && grep -q "\"state\": \"$2\"" <<<"$j"
}
pending_from() { # container hostname: listed in pending_merges, no pipes yet
  local j
  j=$(hub_json "$1")
  grep -q '"requested_at_ms":' <<<"$j" && grep -q "\"hostname\": \"$2\"" <<<"$j" \
    && grep -q '"pipes": \[\]' <<<"$j"
}
no_pipes() { [[ $(pipe_count "$1") == 0 ]]; }
route_has() { ex "$1" ip route | grep -q "$2"; }
route_lacks() { ! route_has "$@"; }
pings() { ex "$1" ping -c "${3:-3}" -W 2 "$2" >/dev/null; }
ping_fails() { ! ex "$1" ping -c 2 -W 1 "$2" >/dev/null 2>&1; }

start_daemon() { # container [up args...]
  local c=$1
  shift
  local args="${*:---config $CFG --control-sock $SOCK}"
  docker exec -d "$c" sh -c "RUST_LOG=info,iroh=warn p2p-vpn up $args >/var/log/p2p-vpn.log 2>&1"
}

# Spoke-1a must know hub-1 alone and none of the identifiers passed as LEAKS.
assert_spoke_private() { # stage leak...
  local stage=$1 j n leak
  shift
  j=$(status_json pvpn-s1a "$SOCK")
  n=$(peer_count "$j")
  [[ $n == 1 ]] || fail "$stage: spoke-1a knows $n peers, expected only hub-1"
  grep -q '"hostname": "hub-1"' <<<"$j" || fail "$stage: spoke-1a's only peer is not hub-1"
  for leak in "$@"; do
    if [[ $leak == *.*.*.* ]]; then
      if has_ip "$j" "$leak"; then fail "$stage: spoke-1a status leaks IP $leak"; fi
    elif grep -qF -- "$leak" <<<"$j"; then
      fail "$stage: spoke-1a status leaks endpoint ID $leak"
    fi
  done
  pass "$stage: spoke-1a knows only hub-1; no endpoint ID, virtual IP or LAN IP of other members"
}

# ---------------------------------------------------------------------------
log "starting 6 containers on $NET"
docker network create "$NET" >/dev/null
declare -A HOST=([pvpn-hub1]=hub-1 [pvpn-s1a]=spoke-1a [pvpn-s1b]=spoke-1b
  [pvpn-hub2]=hub-2 [pvpn-s2a]=spoke-2a [pvpn-multi]=multi)
for c in "${CONTAINERS[@]}"; do
  docker run -d --name "$c" --hostname "${HOST[$c]}" --network "$NET" \
    --cap-add NET_ADMIN --device /dev/net/tun "$IMAGE" sleep infinity >/dev/null
done
declare -A LAN
for c in "${CONTAINERS[@]}"; do LAN[$c]=$(lan_ip "$c"); done
for c in "${CONTAINERS[@]}"; do echo "$c ${HOST[$c]} lan=${LAN[$c]}"; done

# ---------------------------------------------------------------------------
log "1. hub-1 (mesh-one) and hub-2 (mesh-two)"
init_hub() { # container name subnet hostname
  local out
  out=$(pv "$1" --json init --config "$CFG" --name "$2" --subnet "$3" --role hub --hostname "$4" --no-mdns)
  echo "$out" >&2
  pv "$1" config set --config "$CFG" "${DISCOVERY[@]}" topology.drain_idle_secs=5 >&2
  json_field endpoint_id <<<"$out"
}
HUB1_ID=$(init_hub pvpn-hub1 mesh-one 10.111.0.0/20 hub-1)
HUB2_ID=$(init_hub pvpn-hub2 mesh-two 10.112.0.0/20 hub-2)
start_daemon pvpn-hub1
start_daemon pvpn-hub2
for c in pvpn-hub1 pvpn-hub2; do
  pv "$c" wait --peers 0 --timeout 30 --control-sock "$SOCK" >/dev/null
  wait_until 20 "$c direct addresses" has_direct_addrs "$c" "$SOCK"
  status_json "$c" "$SOCK" | grep -q '"role": "hub"' || fail "$c is not running as hub"
done
HUB1_IP=$(pv pvpn-hub1 config get --config "$CFG" interface.ip)
HUB2_IP=$(pv pvpn-hub2 config get --config "$CFG" interface.ip)
pass "hub-1 up at $HUB1_IP, hub-2 up at $HUB2_IP"

# ---------------------------------------------------------------------------
log "2. spokes and the multi-mesh node join"
TOK1=$(pv pvpn-hub1 --json invite --config "$CFG" --control-sock "$SOCK" | json_field invite)
TOK2=$(pv pvpn-hub2 --json invite --config "$CFG" --control-sock "$SOCK" | json_field invite)
[[ -n $TOK1 && -n $TOK2 ]] || fail "could not mint live hub invites"
echo "hub-1 invite ${TOK1:0:48}..."
echo "hub-2 invite ${TOK2:0:48}..."

join_cfg() { # container token hostname [extra join args...] -> endpoint id
  local c=$1 tok=$2 host=$3 out
  shift 3
  out=$(pv "$c" --json join "$tok" --config "$CFG" --hostname "$host" "$@")
  echo "$out" >&2
  json_field endpoint_id <<<"$out"
}
S1A_ID=$(join_cfg pvpn-s1a "$TOK1" spoke-1a)
S1B_ID=$(join_cfg pvpn-s1b "$TOK1" spoke-1b --lazy)
S2A_ID=$(join_cfg pvpn-s2a "$TOK2" spoke-2a)
for c in pvpn-s1a pvpn-s1b pvpn-s2a; do pv "$c" config set --config "$CFG" "${DISCOVERY[@]}" >/dev/null; done
pv pvpn-s1b config set --config "$CFG" topology.idle_disconnect_secs=4 >/dev/null

ROLE=$(pv pvpn-s1a config get --config "$CFG" topology.role)
[[ $ROLE == spoke ]] || fail "spoke-1a role from hub invite is '$ROLE', expected spoke"
pass "spoke-1a auto-configured as spoke from hub-1's invite"
[[ $(pv pvpn-s1b config get --config "$CFG" topology.lazy_connect) == true ]] || fail "spoke-1b is not lazy"

M1_OUT=$(pv pvpn-multi --profile m1 --json join "$TOK1" --hostname multi)
M2_OUT=$(pv pvpn-multi --profile m2 --json join "$TOK2" --hostname multi)
echo "$M1_OUT"; echo "$M2_OUT"
MULTI1_ID=$(json_field endpoint_id <<<"$M1_OUT")
MULTI2_ID=$(json_field endpoint_id <<<"$M2_OUT")
M1_CFG=$(pv pvpn-multi --profile m1 config path)
M2_CFG=$(pv pvpn-multi --profile m2 config path)
pv pvpn-multi --profile m1 config set "${DISCOVERY[@]}" >/dev/null
pv pvpn-multi --profile m2 config set "${DISCOVERY[@]}" >/dev/null

start_daemon pvpn-s1a
start_daemon pvpn-s2a
start_daemon pvpn-multi --config "$M1_CFG" --config "$M2_CFG" --control-sock "$M1_SOCK" --control-sock "$M2_SOCK"
start_daemon pvpn-s1b
pv pvpn-s1b wait --peers 0 --timeout 30 --control-sock "$SOCK" >/dev/null
sleep 2
N=$(connected_count pvpn-s1b "$SOCK")
[[ $N == 0 ]] || fail "lazy spoke-1b has $N connected peers right after start, expected 0"
pass "lazy spoke-1b started with 0 connected peers"

pv pvpn-s1a wait --peer hub-1 --timeout 90 --control-sock "$SOCK" >/dev/null
pv pvpn-hub1 wait --peer spoke-1a --timeout 90 --control-sock "$SOCK" >/dev/null
pv pvpn-s2a wait --peer hub-2 --timeout 90 --control-sock "$SOCK" >/dev/null
pv pvpn-hub2 wait --peer spoke-2a --timeout 90 --control-sock "$SOCK" >/dev/null
pv pvpn-multi wait --peer hub-1 --timeout 90 --control-sock "$M1_SOCK" >/dev/null
pv pvpn-multi wait --peer hub-2 --timeout 90 --control-sock "$M2_SOCK" >/dev/null
pv pvpn-hub1 wait --peer "$MULTI1_ID" --timeout 90 --control-sock "$SOCK" >/dev/null
pv pvpn-hub2 wait --peer "$MULTI2_ID" --timeout 90 --control-sock "$SOCK" >/dev/null
S1A_IP=$(pv pvpn-s1a config get --config "$CFG" interface.ip)
S1B_IP=$(pv pvpn-s1b config get --config "$CFG" interface.ip)
S2A_IP=$(pv pvpn-s2a config get --config "$CFG" interface.ip)
MULTI1_IP=$(pv pvpn-multi --profile m1 config get interface.ip)
MULTI2_IP=$(pv pvpn-multi --profile m2 config get interface.ip)
echo "spoke-1a=$S1A_IP spoke-1b=$S1B_IP spoke-2a=$S2A_IP multi=$MULTI1_IP/$MULTI2_IP"
pass "spoke-1a<->hub-1, spoke-2a<->hub-2, multi<->hub-1 and multi<->hub-2 connected"

# ---------------------------------------------------------------------------
log "3. spoke IP privacy and client isolation"
pings pvpn-s1a "$HUB1_IP"
pass "spoke-1a pings hub-1"
assert_spoke_private "before merge" \
  "$S1B_ID" "$MULTI1_ID" "$MULTI2_ID" "$S1B_IP" "$MULTI1_IP" "${LAN[pvpn-s1b]}" "${LAN[pvpn-multi]}"
ping_fails pvpn-s1a "$S1B_IP" || fail "spoke-1a reached spoke-1b; hub-1 must isolate spokes"
ping_fails pvpn-s1a "$MULTI1_IP" || fail "spoke-1a reached multi; hub-1 must isolate spokes"
pass "spoke-1a cannot reach spoke-1b ($S1B_IP) or multi ($MULTI1_IP)"
HUB1_STATUS=$(pv pvpn-hub1 status --control-sock "$SOCK")
echo "$HUB1_STATUS"
grep -E "^spoke-1a .* direct ${LAN[pvpn-s1a]//./\\.}:" <<<"$HUB1_STATUS" >/dev/null \
  || fail "hub-1 does not see spoke-1a at its LAN address ${LAN[pvpn-s1a]}"
grep -E "^multi .* direct ${LAN[pvpn-multi]//./\\.}:" <<<"$HUB1_STATUS" >/dev/null \
  || fail "hub-1 does not see multi at its LAN address ${LAN[pvpn-multi]}"
pass "hub-1 sees spoke-1a (${LAN[pvpn-s1a]}) and multi (${LAN[pvpn-multi]}) at their real LAN addresses"

# ---------------------------------------------------------------------------
log "4. multi-mesh node"
ADDRS=$(ex pvpn-multi ip -br addr)
echo "$ADDRS"
grep -E "^p2pvpn-m1 .* ${MULTI1_IP//./\\.}/20" <<<"$ADDRS" >/dev/null || fail "p2pvpn-m1 lacks $MULTI1_IP/20"
grep -E "^p2pvpn-m2 .* ${MULTI2_IP//./\\.}/20" <<<"$ADDRS" >/dev/null || fail "p2pvpn-m2 lacks $MULTI2_IP/20"
ex pvpn-multi ip -br link show p2pvpn-m1 | grep -q ',UP' || fail "p2pvpn-m1 is down"
ex pvpn-multi ip -br link show p2pvpn-m2 | grep -q ',UP' || fail "p2pvpn-m2 is down"
job ex pvpn-multi ping -c 3 -W 2 "$HUB1_IP" >/dev/null &
P1=$!
job ex pvpn-multi ping -c 3 -W 2 "$HUB2_IP" >/dev/null &
P2=$!
wait "$P1" || fail "multi cannot ping hub-1"
wait "$P2" || fail "multi cannot ping hub-2"
pass "multi pings hub-1 ($HUB1_IP) and hub-2 ($HUB2_IP) concurrently"
PROFILES=$(pv pvpn-multi profile list)
echo "$PROFILES"
grep -E '^m1 +mesh-one +spoke +10\.111\.0\.0/20 +p2pvpn-m1 ' <<<"$PROFILES" >/dev/null || fail "profile m1 missing"
grep -E '^m2 +mesh-two +spoke +10\.112\.0\.0/20 +p2pvpn-m2 ' <<<"$PROFILES" >/dev/null || fail "profile m2 missing"
pass "profile list shows m1 (mesh-one) and m2 (mesh-two)"

# ---------------------------------------------------------------------------
log "5. lazy spoke-1b: on-demand dial and idle teardown"
N=$(connected_count pvpn-s1b "$SOCK")
[[ $N == 0 ]] || fail "lazy spoke-1b has $N connected peers before any traffic, expected 0"
pass "spoke-1b still has 0 connected peers without traffic"
ex pvpn-s1b ping -c 5 -W 2 "$HUB1_IP" || fail "spoke-1b cannot ping hub-1 on demand"
pass "spoke-1b pings hub-1 (demand dial)"
N=$(connected_count pvpn-s1b "$SOCK")
[[ $N == 1 ]] || fail "spoke-1b has $N connected peers after traffic, expected 1"
status_json pvpn-s1b "$SOCK" | grep -q '"hostname": "hub-1"' || fail "spoke-1b's peer is not hub-1"
pass "spoke-1b has 1 connected peer (hub-1)"
sleep 6
wait_until 4 "spoke-1b idle disconnect" connected_is pvpn-s1b "$SOCK" 0
pass "spoke-1b dropped back to 0 connected peers after idling"
ex pvpn-s1b ping -c 5 -W 2 "$HUB1_IP" || fail "spoke-1b cannot re-dial hub-1"
pass "spoke-1b re-dials hub-1 on demand"

# ---------------------------------------------------------------------------
log "6. hub-to-hub merge (mutual agreement)"
HUB1_TOK=$(pv pvpn-hub1 --json hub token --control-sock "$SOCK" | json_field token)
[[ -n $HUB1_TOK ]] || fail "hub-1 printed no federation token"
echo "hub-1 token ${HUB1_TOK:0:48}..."
pv pvpn-hub2 hub merge "$HUB1_TOK" --control-sock "$SOCK"
wait_until 15 "hub-2 pending on hub-1" pending_from pvpn-hub1 hub-2
pass "hub-1 lists hub-2 as a pending merge with no pipe yet"
ping_fails pvpn-s1a "$S2A_IP" || fail "spoke-1a reached spoke-2a before hub-1 accepted"
pass "spoke-1a cannot reach spoke-2a before acceptance"
pv pvpn-hub1 hub accept hub-2 --control-sock "$SOCK"
wait_until 20 "hub-1 pipe merged" pipe_state_is pvpn-hub1 merged
wait_until 20 "hub-2 pipe merged" pipe_state_is pvpn-hub2 merged
wait_until 20 "spoke-1a route to mesh-two" route_has pvpn-s1a '^10\.112\.0\.0/20 dev .* metric 100'
wait_until 20 "spoke-2a route to mesh-one" route_has pvpn-s2a '^10\.111\.0\.0/20 dev .* metric 100'
pv pvpn-hub1 hub status --control-sock "$SOCK"
ex pvpn-s1a ip route
pass "both hubs report the pipe merged; spoke-1a routes 10.112.0.0/20 (metric 100)"
ROUTE=$(ex pvpn-multi ip route get "$HUB2_IP")
echo "$ROUTE"
grep -q 'dev p2pvpn-m2' <<<"$ROUTE" || fail "multi routes mesh-two via '$ROUTE', expected p2pvpn-m2"
ROUTE=$(ex pvpn-multi ip route get "$HUB1_IP")
grep -q 'dev p2pvpn-m1' <<<"$ROUTE" || fail "multi routes mesh-one via '$ROUTE', expected p2pvpn-m1"
pass "multi keeps its direct routes (mesh-two via p2pvpn-m2, mesh-one via p2pvpn-m1)"
pings pvpn-s1a "$S2A_IP"
pass "spoke-1a pings spoke-2a ($S2A_IP) across the pipe"
assert_spoke_private "after merge" \
  "$S1B_ID" "$MULTI1_ID" "$MULTI2_ID" "$S2A_ID" "$HUB2_ID" "$S1B_IP" "$MULTI1_IP" "$S2A_IP" \
  "${LAN[pvpn-s1b]}" "${LAN[pvpn-multi]}" "${LAN[pvpn-s2a]}" "${LAN[pvpn-hub2]}"

# ---------------------------------------------------------------------------
log "7. graceful drain unmerge during a TCP transfer"
ex pvpn-s1a dd if=/dev/urandom of=/tmp/payload.bin bs=1M count=12 status=none
EXPECTED_SHA=$(ex pvpn-s1a sha256sum /tmp/payload.bin | awk '{print $1}')
echo "payload sha256 $EXPECTED_SHA"
docker exec -d pvpn-s2a sh -c "nc -d -l $S2A_IP 9001 > /tmp/received.bin 2>/tmp/nc9001.err"
docker exec -d pvpn-s2a sh -c "nc -d -l $S2A_IP 9002 > /tmp/blocked.bin 2>/tmp/nc9002.err"
listening() { ex pvpn-s2a ss -ltn | grep -q "$S2A_IP:$1 "; }
wait_until 10 "listener 9001" listening 9001
wait_until 10 "listener 9002" listening 9002

# 48 chunks of 256 KiB, ~0.15s apart: one TCP stream at ~1.7 MiB/s for ~7s.
job ex pvpn-s1a bash -c "for i in \$(seq 0 47); do dd if=/tmp/payload.bin bs=256K skip=\$i count=1 status=none; sleep 0.15; done | timeout 90 nc -N $S2A_IP 9001" &
SENDER_PID=$!
sleep 1.5
if ! kill -0 "$SENDER_PID" 2>/dev/null; then fail "transfer ended before the unmerge"; fi
SENT=$(ex pvpn-s2a stat -c %s /tmp/received.bin)
echo "received so far: $SENT bytes"
((SENT > 0 && SENT < PAYLOAD_BYTES)) || fail "transfer not in flight at unmerge ($SENT bytes)"
pv pvpn-hub1 hub unmerge hub-2 --control-sock "$SOCK"
wait_until 5 "hub-1 draining" pipe_state_is pvpn-hub1 draining
wait_until 5 "hub-2 draining" pipe_state_is pvpn-hub2 draining
pass "both hubs report the pipe draining mid-transfer"

# Both new-flow probes run concurrently so they finish well inside the transfer.
job ex pvpn-s1a bash -c "timeout 5 nc -w 1 -N $S2A_IP 9002 <<< should-be-blocked" >/dev/null 2>&1 &
NC_PID=$!
job ex pvpn-s1a ping -c 2 -i 0.2 -W 1 "$S2A_IP" >/dev/null 2>&1 &
PING_PID=$!
if wait "$NC_PID"; then fail "a new TCP connection crossed the draining pipe"; fi
if wait "$PING_PID"; then fail "a new ping flow crossed the draining pipe"; fi
[[ -z $(ex pvpn-s2a cat /tmp/blocked.bin) ]] || fail "port 9002 received data during drain"
HUB1_FED=$(hub_json pvpn-hub1)
DROPPED=$(sed -n 's/.*"drain_dropped": \([0-9]*\).*/\1/p' <<<"$HUB1_FED" | head -1)
echo "hub-1 drain_dropped=${DROPPED:-none}"
((${DROPPED:-0} > 0)) || fail "hub-1 drain_dropped is ${DROPPED:-missing} after blocked new flows"
SENT=$(ex pvpn-s2a stat -c %s /tmp/received.bin)
echo "received so far: $SENT bytes"
((SENT < PAYLOAD_BYTES)) || fail "transfer finished before the drain checks; it no longer proves anything"
pipe_state_is pvpn-hub1 draining || fail "hub-1 pipe left draining while the transfer is in flight"
pipe_state_is pvpn-hub2 draining || fail "hub-2 pipe left draining while the transfer is in flight"
pv pvpn-hub1 hub status --control-sock "$SOCK"
pass "new TCP (port 9002) and ICMP flows blocked while draining (drain_dropped=$DROPPED); transfer still in flight"

if ! wait "$SENDER_PID"; then SENDER_PID=; fail "in-flight transfer failed during drain"; fi
SENDER_PID=
received_all() { [[ $(ex pvpn-s2a stat -c %s /tmp/received.bin) == "$PAYLOAD_BYTES" ]]; }
wait_until 10 "spoke-2a received $PAYLOAD_BYTES bytes" received_all
GOT_SHA=$(ex pvpn-s2a sha256sum /tmp/received.bin | awk '{print $1}')
echo "expected $EXPECTED_SHA"
echo "received $GOT_SHA"
[[ $GOT_SHA == "$EXPECTED_SHA" ]] || fail "transfer corrupted across the drain"
pass "12 MiB in-flight transfer survived the unmerge intact"

wait_until 15 "hub-1 pipe closed" no_pipes pvpn-hub1
wait_until 15 "hub-2 pipe closed" no_pipes pvpn-hub2
wait_until 15 "spoke-1a route withdrawn" route_lacks pvpn-s1a '^10\.112\.0\.0/20'
wait_until 15 "spoke-2a route withdrawn" route_lacks pvpn-s2a '^10\.111\.0\.0/20'
pass "pipe closed on both hubs after the last flow; spoke routes withdrawn"
pings pvpn-s1a "$HUB1_IP"
pings pvpn-s2a "$HUB2_IP"
pings pvpn-multi "$HUB1_IP"
pings pvpn-multi "$HUB2_IP"
pass "spoke-1a->hub-1, spoke-2a->hub-2, multi->hub-1 and multi->hub-2 still reachable"

log "FLEET E2E PASS"
