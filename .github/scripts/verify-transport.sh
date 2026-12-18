#!/usr/bin/env bash
# Run from any directory. Set VERUS to an installed matching release on other hosts.
set -euo pipefail
cd "$(dirname "$0")/../.."
version=0.2026.12.13.c2ee748
sha=89abcab3d7c28414c3f6b8a438e67a5d1f45d4432e67a6f565130be60d76e865
mkdir -p target/verification
work=$(mktemp -d target/verification/run.XXXXXXXX)
trap 'rm -rf "$work"' EXIT

if [[ -z ${VERUS:-} ]]; then
    if [[ $(uname -sm) != 'Linux x86_64' ]]; then
        echo "Set VERUS to the verus executable from release/$version for this platform." >&2
        exit 1
    fi
    archive="verus-$version-x86-linux.zip"
    if [[ ! -f target/verification/$archive ]]; then
        curl --fail --location --silent --show-error --retry 3 \
            "https://github.com/verus-lang/verus/releases/download/release/$version/$archive" \
            -o "$work/$archive"
        mv "$work/$archive" target/verification/
    fi
    echo "$sha  target/verification/$archive" | sha256sum --check
    unzip -q "target/verification/$archive" -d "$work"
    VERUS="$work/verus-x86-linux/verus"
fi

# No module/function filters. Keep this crate identical to lib.rs's `mod transport`.
"$VERUS" --edition=2024 --crate-name transport --crate-type=lib \
    --no-cheating --no-external-by-default --output-json src/transport/mod.rs > "$work/result.json"
python3 - "$work/result.json" "$version" <<'PY'
import json
from pathlib import Path
import sys

report = json.loads(Path(sys.argv[1]).read_text())
if report['verus']['version'] != sys.argv[2]:
    sys.exit(f"Expected Verus {sys.argv[2]}, got {report['verus']['version']}")
r = report['verification-results']
if not r['success'] or not r['is-verifying-entire-crate'] or r['errors'] or not r['verified']:
    sys.exit(f'Incomplete verification: {r}')

# Catch files left out of the crate and task entry points silently moved out
# of the proof boundary. Function details include specs; they are not a count
# of proofs. Only the verifier's own result supplies that count.
names = set(report['func-details'])
for src in Path('src/transport').glob('*.rs'):
    if src.name != 'mod.rs' and not any(n.startswith(f'transport::{src.stem}::') for n in names):
        sys.exit(f'{src} missing from verification')
for task in ('egress::run_tun_reader', 'writer::run_tun_writer', 'bulk::run_bulk_lane_tx',
             'bulk::run_bulk_lane_rx', 'ingress::run_peer_rx', 'ingress::run_pipe_rx'):
    if f'transport::{task}' not in names:
        sys.exit(f'{task} missing from verification')
print(f"Verus {sys.argv[2]}: {r['verified']} verified, {r['errors']} errors (entire transport crate)")
PY
