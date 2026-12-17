#!/usr/bin/env bash
# Called by both the SDK-only APK script and Gradle. Output is a jniLibs tree.
set -euo pipefail
cd "$(dirname "$0")/.."
out=${1:?provide the jniLibs output directory}
sdk=${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}
ndk=${ANDROID_NDK_HOME:-${ANDROID_NDK_ROOT:-$sdk/ndk/28.2.13676358}}
case $(uname -s) in
  Linux) host=linux-x86_64 ;;
  Darwin) host=darwin-x86_64 ;;
  *) echo 'Use a Linux or macOS NDK host.' >&2; exit 1 ;;
esac
bin="$ndk/toolchains/llvm/prebuilt/$host/bin"
if [[ ! -x $bin/llvm-ar ]]; then
  echo 'Set ANDROID_NDK_HOME to an installed Android NDK (r28 or newer).' >&2
  exit 1
fi
# Host toolchains (notably Nix) can inject glibc headers ahead of the NDK sysroot.
unset CPATH C_INCLUDE_PATH CPLUS_INCLUDE_PATH LIBRARY_PATH
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/target}"
for abi in ${ANDROID_ABIS:-arm64-v8a x86_64}; do
  case $abi in
    arm64-v8a) target=aarch64-linux-android ;;
    x86_64) target=x86_64-linux-android ;;
    *) echo "Unsupported Android ABI: $abi" >&2; exit 1 ;;
  esac
  key=${target//-/_}
  upper=$(printf '%s' "$key" | tr '[:lower:]' '[:upper:]')
  cc="$bin/${target}26-clang"
  env "CC_$key=$cc" "CXX_$key=$cc++" "AR_$key=$bin/llvm-ar" \
    "CARGO_TARGET_${upper}_LINKER=$cc" \
    cargo rustc --locked --lib --crate-type cdylib --profile android --target "$target" \
      -- -C link-arg=-Wl,-z,max-page-size=16384
  mkdir -p "$out/$abi"
  cp "$CARGO_TARGET_DIR/$target/android/libp2p_vpn.so" "$out/$abi/"
done
