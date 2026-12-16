#!/usr/bin/env bash
# Assemble a flake that cannot fall back to a source build, including in modules.
set -euo pipefail
artifacts=${1:?directory containing Linux .tar.gz archives}
out=${2:?output directory}
: "${3:?specify the Linux systems to package}"
shift 2
mkdir -p "$out"
root="$out/p2p-vpn-nix"
mkdir "$root"
mkdir "$root"/{assets,bin,nix}
cp flake.nix flake.lock Cargo.toml "$root/"
cp assets/p2p-vpn.svg "$root/assets/"
cp nix/*.nix "$root/nix/"
mv "$root/nix/package.nix" "$root/nix/build.nix"
cat > "$root/nix/package.nix" <<'NIX'
{ callPackage, stdenv }:
callPackage ./build.nix {
  prebuilt = ../bin + "/${stdenv.hostPlatform.system}/p2p-vpn";
}
NIX
for system in "$@"; do
  case "$system" in x86_64-linux|aarch64-linux) ;; *) exit 2 ;; esac
  mkdir "$root/bin/$system"
  tar -xzf "$artifacts/p2p-vpn-$system.tar.gz" -C "$root/bin/$system" p2p-vpn
done
tar -C "$out" -czf "$out/p2p-vpn-nix.tar.gz" p2p-vpn-nix
