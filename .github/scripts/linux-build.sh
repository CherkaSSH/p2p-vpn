#!/usr/bin/env bash
set -euo pipefail

case "${TARGET:?set TARGET to a Linux Rust target}" in
  x86_64-unknown-linux-gnu|x86_64-unknown-linux-musl)
    machine='Advanced Micro Devices X86-64'
    gnu_loader=/lib64/ld-linux-x86-64.so.2
    musl_arch=x86_64 ;;
  i686-unknown-linux-gnu|i686-unknown-linux-musl)
    machine='Intel 80386'
    gnu_loader=/lib/ld-linux.so.2
    musl_arch=i386
    # Zig 0.15.2's Clang 20 requires -mevex512 for blake3's i686 AVX-512 C intrinsics.
    export CFLAGS="${CFLAGS:+$CFLAGS }-mevex512" ;;
  aarch64-unknown-linux-gnu|aarch64-unknown-linux-musl)
    machine=AArch64
    gnu_loader=/lib/ld-linux-aarch64.so.1
    musl_arch=aarch64 ;;
  armv7-unknown-linux-gnueabihf|armv7-unknown-linux-musleabihf)
    machine=ARM
    gnu_loader=/lib/ld-linux-armhf.so.3
    musl_arch=armhf ;;
  *) echo "Unsupported Linux target: $TARGET" >&2; exit 2 ;;
esac

# Pin the x86-64 Linux wheels, including the C toolchain for native dependencies.
tools=$(mktemp -d)
trap 'rm -rf "$tools"' EXIT
python3 -m pip install --target "$tools" --only-binary=:all: --require-hashes -r /dev/stdin <<'REQUIREMENTS'
cargo-zigbuild==0.25.0 --hash=sha256:5237d7b8fe9c378762ad2d5bbcbaae02d51208f83fdd97f6373a32d0b69d22c6
ziglang==0.15.2 --hash=sha256:806316453d1ede7174ed3fefb8e5348154629089c3bb5fe812dfd0e172fac130
REQUIREMENTS
export PATH="$tools/bin:$tools/ziglang:$PATH"

if [[ $TARGET == *-musl* ]]; then
  # Static musl cannot dlopen the GUI's display and graphics libraries.
  export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C target-feature=-crt-static -C link-self-contained=no -C link-arg=-dynamic"
  zig_target=$TARGET
  loader=/lib/ld-musl-$musl_arch.so.1
  libc=libc.so
else
  glibc=2.28
  zig_target=$TARGET.$glibc
  loader=$gnu_loader
  libc=libc.so.6
fi
cargo zigbuild --release --locked --bin p2p-vpn --target "$zig_target" --target-dir target

elf=$(LC_ALL=C readelf -WhldAV "target/$TARGET/release/p2p-vpn")
grep -E 'Machine:|Flags:.*EABI|Tag_CPU_arch:|Requesting program interpreter:|NEEDED' <<<"$elf"
require() {
  if [[ $elf != *"$1"* ]]; then
    echo "Expected $1 in $TARGET ELF metadata" >&2
    exit 1
  fi
}
require "Requesting program interpreter: $loader]"
require "Shared library: [$libc]"
grep -Eq "Machine: +$machine$" <<<"$elf"
if [[ $machine == ARM ]]; then
  require 'hard-float ABI'
  grep -Eq 'Tag_CPU_arch: v7$' <<<"$elf"
fi
if [[ $libc == libc.so.6 ]]; then
  required=$(sed -nE 's/.*Name: GLIBC_([0-9.]+) .*/\1/p' <<<"$elf" | sort -V | tail -n 1)
  echo "Required glibc: ${required:-unknown}"
  if [[ -z $required ]] || ! printf '%s\n' "$required" "$glibc" | sort -VC; then
    echo "Expected a glibc requirement no newer than $glibc" >&2
    exit 1
  fi
fi
