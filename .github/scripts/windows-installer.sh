#!/usr/bin/env bash
# Build one offline installer from the three Windows release ZIPs.
set -euo pipefail
archives=${1:?pass the directory containing the Windows ZIPs}
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml", "rb"))["package"]["version"])')
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for arch in x86_64 aarch64 i686; do
  unzip -q "$archives/p2p-vpn-$arch-windows.zip" p2p-vpn.exe wintun.dll Wintun-LICENSE.txt -d "$work/$arch"
done
rsvg-convert -w 256 -h 256 assets/p2p-vpn.svg -o "$work/icon.png"
convert "$work/icon.png" -define icon:auto-resize=256,128,64,48,32,16 "$work/p2p-vpn.ico"
mkdir -p dist
makensis -V2 -INPUTCHARSET UTF8 -DVERSION="$version" -DPAYLOAD="$work" \
  -DOUTPUT="$PWD/dist/p2p-vpn-setup.exe" .github/scripts/windows-installer.nsi
